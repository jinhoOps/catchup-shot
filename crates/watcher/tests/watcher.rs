//! 임시 폴더에서 실제 파일 시스템 이벤트로 감시자를 확인합니다.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use catchup_watcher::{ShotWatcher, WatchError, WatchEvent, WatchOptions, wait_until_complete};

/// 이벤트 하나를 기다리는 최대 시간. 정상이면 1초 안쪽으로 옵니다.
const EVENT_WAIT: Duration = Duration::from_secs(4);
/// "이벤트가 더 오지 않는다"를 확인할 때 기다리는 시간.
const QUIET_WAIT: Duration = Duration::from_millis(1200);

fn start(dir: &Path) -> (ShotWatcher, Receiver<WatchEvent>) {
    let (tx, rx) = mpsc::channel();
    let watcher = ShotWatcher::start(&[dir.to_path_buf()], tx).expect("watcher start");
    (watcher, rx)
}

fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|n| n.to_str())
        .expect("utf-8 file name")
}

/// 이벤트 경로를 파일 이름으로 줄여 비교하기 쉽게 만듭니다(임시 폴더 경로 표기 차이 회피).
#[derive(Debug, PartialEq, Eq)]
enum Ev {
    Created(String),
    Removed(String),
    Renamed(String, String),
}

fn short(event: &WatchEvent) -> Ev {
    match event {
        WatchEvent::Created(p) => Ev::Created(name(p).to_owned()),
        WatchEvent::Removed(p) => Ev::Removed(name(p).to_owned()),
        WatchEvent::Renamed { from, to } => Ev::Renamed(name(from).to_owned(), name(to).to_owned()),
    }
}

fn next(rx: &Receiver<WatchEvent>) -> Ev {
    match rx.recv_timeout(EVENT_WAIT) {
        Ok(event) => short(&event),
        Err(e) => panic!("expected an event, got {e:?}"),
    }
}

fn assert_quiet(rx: &Receiver<WatchEvent>) {
    match rx.recv_timeout(QUIET_WAIT) {
        Err(RecvTimeoutError::Timeout) => {}
        other => panic!("expected no event, got {other:?}"),
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    let mut f = File::create(path).expect("create");
    f.write_all(bytes).expect("write");
}

#[test]
fn chunked_write_emits_single_created_after_last_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_watcher, rx) = start(dir.path());

    let path = dir.path().join("shot.png");
    let mut file = File::create(&path).expect("create");
    for _ in 0..4 {
        file.write_all(&[0xAB; 4096]).expect("write");
        file.flush().expect("flush");
        // 크기 비교 간격(300 ms)보다 짧게 쉬어, 쓰는 동안에는 크기가 항상 달라지게 합니다.
        thread::sleep(Duration::from_millis(150));
    }
    file.write_all(&[0xCD; 4096]).expect("write");
    drop(file);
    let last_write = Instant::now();

    let event = rx.recv_timeout(EVENT_WAIT).expect("Created");
    // 마지막 쓰기 뒤에 크기를 두 번(300 ms 간격) 확인해야 하므로, 그보다 일찍 올 수 없습니다.
    let after = last_write.elapsed();
    assert!(
        after >= Duration::from_millis(250),
        "Created must arrive after the last write settled, got {after:?}"
    );
    assert_eq!(short(&event), Ev::Created("shot.png".into()));
    assert_eq!(fs::metadata(&path).expect("meta").len(), 5 * 4096);
    assert_quiet(&rx);
}

#[test]
fn created_not_emitted_while_writer_keeps_growing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_watcher, rx) = start(dir.path());

    let path = dir.path().join("growing.jpg");
    let mut file = File::create(&path).expect("create");
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1000) {
        file.write_all(&[1; 512]).expect("write");
        file.flush().expect("flush");
        thread::sleep(Duration::from_millis(100));
        assert!(
            matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "no event while the file is still growing"
        );
    }
    drop(file);
    assert_eq!(next(&rx), Ev::Created("growing.jpg".into()));
    assert_quiet(&rx);
}

