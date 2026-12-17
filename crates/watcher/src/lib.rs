//! 스크린샷 폴더 감시, 디바운스, 쓰기 완료 판정.
//!
//! [`ShotWatcher`]는 지정한 폴더들을 비재귀로 감시하고, 이미지 파일(`png`, `jpg`, `jpeg`, `webp`)에
//! 대한 변화를 [`WatchEvent`]로 보냅니다. 새 파일은 캡처 도구가 쓰기를 끝낸 뒤에만
//! [`WatchEvent::Created`]로 알립니다.
//!
//! 흐름:
//!
//! 1. `notify-debouncer-full`이 원시 이벤트를 약 100 ms 단위로 묶습니다.
//! 2. 디바운서 콜백은 이벤트를 분류만 해서 내부 채널로 넘깁니다(콜백 스레드를 막지 않음).
//! 3. 작업 스레드 하나가 새 파일들의 완료 여부를 짧은 간격으로 확인하고, 완료되면 `Created`를 보냅니다.
//!
//! 쓰기 완료 판정: 쓰는 쪽이 파일을 놓아 배타적으로 열 수 있어야 하고, 그 위에 둘 중 하나를 만족해야 합니다.
//! - 형식상 끝까지 쓰였음: PNG는 마지막 청크가 `IEND`, WebP는 RIFF 헤더의 크기와 파일 크기가 같음.
//!   이 경우 바로 완료로 봅니다(스크린샷 대부분).
//! - 그 밖의 파일(JPEG 등)이나 끝이 맞지 않는 파일: 크기가 `stable_interval` 동안 바뀌지 않음.
//!
//! 감시·완료 확인 중 생긴 오류는 이벤트로 보내지 않고 `tracing`으로 로그만 남깁니다.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};

/// 감시 대상으로 인정하는 확장자(소문자).
const IMAGE_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// 감시자가 보내는 이벤트.
///
/// 오류용 변형은 두지 않습니다. 감시 중 오류는 `tracing`으로 기록됩니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// 새 이미지 파일이 생겼고 쓰기가 끝났습니다.
    /// 임시 파일(`x.tmp`)이 이미지 이름(`x.png`)으로 바뀐 경우도 여기에 포함됩니다.
    Created(PathBuf),
    /// 이미지 파일이 삭제되었거나 감시 폴더 밖으로(또는 이미지가 아닌 이름으로) 옮겨졌습니다.
    Removed(PathBuf),
    /// 이미지 파일의 이름이 다른 이미지 이름으로 바뀌었습니다.
    Renamed { from: PathBuf, to: PathBuf },
}

/// 감시자 오류.
#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error("파일 감시 오류: {0}")]
    Notify(#[from] notify::Error),
    #[error("입출력 오류: {0}")]
    Io(#[from] io::Error),
    #[error("일반 파일이 아님: {}", .0.display())]
    NotAFile(PathBuf),
    #[error("쓰기 완료 대기 시간 초과({waited:?}): {}", path.display())]
    Timeout { path: PathBuf, waited: Duration },
}

/// 감시 타이밍 설정. 보통은 [`Default`]를 쓰고, 테스트에서 짧은 값을 넣습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchOptions {
    /// 원시 이벤트를 묶는 디바운스 시간.
    pub debounce: Duration,
    /// 형식으로 완결을 확인할 수 없는 파일이 완료로 인정받으려면 크기가 바뀌지 않아야 하는 시간.
    pub stable_interval: Duration,
    /// 완료 확인 중인 파일을 다시 확인하는 간격. 확인할 파일이 있을 때만 돕니다.
    pub poll_interval: Duration,
    /// 쓰기 완료를 기다리는 최대 시간. 넘으면 로그만 남기고 포기합니다.
    pub complete_timeout: Duration,
    /// 하위 폴더까지 재귀로 감시할지.
    pub recursive: bool,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            // 이벤트마다 따로 만료되므로(같은 경로의 뒤 이벤트가 앞 이벤트를 늦추지 않음) 길 필요가 없습니다.
            // 이름 바꾸기 짝 맞추기도 시간과 무관합니다.
            debounce: Duration::from_millis(100),
            stable_interval: Duration::from_millis(300),
            poll_interval: Duration::from_millis(50),
            complete_timeout: Duration::from_secs(10),
            recursive: false,
        }
    }
}

