//! 클립보드 이미지 자동 저장 및 Snipping Tool 중복 방지(M6).
//!
//! - 켜져 있을 때만 `catchup_platform_win::clipboard_watch::watch`를 띄우고, 끄면 가드와 저장 워커
//!   스레드를 모두 정리해 백그라운드 스레드를 남기지 않습니다.
//! - 감시 스레드와 메인 스레드를 막지 않도록 PNG 인코딩과 중복 판정은 전용 워커 스레드(EcoQoS)에서
//!   돌립니다.
//! - Win+Shift+S(Snipping Tool)는 클립보드 복사와 `사진\Screenshots` 저장을 함께 하므로, 클립보드
//!   이미지를 약 2초 들고 있으면서 최근 ~5초 안에(또는 대기 중에) 같은 크기·동일 RGBA 픽셀의
//!   스크린샷이 들어왔으면 저장하지 않고 건너뜁니다. 직전에 클립보드에서 저장한 이미지와 같아도
//!   건너뜁니다.
//!
//! 개인정보: 클립보드 픽셀 내용은 로그에 남기지 않으며, 저장된 파일 경로만 `debug!`로 남깁니다.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use catchup_platform_win::clipboard_watch::{self, ClipboardImage, ClipboardWatchGuard};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

use crate::pipeline::{RecentIngests, RecentShot};

/// Snipping Tool 파일 감시 이벤트를 기다리는 최대 시간.
pub const HOLD_DURATION: Duration = Duration::from_secs(2);

/// 클립보드 이미지 도착 전 최근 실시간 색인을 훑어볼 시간 창.
pub const RECENT_WINDOW: Duration = Duration::from_secs(5);

const MAX_NAME_ATTEMPTS: u32 = 10_000;
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 픽셀 버퍼 전체를 메모리에 쥐고 있지 않기 위한 크기 + BLAKE3 지문.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageFingerprint {
    pub width: u32,
    pub height: u32,
    pub blake3: [u8; 32],
}

impl ImageFingerprint {
    pub fn of_rgba(width: u32, height: u32, rgba: &[u8]) -> Self {
        Self {
            width,
            height,
            blake3: *blake3::hash(rgba).as_bytes(),
        }
    }
}

/// 클립보드 이미지를 저장할지 여부.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DedupeDecision {
    Save,
    DuplicateOfLastClipboard,
    DuplicateOfRecentShot,
}

/// 클립보드 이미지를 저장해야 하는지 순수 규칙으로 판정합니다.
///
/// - 직전에 클립보드에서 저장한 이미지와 같으면 [`DedupeDecision::DuplicateOfLastClipboard`].
/// - `received_at` 기준 `recent_window` 전부터 `hold_window` 후 사이에 감시 폴더로 들어온
///   스크린샷 중 크기와 RGBA 픽셀(`same_pixels`)이 같으면 [`DedupeDecision::DuplicateOfRecentShot`].
/// - 둘 다 아니면 [`DedupeDecision::Save`].
pub fn decide_save(
    incoming: ImageFingerprint,
    received_at: Instant,
    last_saved: Option<ImageFingerprint>,
    recent_shots: &[RecentShot],
    recent_window: Duration,
    hold_window: Duration,
    mut same_pixels: impl FnMut(&Path) -> bool,
) -> DedupeDecision {
    if last_saved == Some(incoming) {
        return DedupeDecision::DuplicateOfLastClipboard;
    }
    for shot in recent_shots {
        if shot.width != incoming.width || shot.height != incoming.height {
            continue;
        }
        let in_window = if shot.ingested_at <= received_at {
            received_at.saturating_duration_since(shot.ingested_at) <= recent_window
        } else {
            shot.ingested_at.saturating_duration_since(received_at) <= hold_window
        };
        if in_window && same_pixels(&shot.path) {
            return DedupeDecision::DuplicateOfRecentShot;
        }
    }
    DedupeDecision::Save
}

/// `attempt == 1`이면 `<base_stem>.png`, 2 이상이면 `<base_stem> (<attempt>).png`.
pub fn candidate_path(dir: &Path, base_stem: &str, attempt: u32) -> PathBuf {
    let name = if attempt <= 1 {
        format!("{base_stem}.png")
    } else {
        format!("{base_stem} ({attempt}).png")
    };
    dir.join(name)
}