#[test]
fn non_image_tmp_hidden_and_lock_files_are_ignored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_watcher, rx) = start(dir.path());

    for ignored in [
        "note.txt",
        "capture.tmp",
        "shot.png.tmp",
        ".hidden.png",
        "~lock.png",
    ] {
        write_file(&dir.path().join(ignored), b"data");
    }
    fs::remove_file(dir.path().join("note.txt")).expect("remove");
    // 하위 폴더 안의 이미지는 비재귀 감시이므로 무시됩니다.
    fs::create_dir(dir.path().join("sub")).expect("mkdir");
    write_file(&dir.path().join("sub").join("nested.png"), b"data");

    // 마지막에 진짜 이미지를 하나 만들어, 처음 받는 이벤트가 이것이어야 함을 확인합니다.
    write_file(&dir.path().join("Real.WEBP"), b"webp-bytes");
    assert_eq!(next(&rx), Ev::Created("Real.WEBP".into()));
    assert_quiet(&rx);
}

#[test]
fn delete_emits_removed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_watcher, rx) = start(dir.path());

    let path = dir.path().join("gone.png");
    write_file(&path, b"png-bytes");
    assert_eq!(next(&rx), Ev::Created("gone.png".into()));

    fs::remove_file(&path).expect("remove");
    assert_eq!(next(&rx), Ev::Removed("gone.png".into()));
    assert_quiet(&rx);
}

#[test]
fn rename_image_emits_renamed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_watcher, rx) = start(dir.path());

    let from = dir.path().join("a.png");
    write_file(&from, b"png-bytes");
    assert_eq!(next(&rx), Ev::Created("a.png".into()));

    fs::rename(&from, dir.path().join("b.png")).expect("rename");
    assert_eq!(next(&rx), Ev::Renamed("a.png".into(), "b.png".into()));
    assert_quiet(&rx);
}

#[test]
fn rename_tmp_to_image_emits_created() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_watcher, rx) = start(dir.path());

    let tmp = dir.path().join("x.tmp");
    write_file(&tmp, b"png-bytes");
    // 임시 파일 이벤트가 디바운스되어 지나갈 때까지 기다립니다(무시되어야 함).
    assert_quiet(&rx);

    fs::rename(&tmp, dir.path().join("x.png")).expect("rename");
    assert_eq!(next(&rx), Ev::Created("x.png".into()));
    assert_quiet(&rx);
}

#[test]
fn drop_stops_events_and_releases_sender() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (watcher, rx) = start(dir.path());
    drop(watcher);

    write_file(&dir.path().join("after.png"), b"png-bytes");
    // 감시자가 가진 송신자가 모두 해제되었으면 즉시 Disconnected가 됩니다.
    match rx.recv_timeout(EVENT_WAIT) {
        Err(RecvTimeoutError::Disconnected) => {}
        other => panic!("expected disconnected channel, got {other:?}"),
    }
}

#[test]
fn drop_while_file_is_pending_does_not_hang() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (watcher, rx) = start(dir.path());

    // 쓰기 중인 파일 핸들을 열어 둔 채로 감시자를 드롭합니다.
    let mut file = File::create(dir.path().join("busy.png")).expect("create");
    file.write_all(b"partial").expect("write");
    thread::sleep(Duration::from_millis(500));

    let started = Instant::now();
    drop(watcher);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "drop must not block"
    );
    drop(file);
    // 리눅스에서는 열린 파일도 배타적 열기 검사를 통과하므로 드롭 전에 Created가
    // 이미 보내졌을 수 있습니다. 남은 이벤트를 비운 뒤 채널이 닫혔는지만 확인합니다.
    loop {
        match rx.recv_timeout(EVENT_WAIT) {
            Ok(_) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => panic!("sender was not released after drop"),
        }
    }
}

#[test]
fn wait_until_complete_succeeds_on_stable_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("stable.png");
    write_file(&path, b"stable-bytes");

    let started = Instant::now();
    wait_until_complete(&path, Duration::from_millis(50), Duration::from_secs(2))
        .expect("complete");
    assert!(
        started.elapsed() >= Duration::from_millis(50),
        "needs two checks"
    );
}