/// 디바운서 콜백이 작업 스레드로 넘기는 명령.
#[derive(Debug)]
enum Command {
    /// 새로 생긴 것으로 보이는 이미지 파일. 완료 확인 대상.
    Candidate(PathBuf),
    Removed(PathBuf),
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    Shutdown,
}

/// 폴더 감시 핸들. 드롭하면 감시와 작업 스레드가 모두 멈춥니다.
pub struct ShotWatcher {
    debouncer: Option<Debouncer<RecommendedWatcher, RecommendedCache>>,
    cmd_tx: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ShotWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShotWatcher").finish_non_exhaustive()
    }
}

impl ShotWatcher {
    /// 기본 타이밍([`WatchOptions::default`])으로 `folders`를 비재귀 감시합니다.
    pub fn start(folders: &[PathBuf], tx: Sender<WatchEvent>) -> Result<ShotWatcher, WatchError> {
        Self::start_with(folders, tx, WatchOptions::default())
    }

    /// 타이밍을 지정해 `folders`를 비재귀 감시합니다.
    ///
    /// `folders`가 비어 있으면 아무것도 감시하지 않는 감시자를 돌려줍니다.
    pub fn start_with(
        folders: &[PathBuf],
        tx: Sender<WatchEvent>,
        options: WatchOptions,
    ) -> Result<ShotWatcher, WatchError> {
        let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();

        let worker = thread::Builder::new()
            .name("catchup-watcher".to_owned())
            .spawn(move || run_worker(cmd_rx, tx, options))?;

        // 이 시점부터 실패하면 작업 스레드를 정리해야 하므로, 먼저 핸들을 만들어 둡니다.
        // 그러면 `?`로 빠져나갈 때도 Drop이 작업 스레드를 멈춥니다.
        let mut watcher = ShotWatcher {
            debouncer: None,
            cmd_tx: cmd_tx.clone(),
            worker: Some(worker),
        };

        let callback_tx = cmd_tx;
        let mut debouncer = new_debouncer(
            options.debounce,
            None,
            move |result: DebounceEventResult| match result {
                Ok(events) => {
                    for event in &events {
                        for cmd in classify(event) {
                            // 작업 스레드가 이미 끝났다면 보낼 곳이 없을 뿐입니다.
                            let _ = callback_tx.send(cmd);
                        }
                    }
                }
                Err(errors) => {
                    for error in errors {
                        tracing::warn!(%error, "폴더 감시 오류");
                    }
                }
            },
        )?;

        let mode = if options.recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        for folder in folders {
            debouncer.watch(folder, mode)?;
            tracing::debug!(folder = %folder.display(), recursive = options.recursive, "폴더 감시 시작");
        }
        watcher.debouncer = Some(debouncer);
        Ok(watcher)
    }
}

impl Drop for ShotWatcher {
    fn drop(&mut self) {
        // 디바운서 스레드가 끝날 때까지 기다려 이후로 명령이 들어오지 않게 합니다.
        if let Some(debouncer) = self.debouncer.take() {
            debouncer.stop();
        }
        let _ = self.cmd_tx.send(Command::Shutdown);
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            tracing::error!("감시 작업 스레드가 패닉으로 끝났습니다");
        }
    }
}

/// 이름만 보고 감시 대상 이미지인지 판단합니다.
///
/// 확장자가 `png`/`jpg`/`jpeg`/`webp`(대소문자 무시)이고, 이름이 `~`나 `.`로 시작하지 않아야 합니다.
/// `*.tmp`는 확장자 조건에서 걸러집니다.
pub fn is_watched_image(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.starts_with('~') || name.starts_with('.') {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| IMAGE_EXTENSIONS.iter().any(|x| ext.eq_ignore_ascii_case(x)))
}