/// 현재 로컬 시각 기준 기본 파일 이름(`Clipboard YYYY-MM-DD HHMMSS`).
pub fn local_stem_now() -> String {
    chrono::Local::now()
        .format("Clipboard %Y-%m-%d %H%M%S")
        .to_string()
}

/// 현재 로컬 시각 기준 편집본 파일 이름(`Edited YYYY-MM-DD HHMMSS`).
pub fn edited_stem_now() -> String {
    chrono::Local::now()
        .format("Edited %Y-%m-%d %H%M%S")
        .to_string()
}

/// 현재 로컬 시각 기준 영역 캡처 파일 이름(`Screenshot YYYY-MM-DD HHMMSS`).
pub fn capture_stem_now() -> String {
    chrono::Local::now()
        .format("Screenshot %Y-%m-%d %H%M%S")
        .to_string()
}

/// 편집된 PNG 바이트가 유효한 이미지인지 확인합니다.
pub fn validate_edited_png(png_bytes: &[u8]) -> anyhow::Result<()> {
    let img = image::load_from_memory_with_format(png_bytes, image::ImageFormat::Png)
        .context("유효한 PNG 이미지가 아닙니다")?;
    anyhow::ensure!(
        img.width() > 0 && img.height() > 0,
        "편집한 이미지 크기가 잘못됐어요"
    );
    Ok(())
}

/// PNG 바이트가 유효한 이미지인지 확인한 뒤 기존 파일을 덮어쓰지 않고 원자적으로 저장합니다.
pub fn save_edited_png_bytes(
    dir: &Path,
    base_stem: &str,
    png_bytes: &[u8],
) -> anyhow::Result<PathBuf> {
    validate_edited_png(png_bytes)?;
    write_png_no_overwrite(dir, base_stem, |writer| {
        writer.write_all(png_bytes)?;
        Ok(())
    })
}

/// PNG 바이트가 유효한 이미지인지 확인한 뒤 사용자가 고른 `target` 경로에 원자적으로 저장합니다.
///
/// 다른 이름으로 저장 대화 상자에서 이미 덮어쓰기 확인을 받은 경로를 위해 쓰며, 검증이나 임시 파일 쓰기가
/// 실패하면 기존 `target`은 건드리지 않습니다.
pub fn save_edited_png_bytes_to_path(target: &Path, png_bytes: &[u8]) -> anyhow::Result<()> {
    validate_edited_png(png_bytes)?;
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .context("저장할 폴더 경로가 올바르지 않아요")?;
    let tmp = write_tmp_png(dir, |writer| {
        writer.write_all(png_bytes)?;
        Ok(())
    })?;
    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(anyhow::Error::new(err).context("PNG 파일을 저장하지 못했어요"));
    }
    Ok(())
}

/// 클립보드 RGBA 이미지를 임시 파일에 PNG로 쓴 뒤, 기존 파일을 덮어쓰지 않고 원자적으로 확정합니다.
pub fn save_png_no_overwrite(
    dir: &Path,
    base_stem: &str,
    img: &ClipboardImage,
) -> anyhow::Result<PathBuf> {
    let expected = usize::try_from(img.width)
        .ok()
        .and_then(|w| {
            usize::try_from(img.height)
                .ok()
                .and_then(|h| w.checked_mul(h))
        })
        .and_then(|px| px.checked_mul(4))
        .context("클립보드 이미지 크기가 너무 큽니다")?;
    anyhow::ensure!(
        img.width > 0 && img.height > 0 && img.rgba.len() == expected,
        "클립보드 이미지 버퍼 크기가 맞지 않습니다"
    );

    write_png_no_overwrite(dir, base_stem, |writer| {
        PngEncoder::new(writer)
            .write_image(&img.rgba, img.width, img.height, ExtendedColorType::Rgba8)
            .context("클립보드 이미지를 PNG로 인코딩하지 못했습니다")
    })
}