#[test]
fn wait_until_complete_times_out_on_growing_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path: PathBuf = dir.path().join("growing.png");
    write_file(&path, b"start");

    let writer_path = path.clone();
    let writer = thread::spawn(move || {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&writer_path)
            .expect("open");
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(1200) {
            file.write_all(b"more").expect("write");
            file.flush().expect("flush");
            thread::sleep(Duration::from_millis(20));
        }
    });

    let result = wait_until_complete(
        &path,
        Duration::from_millis(100),
        Duration::from_millis(600),
    );
    assert!(
        matches!(result, Err(WatchError::Timeout { .. })),
        "expected timeout, got {result:?}"
    );
    writer.join().expect("writer thread");
}

#[test]
fn wait_until_complete_fails_on_missing_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let result = wait_until_complete(
        &dir.path().join("missing.png"),
        Duration::from_millis(10),
        Duration::from_millis(100),
    );
    assert!(matches!(result, Err(WatchError::Io(_))), "got {result:?}");
}

#[test]
fn recursive_option_controls_subdirectory_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sub = dir.path().join("2026-12-08");
    fs::create_dir_all(&sub).expect("create sub");

    let (_non_rec, rx) = start(dir.path());
    write_file(&sub.join("ignored.png"), b"png-bytes");
    assert_quiet(&rx);
    drop(_non_rec);

    let (tx, rx) = mpsc::channel();
    let _rec = ShotWatcher::start_with(
        &[dir.path().to_path_buf()],
        tx,
        WatchOptions {
            recursive: true,
            ..WatchOptions::default()
        },
    )
    .expect("recursive watcher");
    write_file(&sub.join("seen.png"), b"png-bytes");
    assert_eq!(next(&rx), Ev::Created("seen.png".into()));
}

/// 시그니처, 가짜 IHDR 청크, IEND로 끝나는 PNG 모양 바이트. 감시자는 디코딩하지 않고 끝 모양만 봅니다.
fn png_bytes() -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.extend_from_slice(&[0, 0, 0, 13]);
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0x1F, 0x15, 0xC4, 0x89]);
    bytes.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    bytes
}

/// 크기 안정 판정을 일부러 길게 잡은 감시자. 형식 판정이 먼저 끝나는지 가려내려고 씁니다.
fn start_slow_settle(dir: &Path, settle: Duration) -> (ShotWatcher, Receiver<WatchEvent>) {
    let (tx, rx) = mpsc::channel();
    let watcher = ShotWatcher::start_with(
        &[dir.to_path_buf()],
        tx,
        WatchOptions {
            stable_interval: settle,
            ..WatchOptions::default()
        },
    )
    .expect("watcher start");
    (watcher, rx)
}

#[test]
fn complete_png_is_created_without_waiting_for_size_settle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let settle = Duration::from_secs(3);
    let (_watcher, rx) = start_slow_settle(dir.path(), settle);

    write_file(&dir.path().join("fast.png"), &png_bytes());
    let written = Instant::now();
    assert_eq!(next(&rx), Ev::Created("fast.png".into()));
    let after = written.elapsed();
    assert!(
        after < Duration::from_millis(1500),
        "a PNG that ends with IEND must not wait {settle:?}, took {after:?}"
    );
    assert_quiet(&rx);
}

#[test]
fn png_without_iend_waits_for_size_settle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let settle = Duration::from_millis(800);
    let (_watcher, rx) = start_slow_settle(dir.path(), settle);

    let mut cut = png_bytes();
    cut.truncate(cut.len() - 5);
    write_file(&dir.path().join("cut.png"), &cut);
    let written = Instant::now();
    assert_eq!(next(&rx), Ev::Created("cut.png".into()));
    let after = written.elapsed();
    assert!(
        after >= Duration::from_millis(700),
        "a PNG without IEND must wait for the size to settle, took {after:?}"
    );
}

/// 끝까지 쓴 PNG라도 쓰는 쪽이 핸들을 쥐고 있으면 완료로 보지 않습니다(배타 열기는 Windows 전용).
#[cfg(windows)]
#[test]
fn complete_png_waits_while_writer_holds_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_watcher, rx) = start(dir.path());

    let mut file = File::create(dir.path().join("held.png")).expect("create");
    file.write_all(&png_bytes()).expect("write");
    file.flush().expect("flush");
    match rx.recv_timeout(Duration::from_millis(700)) {
        Err(RecvTimeoutError::Timeout) => {}
        other => panic!("no event while the writer holds the file, got {other:?}"),
    }
    drop(file);
    assert_eq!(next(&rx), Ev::Created("held.png".into()));
}