/// 디바운스된 이벤트 하나를 작업 스레드 명령으로 바꿉니다.
fn classify(event: &DebouncedEvent) -> Vec<Command> {
    let paths = &event.event.paths;
    let Some(first) = paths.first() else {
        return Vec::new();
    };
    let image = |p: &Path| is_watched_image(p);

    match event.event.kind {
        EventKind::Create(_) if image(first) => vec![Command::Candidate(first.clone())],
        EventKind::Remove(_) if image(first) => vec![Command::Removed(first.clone())],
        EventKind::Modify(ModifyKind::Name(mode)) => match mode {
            RenameMode::Both => {
                let Some(to) = paths.get(1) else {
                    return Vec::new();
                };
                match (image(first), image(to)) {
                    (true, true) => vec![Command::Renamed {
                        from: first.clone(),
                        to: to.clone(),
                    }],
                    // 임시 파일 → 이미지: 새 파일로 취급.
                    (false, true) => vec![Command::Candidate(to.clone())],
                    // 이미지 → 이미지가 아닌 이름: 사라진 것으로 취급.
                    (true, false) => vec![Command::Removed(first.clone())],
                    (false, false) => Vec::new(),
                }
            }
            // 짝이 맞지 않은 이름 변경: 감시 폴더 안으로 들어옴 / 밖으로 나감.
            RenameMode::To if image(first) => vec![Command::Candidate(first.clone())],
            RenameMode::From if image(first) => vec![Command::Removed(first.clone())],
            RenameMode::Any if image(first) => {
                if first.exists() {
                    vec![Command::Candidate(first.clone())]
                } else {
                    vec![Command::Removed(first.clone())]
                }
            }
            _ => Vec::new(),
        },
        // 내용 수정: 같은 경로를 덮어쓴 경우일 수 있어 완료 확인 대상으로 올립니다. 쓰는 중인 파일은 이미
        // 대기열에 있으면 합쳐지고, 같은 내용인지는 받는 쪽이 해시로 가려냅니다.
        EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Any) if image(first) => {
            vec![Command::Candidate(first.clone())]
        }
        _ => Vec::new(),
    }
}

/// 쓰기 완료를 판정하는 상태: 마지막으로 본 크기와 그 크기를 처음 본 시각.
#[derive(Debug, Default)]
struct Stability {
    last: Option<(u64, Instant)>,
}

impl Stability {
    /// 한 번 확인합니다. 0바이트가 아니고 파일을 배타적으로 열 수 있으며, 형식상 끝까지 쓰였거나
    /// 크기가 `settle` 동안 그대로면 `Ok(true)`. 파일이 없거나 일반 파일이 아니면 오류를 돌려줍니다.
    fn check(&mut self, path: &Path, settle: Duration) -> Result<bool, WatchError> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(WatchError::NotAFile(path.to_path_buf()));
        }
        let len = meta.len();
        let now = Instant::now();
        let since = match self.last {
            Some((last_len, since)) if last_len == len => since,
            _ => {
                self.last = Some((len, now));
                now
            }
        };
        if len == 0 {
            return Ok(false);
        }
        let settled = now.duration_since(since) >= settle;
        // 끝 모양은 공유 모드로 열어 읽습니다(std 기본은 읽기·쓰기·삭제 공유). 배타 열기는 완료로 보일 때만
        // 잠깐 해서, 확인하는 동안 쓰는 쪽이 파일을 다시 열지 못하는 일이 없게 합니다.
        let looks_done = settled
            || File::open(path)
                .and_then(|mut file| ends_completely(&mut file, len))
                .unwrap_or(false);
        // 쓰는 쪽이 아직 핸들을 쥐고 있으면(Windows) 배타 열기가 실패합니다.
        Ok(looks_done && open_exclusive(path).is_ok())
    }
}

/// PNG 파일의 마지막 12바이트: 길이 0인 `IEND` 청크와 그 CRC.
const PNG_IEND: [u8; 12] = [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

/// 파일 내용이 형식상 끝까지 쓰였는지 봅니다. 모르는 형식이면 `false`(크기 안정 판정에 맡김).
///
/// - PNG: 시그니처로 시작하고 `IEND` 청크로 끝남. `IEND`는 PNG의 마지막 청크라 중간에서 잘린 파일은
///   이 모양으로 끝날 수 없습니다.
/// - WebP: `RIFF....WEBP`로 시작하고 RIFF 크기 + 8이 파일 크기와 같음.
/// - JPEG는 EXIF 안의 작은 썸네일도 `FFD9`로 끝나서 잘린 파일을 완결로 오판할 수 있으므로 보지 않습니다.
fn ends_completely<R: Read + Seek>(file: &mut R, len: u64) -> io::Result<bool> {
    let mut head = [0u8; 12];
    if len < head.len() as u64 {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut head)?;
    if head[..8] == PNG_SIGNATURE {
        if len < (PNG_SIGNATURE.len() + PNG_IEND.len()) as u64 {
            return Ok(false);
        }
        let mut tail = [0u8; 12];
        file.seek(SeekFrom::End(-(tail.len() as i64)))?;
        file.read_exact(&mut tail)?;
        return Ok(tail == PNG_IEND);
    }
    if &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        let riff = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        return Ok(u64::from(riff) + 8 == len);
    }
    Ok(false)
}