fn write_tmp_png(
    dir: &Path,
    write_body: impl FnOnce(&mut BufWriter<File>) -> anyhow::Result<()>,
) -> anyhow::Result<PathBuf> {
    fs::create_dir_all(dir).context("PNG 저장 폴더를 만들 수 없습니다")?;

    let tmp = unique_tmp_path(dir)?;
    let write_result = (|| -> anyhow::Result<()> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .context("임시 PNG 파일을 만들 수 없습니다")?;
        let mut writer = BufWriter::new(file);
        write_body(&mut writer)?;
        let file = writer
            .into_inner()
            .map_err(|e| anyhow::Error::new(e.into_error()))?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(tmp)
}

/// `.tmp`에 쓰고 fsync한 뒤 기존 파일을 덮어쓰지 않고 원자적으로 확정합니다.
pub fn write_png_no_overwrite(
    dir: &Path,
    base_stem: &str,
    write_body: impl FnOnce(&mut BufWriter<File>) -> anyhow::Result<()>,
) -> anyhow::Result<PathBuf> {
    let tmp = write_tmp_png(dir, write_body)?;
    match commit_no_overwrite(&tmp, dir, base_stem) {
        Ok(target) => Ok(target),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    }
}

fn unique_tmp_path(dir: &Path) -> anyhow::Result<PathBuf> {
    let pid = std::process::id();
    for _ in 0..100 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        // `.`으로 시작하고 `.tmp`로 끝나므로 watcher가 임시 파일을 절대 주시하지 않습니다.
        let candidate = dir.join(format!(".clipboard-{pid}-{seq}.tmp"));
        if fs::symlink_metadata(&candidate).is_err() {
            return Ok(candidate);
        }
    }
    anyhow::bail!("임시 파일 이름을 정할 수 없습니다")
}

fn commit_no_overwrite(tmp: &Path, dir: &Path, base_stem: &str) -> anyhow::Result<PathBuf> {
    for attempt in 1..=MAX_NAME_ATTEMPTS {
        let target = candidate_path(dir, base_stem, attempt);
        match fs::hard_link(tmp, &target) {
            Ok(()) => {
                if let Err(err) = fs::remove_file(tmp) {
                    tracing::debug!(%err, "cannot remove clipboard temp file after commit");
                }
                return Ok(target);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                if fs::symlink_metadata(&target).is_ok() {
                    continue;
                }
                fs::rename(tmp, &target).context("PNG 파일을 확정하지 못했습니다")?;
                return Ok(target);
            }
        }
    }
    anyhow::bail!("같은 이름의 클립보드 파일이 너무 많아 저장하지 못했습니다")
}

/// 디스크의 이미지 파일과 클립보드 RGBA 픽셀이 완전히 같은지 봅니다.
fn file_matches_rgba(path: &Path, width: u32, height: u32, rgba: &[u8]) -> bool {
    let Ok(decoded) = catchup_imaging::clipboard_image(path) else {
        return false;
    };
    decoded.width == width && decoded.height == height && decoded.rgba == rgba
}

struct Running {
    stop: Arc<AtomicBool>,
    // 드롭하면 감시 스레드가 끝나고 채널 송신자가 닫혀 워커도 깨어납니다.
    watch: Option<ClipboardWatchGuard>,
    worker: Option<JoinHandle<()>>,
}

/// 클립보드 이미지 감시와 저장 워커를 켜고 끕니다. `app.manage()`로 등록합니다.
pub struct ClipboardCapture {
    dir: PathBuf,
    recent: Arc<RecentIngests>,
    running: Mutex<Option<Running>>,
}

impl ClipboardCapture {
    pub fn new(dir: PathBuf, recent: Arc<RecentIngests>) -> Self {
        Self {
            dir,
            recent,
            running: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 클립보드 캡처를 켜거나 끕니다. 끄면 리스너와 워커 스레드를 모두 정리합니다.
    pub fn set_enabled(&self, on: bool) {
        let mut slot = self.lock();
        if on {
            if slot.is_some() {
                return;
            }
            match self.start_locked() {
                Ok(running) => {
                    *slot = Some(running);
                    tracing::info!("clipboard capture enabled");
                }
                Err(err) => {
                    tracing::warn!(%err, "cannot start clipboard capture");
                }
            }
        } else if let Some(mut running) = slot.take() {
            drop(slot);
            self.stop_running(&mut running);
            tracing::info!("clipboard capture disabled");
        }
    }

    fn start_locked(&self) -> anyhow::Result<Running> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<(ClipboardImage, Instant)>();
        let worker_stop = stop.clone();
        let worker_recent = self.recent.clone();
        let dir = self.dir.clone();
        let worker = thread::Builder::new()
            .name("catchup-clipboard-save".into())
            .spawn(move || {
                if let Err(err) = catchup_platform_win::ecoqos::enable_for_current_thread() {
                    tracing::debug!(%err, "cannot enable EcoQoS for clipboard worker");
                }
                run_worker(rx, &dir, &worker_recent, &worker_stop);
            })
            .context("클립보드 저장 스레드를 시작할 수 없습니다")?;

        let watch = match clipboard_watch::watch(Box::new(move |img| {
            let _ = tx.send((img, Instant::now()));
        })) {
            Ok(guard) => guard,
            Err(err) => {
                stop.store(true, Ordering::Release);
                self.recent.notify_all();
                let _ = worker.join();
                return Err(err).context("클립보드 감시를 시작할 수 없습니다");
            }
        };

        Ok(Running {
            stop,
            watch: Some(watch),
            worker: Some(worker),
        })
    }

    fn stop_running(&self, running: &mut Running) {
        running.stop.store(true, Ordering::Release);
        drop(running.watch.take());
        self.recent.notify_all();
        if let Some(worker) = running.worker.take()
            && worker.join().is_err()
        {
            tracing::warn!("clipboard worker thread panicked");
        }
    }
}

impl Drop for ClipboardCapture {
    fn drop(&mut self) {
        self.set_enabled(false);
    }
}

fn run_worker(
    rx: Receiver<(ClipboardImage, Instant)>,
    dir: &Path,
    recent: &RecentIngests,
    stop: &AtomicBool,
) {
    let mut last_saved: Option<ImageFingerprint> = None;
    for (img, received_at) in rx {
        if stop.load(Ordering::Acquire) {
            break;
        }
        process_image(
            img,
            received_at,
            dir,
            recent,
            stop,
            &mut last_saved,
            HOLD_DURATION,
            RECENT_WINDOW,
            local_stem_now,
            |_| {},
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn process_image(
    img: ClipboardImage,
    received_at: Instant,
    dir: &Path,
    recent: &RecentIngests,
    stop: &AtomicBool,
    last_saved: &mut Option<ImageFingerprint>,
    hold: Duration,
    recent_window: Duration,
    stem_fn: impl FnOnce() -> String,
    mut on_saved: impl FnMut(&Path),
) {
    let fp = ImageFingerprint::of_rgba(img.width, img.height, &img.rgba);
    if *last_saved == Some(fp) {
        return;
    }

    let deadline = received_at + hold;
    let mut checked_mismatch: HashSet<PathBuf> = HashSet::new();
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let (seq, shots) = recent.snapshot_with_seq();
        let decision = decide_save(
            fp,
            received_at,
            *last_saved,
            &shots,
            recent_window,
            hold,
            |path| {
                if checked_mismatch.contains(path) {
                    return false;
                }
                let matched = file_matches_rgba(path, img.width, img.height, &img.rgba);
                if !matched {
                    checked_mismatch.insert(path.to_path_buf());
                }
                matched
            },
        );
        match decision {
            DedupeDecision::DuplicateOfLastClipboard | DedupeDecision::DuplicateOfRecentShot => {
                tracing::debug!(?decision, "skipped duplicate clipboard image");
                return;
            }
            DedupeDecision::Save => {}
        }

        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        if !recent.wait_for_change(seq, remaining, stop) {
            return;
        }
    }

    match save_png_no_overwrite(dir, &stem_fn(), &img) {
        Ok(saved) => {
            *last_saved = Some(fp);
            tracing::debug!(path = %saved.display(), "saved clipboard image");
            on_saved(&saved);
        }
        Err(err) => {
            tracing::warn!(%err, "failed to save clipboard image");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use catchup_core::{ShotDto, ShotRemoved, normalize_path};
    use catchup_index::Index;
    use catchup_watcher::WatchEvent;

    use super::*;
    use crate::pipeline::{EventSink, Origin, Pipeline};
    use crate::webp_gate::ConversionGate;

    fn sample_img(w: u32, h: u32, pixel: [u8; 4]) -> ClipboardImage {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            rgba.extend_from_slice(&pixel);
        }
        ClipboardImage {
            width: w,
            height: h,
            rgba,
        }
    }

    fn save_rgba_png(path: &Path, img: &ClipboardImage) {
        image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone())
            .unwrap()
            .save(path)
            .unwrap();
    }

    #[test]
    fn decide_save_skips_last_clipboard_duplicate() {
        let t = Instant::now();
        let fp = ImageFingerprint::of_rgba(2, 2, &[1; 16]);
        assert_eq!(
            decide_save(fp, t, Some(fp), &[], RECENT_WINDOW, HOLD_DURATION, |_| {
                false
            }),
            DedupeDecision::DuplicateOfLastClipboard
        );
        let other = ImageFingerprint::of_rgba(2, 2, &[2; 16]);
        assert_eq!(
            decide_save(
                other,
                t,
                Some(fp),
                &[],
                RECENT_WINDOW,
                HOLD_DURATION,
                |_| false
            ),
            DedupeDecision::Save
        );
    }

    #[test]
    fn decide_save_matches_recent_shot_within_window_before_and_during_hold() {
        let base = Instant::now();
        let fp = ImageFingerprint::of_rgba(10, 10, &[9; 400]);

        // 1) 직전 5초 안에 들어온 같은 크기의 파일이 픽셀까지 같으면 건너뜁니다.
        let before = RecentShot {
            ingested_at: base,
            path: PathBuf::from("match.png"),
            width: 10,
            height: 10,
        };
        assert_eq!(
            decide_save(
                fp,
                base + Duration::from_secs(3),
                None,
                std::slice::from_ref(&before),
                Duration::from_secs(5),
                Duration::from_secs(2),
                |p| p == Path::new("match.png"),
            ),
            DedupeDecision::DuplicateOfRecentShot
        );

        // 2) 5초가 지났으면 비교도 하지 않고 저장합니다.
        assert_eq!(
            decide_save(
                fp,
                base + Duration::from_secs(6),
                None,
                std::slice::from_ref(&before),
                Duration::from_secs(5),
                Duration::from_secs(2),
                |_| panic!("창 밖의 파일은 디코딩하지 않아야 합니다"),
            ),
            DedupeDecision::Save
        );

        // 3) hold 시간 안에 뒤따라 들어온 파일도 일치하면 건너뜁니다.
        let during_hold = RecentShot {
            ingested_at: base + Duration::from_millis(500),
            path: PathBuf::from("snip.png"),
            width: 10,
            height: 10,
        };
        assert_eq!(
            decide_save(
                fp,
                base,
                None,
                &[during_hold],
                Duration::from_secs(5),
                Duration::from_secs(2),
                |p| p == Path::new("snip.png"),
            ),
            DedupeDecision::DuplicateOfRecentShot
        );

        // 4) 크기가 다르거나 픽셀이 다르면 저장합니다.
        let wrong_size = RecentShot {
            ingested_at: base,
            path: PathBuf::from("other_size.png"),
            width: 11,
            height: 10,
        };
        assert_eq!(
            decide_save(
                fp,
                base,
                None,
                &[wrong_size, before],
                Duration::from_secs(5),
                Duration::from_secs(2),
                |_| false,
            ),
            DedupeDecision::Save
        );
    }

    #[test]
    fn save_png_never_overwrites_and_appends_counter() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Catchup");
        let a = sample_img(3, 2, [214, 58, 36, 255]);
        let b = sample_img(3, 2, [63, 138, 63, 255]);
        let c = sample_img(3, 2, [35, 28, 26, 255]);

        let p1 = save_png_no_overwrite(&dir, "Clipboard 2026-12-08 100000", &a).unwrap();
        let p2 = save_png_no_overwrite(&dir, "Clipboard 2026-12-08 100000", &b).unwrap();
        let p3 = save_png_no_overwrite(&dir, "Clipboard 2026-12-08 100000", &c).unwrap();

        assert_eq!(p1.file_name().unwrap(), "Clipboard 2026-12-08 100000.png");
        assert_eq!(
            p2.file_name().unwrap(),
            "Clipboard 2026-12-08 100000 (2).png"
        );
        assert_eq!(
            p3.file_name().unwrap(),
            "Clipboard 2026-12-08 100000 (3).png"
        );

        // 세 파일 모두 각자의 픽셀이 온전히 보존되어야 합니다.
        assert_eq!(image::open(&p1).unwrap().into_rgba8().into_raw(), a.rgba);
        assert_eq!(image::open(&p2).unwrap().into_rgba8().into_raw(), b.rgba);
        assert_eq!(image::open(&p3).unwrap().into_rgba8().into_raw(), c.rgba);

        // .tmp 파일은 남아 있지 않아야 합니다.
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[derive(Default, Clone)]
    struct RecordingSink(Arc<Mutex<Vec<String>>>);

    impl EventSink for RecordingSink {
        fn emit_shot(&self, event: &str, shot: &ShotDto) {
            self.0
                .lock()
                .unwrap()
                .push(format!("{event} {}", shot.file_name));
        }
        fn emit_removed(&self, removed: ShotRemoved) {
            self.0
                .lock()
                .unwrap()
                .push(format!("shot:removed {}", removed.id));
        }
        fn shot_indexed(&self) {
            self.0.lock().unwrap().push("ocr:wake".to_owned());
        }
        fn notify_new(&self, shot: &ShotDto) {
            self.0
                .lock()
                .unwrap()
                .push(format!("tray:new {}", shot.file_name));
        }
    }

    impl RecordingSink {
        fn log(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
        fn clear(&self) {
            self.0.lock().unwrap().clear();
        }
    }

    #[test]
    fn pipeline_ingests_browser_copy_once_and_skips_snipping_tool_duplicate() {
        let tmp = tempfile::tempdir().unwrap();
        let screenshots = normalize_path(&tmp.path().join("Screenshots"));
        let catchup_dir = normalize_path(&screenshots.join("Catchup"));
        let thumbs = tmp.path().join("thumbs");
        fs::create_dir_all(&screenshots).unwrap();
        fs::create_dir_all(&thumbs).unwrap();

        let rec = RecordingSink::default();
        let index = Arc::new(Index::open_in_memory().unwrap());
        let recent = Arc::new(RecentIngests::default());
        let mut pipeline = Pipeline {
            sink: Box::new(rec.clone()),
            index: index.clone(),
            gate: Arc::new(ConversionGate::default()),
            thumbs_dir: thumbs,
            recent: recent.clone(),
            folder_ids: HashMap::new(),
            user_folders: Vec::new(),
            implicit_folder: None,
            config: crate::pipeline::WatchConfig::default(),
        };
        pipeline.set_folders_split(std::slice::from_ref(&screenshots), Some(&catchup_dir));

        let stop = AtomicBool::new(false);
        let mut last_saved = None;

        // 1) 브라우저에서 이미지 복사 -> 한 장만 저장되고 파이프라인 정상 경로를 탑니다.
        let browser_img = sample_img(16, 12, [10, 20, 30, 255]);
        let mut saved_paths = Vec::new();
        process_image(
            browser_img.clone(),
            Instant::now(),
            &catchup_dir,
            &recent,
            &stop,
            &mut last_saved,
            Duration::from_millis(20),
            Duration::from_secs(5),
            || "Clipboard 2026-12-08 100000".to_owned(),
            |p| saved_paths.push(p.to_path_buf()),
        );
        assert_eq!(saved_paths.len(), 1);
        pipeline.handle(WatchEvent::Created(saved_paths[0].clone()));
        assert_eq!(
            rec.log(),
            vec![
                "shot:new Clipboard 2026-12-08 100000.png",
                "tray:new Clipboard 2026-12-08 100000.png",
                "shot:updated Clipboard 2026-12-08 100000.png",
                "ocr:wake",
            ]
        );

        // 같은 이미지를 한 번 더 복사하면 건너뜁니다.
        rec.clear();
        process_image(
            browser_img,
            Instant::now(),
            &catchup_dir,
            &recent,
            &stop,
            &mut last_saved,
            Duration::from_millis(20),
            Duration::from_secs(5),
            || "Clipboard 2026-12-08 100001".to_owned(),
            |_| panic!("같은 클립보드 이미지는 다시 저장하면 안 됩니다"),
        );
        assert!(rec.log().is_empty());

        // 2) Win+Shift+S(Snipping Tool): 파일이 먼저 들어왔을 때 중복 저장하지 않습니다.
        let snip_img = sample_img(24, 18, [200, 100, 50, 255]);
        let snip_file = screenshots.join("Snip 1.png");
        save_rgba_png(&snip_file, &snip_img);
        pipeline.ingest(&snip_file, Origin::Live).unwrap();
        process_image(
            snip_img,
            Instant::now(),
            &catchup_dir,
            &recent,
            &stop,
            &mut last_saved,
            Duration::from_millis(50),
            Duration::from_secs(5),
            || "Clipboard 2026-12-08 100002".to_owned(),
            |_| panic!("Snipping Tool 저장분과 같으므로 저장하면 안 됩니다"),
        );

        // 3) Win+Shift+S: 클립보드가 먼저 오고 대기 중에 파일이 들어와도 중복 저장하지 않습니다.
        let snip_img2 = sample_img(28, 18, [50, 150, 220, 255]);
        let snip_file2 = screenshots.join("Snip 2.png");
        save_rgba_png(&snip_file2, &snip_img2);
        let recent2 = recent.clone();
        let file_for_thread = snip_file2.clone();
        let injector = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            recent2.record(file_for_thread, 28, 18);
        });
        process_image(
            snip_img2,
            Instant::now(),
            &catchup_dir,
            &recent,
            &stop,
            &mut last_saved,
            Duration::from_millis(500),
            Duration::from_secs(5),
            || "Clipboard 2026-12-08 100003".to_owned(),
            |_| panic!("대기 중 들어온 Snipping Tool 저장분과 같으므로 저장하면 안 됩니다"),
        );
        injector.join().unwrap();

        // Catchup 폴더에는 처음 브라우저에서 복사한 파일 하나만 있어야 합니다.
        let catchup_files: Vec<_> = fs::read_dir(&catchup_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(catchup_files.len(), 1);

        // 4) 클립보드 캡처를 꺼도 이미 색인된 클립보드 스크린샷 행은 갤러리에 남고, 감시만 멈춥니다.
        rec.clear();
        pipeline.set_folders_split(std::slice::from_ref(&screenshots), None);
        assert!(rec.log().is_empty());
        assert!(
            index
                .find_by_path(&normalize_path(&saved_paths[0]))
                .unwrap()
                .is_some()
        );
        assert_eq!(
            pipeline.screen(WatchEvent::Created(catchup_dir.join("after.png"))),
            None
        );
    }

    #[test]
    fn save_edited_png_bytes_validates_png_and_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Catchup");

        assert!(save_edited_png_bytes(&dir, "Edited 2026-12-08 110000", b"").is_err());
        assert!(save_edited_png_bytes(&dir, "Edited 2026-12-08 110000", b"not a png").is_err());

        let mut png_bytes = Vec::new();
        PngEncoder::new(&mut png_bytes)
            .write_image(&[214, 58, 36, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();

        let p1 = save_edited_png_bytes(&dir, "Edited 2026-12-08 110000", &png_bytes).unwrap();
        let p2 = save_edited_png_bytes(&dir, "Edited 2026-12-08 110000", &png_bytes).unwrap();
        assert_eq!(p1.file_name().unwrap(), "Edited 2026-12-08 110000.png");
        assert_eq!(p2.file_name().unwrap(), "Edited 2026-12-08 110000 (2).png");
        assert_eq!(fs::read(&p1).unwrap(), png_bytes);
        assert_eq!(fs::read(&p2).unwrap(), png_bytes);
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn save_edited_png_bytes_to_path_writes_overwrites_and_keeps_valid_target_on_error() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("nested").join("export.png");

        let mut png_a = Vec::new();
        PngEncoder::new(&mut png_a)
            .write_image(&[214, 58, 36, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        let mut png_b = Vec::new();
        PngEncoder::new(&mut png_b)
            .write_image(&[10, 20, 30, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();

        save_edited_png_bytes_to_path(&target, &png_a).unwrap();
        assert_eq!(fs::read(&target).unwrap(), png_a);

        // 유효하지 않은 입력이면 기존 파일이 손상되거나 지워지지 않습니다.
        assert!(save_edited_png_bytes_to_path(&target, b"invalid").is_err());
        assert_eq!(fs::read(&target).unwrap(), png_a);

        // 명시적으로 선택한 경로에는 덮어씁니다.
        save_edited_png_bytes_to_path(&target, &png_b).unwrap();
        assert_eq!(fs::read(&target).unwrap(), png_b);

        let leftovers: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }
}