/// 다른 프로세스가 파일을 쥐고 있지 않은지 확인하려고 엽니다.
/// Windows에서는 공유 모드 0(배타)으로 열어, 쓰는 쪽이 핸들을 닫기 전에는 실패하게 합니다.
#[cfg(windows)]
fn open_exclusive(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new().read(true).share_mode(0).open(path)
}

/// Windows 외 플랫폼에는 배타 열기가 없으므로 일반 읽기 열기로 확인합니다.
#[cfg(not(windows))]
fn open_exclusive(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).open(path)
}

/// `path`의 쓰기가 끝날 때까지 기다립니다.
///
/// `interval`마다 확인해, 파일을 배타적으로 열 수 있고 형식상 끝까지 쓰였거나(PNG `IEND`, WebP RIFF 크기)
/// 크기가 `interval` 동안 그대로면(0바이트 제외) `Ok(())`.
/// `timeout`이 지나면 [`WatchError::Timeout`], 파일이 사라지면 [`WatchError::Io`]를 돌려줍니다.
/// 호출한 스레드를 막으므로 이벤트 콜백 안에서 부르지 마세요.
pub fn wait_until_complete(
    path: &Path,
    interval: Duration,
    timeout: Duration,
) -> Result<(), WatchError> {
    let started = Instant::now();
    let mut stability = Stability::default();
    loop {
        if stability.check(path, interval)? {
            return Ok(());
        }
        let waited = started.elapsed();
        if waited >= timeout {
            return Err(WatchError::Timeout {
                path: path.to_path_buf(),
                waited,
            });
        }
        thread::sleep(interval);
    }
}

/// 완료 확인 중인 파일.
#[derive(Debug)]
struct Pending {
    stability: Stability,
    /// 대기열에 올라간 시각(완료 판정에 걸린 시간 로그용).
    queued_at: Instant,
    next_check: Instant,
    deadline: Instant,
}

/// 작업 스레드 본체. 명령을 받으면서 대기 중인 파일들을 `poll_interval`마다 확인합니다.
///
/// 같은 경로는 한 번에 하나만 대기열에 올라가므로, 한 번의 쓰기에 `Created`가 두 번 나가지 않습니다.
fn run_worker(rx: Receiver<Command>, tx: Sender<WatchEvent>, options: WatchOptions) {
    let mut pending: HashMap<PathBuf, Pending> = HashMap::new();

    loop {
        let now = Instant::now();
        let mut finished = Vec::new();
        for (path, p) in pending.iter_mut().filter(|(_, p)| p.next_check <= now) {
            match p.stability.check(path, options.stable_interval) {
                Ok(true) => {
                    tracing::debug!(
                        waited_ms = p.queued_at.elapsed().as_millis() as u64,
                        "write complete"
                    );
                    finished.push((path.clone(), true));
                }
                Ok(false) if now >= p.deadline => {
                    tracing::warn!(
                        path = %path.display(),
                        timeout = ?options.complete_timeout,
                        "쓰기 완료를 기다리다 포기했습니다"
                    );
                    finished.push((path.clone(), false));
                }
                Ok(false) => p.next_check = now + options.poll_interval,
                Err(error) => {
                    tracing::debug!(path = %path.display(), %error, "완료 확인 중 파일이 사라졌습니다");
                    finished.push((path.clone(), false));
                }
            }
        }
        for (path, complete) in finished {
            pending.remove(&path);
            if complete && tx.send(WatchEvent::Created(path)).is_err() {
                return;
            }
        }

        let next_due = pending.values().map(|p| p.next_check).min();
        let received = match next_due {
            Some(due) => rx.recv_timeout(due.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let cmd = match received {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };

        let out = match cmd {
            Command::Shutdown => return,
            Command::Candidate(path) => {
                // 이미 확인 중인 경로면 그대로 둡니다(중복 `Created` 방지).
                pending.entry(path).or_insert_with(|| {
                    let now = Instant::now();
                    tracing::debug!("write candidate queued");
                    Pending {
                        stability: Stability::default(),
                        queued_at: now,
                        next_check: now,
                        deadline: now + options.complete_timeout,
                    }
                });
                None
            }
            Command::Removed(path) => {
                // 아직 `Created`를 보내지 않은 파일이면 조용히 대기열에서만 뺍니다.
                if pending.remove(&path).is_some() {
                    None
                } else {
                    Some(WatchEvent::Removed(path))
                }
            }
            Command::Renamed { from, to } => {
                // 완료 확인 중에 이름이 바뀌면 새 이름으로 계속 기다립니다.
                if let Some(p) = pending.remove(&from) {
                    pending.insert(to, p);
                    None
                } else {
                    Some(WatchEvent::Renamed { from, to })
                }
            }
        };
        if let Some(event) = out
            && tx.send(event).is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_name_filter() {
        for ok in [
            "a.png",
            "b.PNG",
            "c.jpg",
            "d.JpEg",
            "e.webp",
            "스크린샷 1.png",
        ] {
            assert!(is_watched_image(Path::new(ok)), "{ok}");
        }
        for no in [
            "a.txt",
            "a.tmp",
            "a.png.tmp",
            ".a.png",
            "~a.png",
            "png",
            "a.gif",
            "noext",
        ] {
            assert!(!is_watched_image(Path::new(no)), "{no}");
        }
    }

    fn debounced(kind: EventKind, path: &str) -> DebouncedEvent {
        DebouncedEvent::new(
            notify::Event::new(kind).add_path(PathBuf::from(path)),
            Instant::now(),
        )
    }

    #[test]
    fn data_modify_of_an_image_is_a_candidate_but_other_modifies_are_not() {
        use notify::event::{DataChange, MetadataKind};
        let data = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        assert!(matches!(
            classify(&debounced(data, "a.png")).as_slice(),
            [Command::Candidate(_)]
        ));
        assert!(classify(&debounced(data, "a.tmp")).is_empty());
        let meta = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any));
        assert!(classify(&debounced(meta, "a.png")).is_empty());
    }

    /// 시그니처, 가짜 IHDR 청크, IEND로 된 작은 PNG 모양 바이트(CRC는 판정에 쓰지 않음).
    fn png_bytes() -> Vec<u8> {
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(&[0, 0, 0, 13]);
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        bytes.extend_from_slice(&[0x1F, 0x15, 0xC4, 0x89]);
        bytes.extend_from_slice(&PNG_IEND);
        bytes
    }

    fn webp_bytes() -> Vec<u8> {
        let payload = b"WEBPVP8L\x05\x00\x00\x00\x2f\x00\x00\x00\x00\x00";
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    fn complete(bytes: &[u8]) -> bool {
        ends_completely(&mut io::Cursor::new(bytes), bytes.len() as u64).expect("in-memory read")
    }

    #[test]
    fn whole_png_and_webp_are_complete() {
        assert!(complete(&png_bytes()));
        assert!(complete(&webp_bytes()));
    }

    #[test]
    fn truncated_png_and_webp_are_never_complete() {
        for bytes in [png_bytes(), webp_bytes()] {
            for cut in 0..bytes.len() {
                assert!(!complete(&bytes[..cut]), "prefix of {cut} bytes");
            }
        }
    }

    #[test]
    fn other_formats_and_trailing_junk_are_left_to_size_settle() {
        // JPEG는 EOI(FFD9)로 끝나도 형식 판정을 하지 않습니다.
        assert!(!complete(&[
            0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xD9
        ]));
        assert!(!complete(&[0xAB; 64]));
        let mut png = png_bytes();
        png.push(0);
        assert!(!complete(&png), "bytes after IEND");
        let mut webp = webp_bytes();
        webp.push(0);
        assert!(!complete(&webp), "RIFF size does not match the file");
    }
}
