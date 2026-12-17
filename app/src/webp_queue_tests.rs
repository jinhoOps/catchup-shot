//! WebP 변환기·복구·워커 테스트. 진짜 휴지통 대신 임시 폴더로 옮기는 가짜를 씁니다.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use catchup_core::{ShotDto, ShotRemoved, normalize_path};
use catchup_index::OcrStatus;
use catchup_watcher::WatchEvent;
use image::{Rgba, RgbaImage};

use super::*;
use crate::pipeline::{EventSink, Pipeline};

// --- 도우미 --------------------------------------------------------------------------------

/// 스크린샷처럼 단색 면과 글자 같은 점이 섞인 이미지. 무손실 WebP가 PNG보다 확실히 작습니다.
fn screenshot_like(width: u32, height: u32, seed: u8) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        if y < 24 {
            Rgba([32, 32, seed, 255])
        } else if (x / 7 + y / 11) % 13 == 0 {
            Rgba([20, 20, 20, 255])
        } else if x < 120 {
            Rgba([240, 240, 245, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    })
}

fn write_png(path: &Path, seed: u8) {
    screenshot_like(400, 300, seed).save(path).unwrap();
}

fn pixels(path: &Path) -> RgbaImage {
    image::open(path).unwrap().into_rgba8()
}

/// 감시 이벤트 기록(파이프라인용)과 변환기 알림 기록을 함께 남깁니다.
#[derive(Default, Clone)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, s: String) {
        self.0.lock().unwrap().push(s);
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl EventSink for Log {
    fn emit_shot(&self, event: &str, shot: &ShotDto) {
        self.push(format!("{event} {}", shot.file_name));
    }
    fn emit_removed(&self, removed: ShotRemoved) {
        self.push(format!("shot:removed {}", removed.id));
    }
    fn shot_indexed(&self) {
        self.push("ocr:wake".into());
    }
    fn notify_new(&self, shot: &ShotDto) {
        self.push(format!("tray:new {}", shot.file_name));
    }
}

impl ConvertSink for Log {
    fn shot_updated(&self, shot: &Shot) {
        let name = shot
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        self.push(format!("webp:updated {name}"));
    }
    fn shot_removed(&self, id: i64) {
        self.push(format!("webp:removed {id}"));
    }
    fn release_parked(&self) {
        self.push("gate:released".into());
    }
}

/// 가짜 휴지통: `bin` 폴더로 옮깁니다. `fail`이 켜져 있으면 거부합니다.
#[derive(Clone)]
struct Bin {
    dir: PathBuf,
    fail: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
}

impl Bin {
    fn new(root: &Path) -> Self {
        let dir = root.join("bin");
        fs::create_dir_all(&dir).unwrap();
        Self {
            dir,
            fail: Arc::default(),
            calls: Arc::default(),
        }
    }

    fn trash_fn(&self) -> OriginalRemoveFn {
        let bin = self.clone();
        Box::new(move |path| bin.trash(path))
    }

    fn trash(&self, path: &Path) -> anyhow::Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        anyhow::ensure!(!self.fail.load(Ordering::SeqCst), "file is in use");
        fs::rename(path, self.dir.join(path.file_name().unwrap()))?;
        Ok(())
    }

    fn holds(&self, name: &str) -> bool {
        self.dir.join(name).is_file()
    }
}

struct Fx {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    /// 감시 폴더.
    shots: PathBuf,
    index: Arc<Index>,
    gate: Arc<ConversionGate>,
    log: Log,
    bin: Bin,
}

impl Fx {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = normalize_path(tmp.path());
        let shots = root.join("Shots");
        fs::create_dir_all(&shots).unwrap();
        Self {
            bin: Bin::new(&root),
            _tmp: tmp,
            shots,
            root,
            index: Arc::new(Index::open_in_memory().unwrap()),
            gate: Arc::default(),
            log: Log::default(),
        }
    }

    fn pipeline(&self) -> Pipeline {
        let thumbs = self.root.join("thumbs");
        fs::create_dir_all(&thumbs).unwrap();
        let mut p = Pipeline {
            sink: Box::new(self.log.clone()),
            index: self.index.clone(),
            gate: self.gate.clone(),
            thumbs_dir: thumbs,
            recent: Default::default(),
            folder_ids: HashMap::new(),
            user_folders: Vec::new(),
            implicit_folder: None,
            config: crate::pipeline::WatchConfig::default(),
        };
        p.set_folders(std::slice::from_ref(&self.shots));
        p
    }

    fn converter(&self) -> Converter {
        self.converter_with(self.bin.trash_fn())
    }

    fn converter_with(&self, remove_original: OriginalRemoveFn) -> Converter {
        Converter {
            index: self.index.clone(),
            gate: self.gate.clone(),
            sink: Box::new(self.log.clone()),
            remove_original,
        }
    }

    /// PNG를 만들어 파이프라인으로 색인하고(썸네일 포함) OCR을 끝낸 행을 돌려줍니다.
    fn shot(&self, p: &Pipeline, name: &str, seed: u8) -> Shot {
        let path = self.shots.join(name);
        write_png(&path, seed);
        p.handle(WatchEvent::Created(path.clone()));
        let shot = self.index.find_by_path(&path).unwrap().unwrap();
        self.index
            .set_ocr(shot.id, OcrStatus::Done, Some(&format!("결제 완료 {name}")))
            .unwrap();
        self.log.take();
        self.index.get_shot(shot.id).unwrap().unwrap()
    }

    fn row(&self, id: i64) -> Shot {
        self.index.get_shot(id).unwrap().unwrap()
    }

    fn journal(&self) -> Vec<Conversion> {
        // 열린 기록과 닫힌 기록을 모두 보려고 id로 하나씩 읽습니다.
        (1..=50)
            .filter_map(|id| self.index.get_conversion(id).unwrap())
            .collect()
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.shots)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

/// 조건이 참이 될 때까지 최대 10초 기다립니다.
fn eventually(mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

// --- 한 장 변환 ------------------------------------------------------------------------------

#[test]
fn happy_path_trashes_the_original_and_switches_the_row() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "a.png", 1);
    fx.index.mark_used(shot.id, 5).unwrap();
    let shot = fx.row(shot.id);
    let original = pixels(&shot.path);
    let original_modified = fs::metadata(&shot.path).unwrap().modified().unwrap();

    let attempt = fx.converter().convert(&shot).unwrap();
    let Attempt::Converted { before, after } = attempt else {
        panic!("{attempt:?}");
    };
    assert!(after < before);

    // 원본은 폴더에서 사라져 휴지통에, 같은 이름의 .webp가 남습니다(.tmp 없음).
    assert_eq!(fx.files(), vec!["a.webp"]);
    assert!(fx.bin.holds("a.png"));
    let target = fx.shots.join("a.webp");
    assert_eq!(pixels(&target), original);
    assert_eq!(
        fs::metadata(&target).unwrap().modified().unwrap(),
        original_modified
    );

    // 같은 id, OCR 텍스트·썸네일·시각 유지, 경로·형식·크기·해시만 바뀝니다.
    let row = fx.row(shot.id);
    assert_eq!(row.path, target);
    assert_eq!(row.format.as_deref(), Some("webp"));
    assert_eq!(row.bytes, Some(after));
    assert_eq!(
        row.hash.as_deref(),
        Some(&imaging::hash_file(&target).unwrap()[..])
    );
    assert_eq!(row.ocr_text, shot.ocr_text);
    assert_eq!(row.ocr_status, OcrStatus::Done);
    assert_eq!(row.thumb_path, shot.thumb_path);
    assert_eq!(row.used_at, shot.used_at);
    assert_eq!(row.created_at, shot.created_at);
    assert_eq!(fx.index.search("결제 완료", 10).unwrap()[0].id, shot.id);

    assert_eq!(fx.log.take(), vec!["webp:updated a.webp"]);
    let journal = fx.journal();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].stage, ConversionStage::Done);
    assert_eq!(
        (journal[0].before_bytes, journal[0].after_bytes),
        (Some(before), Some(after))
    );
    let stats = fx.index.webp_stats(&fx.gate.watched_folders()).unwrap();
    assert_eq!(
        (stats.converted, stats.saved_bytes, stats.pending),
        (1, before - after, 0)
    );
}

#[test]
fn trash_failure_removes_only_our_webp_and_retries_later() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "locked.png", 2);
    let bytes = fs::read(&shot.path).unwrap();
    fx.bin.fail.store(true, Ordering::SeqCst);

    let attempt = fx.converter().convert(&shot).unwrap();
    assert_eq!(attempt, Attempt::Failed("Trash".into()));

    // 원본은 그대로, 우리가 만든 .webp는 지웠고, DB 행도 그대로입니다.
    assert_eq!(fx.files(), vec!["locked.png"]);
    assert_eq!(fs::read(&shot.path).unwrap(), bytes);
    assert_eq!(fx.row(shot.id), shot);
    assert!(fx.log.take().is_empty());

    // 실패로 남고, 다시 시도할 시각이 정해집니다(바로 다시 집지 않음).
    let journal = fx.journal();
    assert_eq!(journal[0].stage, ConversionStage::Failed);
    assert_eq!(journal[0].reason.as_deref(), Some("Trash"));
    let retry_at = journal[0].retry_at.expect("retry later");
    let now = now_ms();
    assert!(retry_at >= now + duration_ms(RETRY_BASE) - 5_000);
    assert!(
        fx.index
            .webp_candidates(now, now, &fx.gate.watched_folders(), 10, false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fx.index
            .webp_candidates(retry_at, retry_at, &fx.gate.watched_folders(), 10, false)
            .unwrap()
            .len(),
        1
    );

    // 두 번째 실패는 간격이 두 배.
    let second = fx.converter().convert(&shot).unwrap();
    assert_eq!(second, Attempt::Failed("Trash".into()));
    let journal = fx.journal();
    let gap1 = journal[0].retry_at.unwrap() - journal[0].updated_at;
    let gap2 = journal[1].retry_at.unwrap() - journal[1].updated_at;
    assert_eq!(gap2, gap1 * 2);

    // 풀리면 성공합니다.
    fx.bin.fail.store(false, Ordering::SeqCst);
    assert!(matches!(
        fx.converter().convert(&shot).unwrap(),
        Attempt::Converted { .. }
    ));
    assert_eq!(fx.files(), vec!["locked.webp"]);
}

#[test]
fn retry_backoff_doubles_and_gives_up() {
    assert_eq!(retry_after(1), Some(RETRY_BASE));
    assert_eq!(retry_after(2), Some(RETRY_BASE * 2));
    assert_eq!(retry_after(3), Some(RETRY_BASE * 4));
    assert!(retry_after(MAX_ATTEMPTS - 1).unwrap() <= RETRY_MAX);
    assert_eq!(retry_after(MAX_ATTEMPTS), None);
}

#[test]
fn reverification_mismatch_keeps_the_original_and_never_retries() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "b.png", 3);
    let bytes = fs::read(&shot.path).unwrap();
    // 확정 뒤 원본과 다른 픽셀의 .webp가 있다고 칩니다(다른 이미지를 WebP로 저장).
    let target = fx.shots.join("b.webp");
    screenshot_like(400, 300, 99)
        .save_with_format(&target, image::ImageFormat::WebP)
        .unwrap();
    let journal = fx.index.begin_conversion(&shot, &target, now_ms()).unwrap();

    let conv = fx.converter();
    let attempt = conv
        .commit(journal, &shot, &shot.path, &target, 100, 10)
        .unwrap();
    assert_eq!(attempt, Attempt::Failed("Reverify".into()));
    assert_eq!(fx.files(), vec!["b.png"]);
    assert_eq!(fs::read(&shot.path).unwrap(), bytes);
    assert_eq!(fx.bin.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fx.row(shot.id), shot);
    let row = fx.index.get_conversion(journal).unwrap().unwrap();
    assert_eq!(row.stage, ConversionStage::Failed);
    assert_eq!(row.retry_at, None);
    let now = now_ms() + 10 * duration_ms(RETRY_MAX);
    assert!(
        fx.index
            .webp_candidates(now, now, &fx.gate.watched_folders(), 10, false)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn broken_png_fails_without_touching_anything() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "c.png", 4);
    // 색인 뒤 파일이 깨졌습니다(서명만 PNG).
    fs::write(&shot.path, b"\x89PNG\r\n\x1a\n broken").unwrap();

    let attempt = fx.converter().convert(&shot).unwrap();
    assert!(matches!(attempt, Attempt::Failed(_)), "{attempt:?}");
    assert_eq!(fx.files(), vec!["c.png"]);
    assert_eq!(fx.bin.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fx.row(shot.id), shot);
    assert_eq!(fx.journal()[0].retry_at, None);
}

#[test]
fn existing_webp_is_never_touched_and_the_skip_is_remembered() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "d.png", 5);
    let mine = fx.shots.join("d.webp");
    fs::write(&mine, b"user's own file").unwrap();

    let attempt = fx.converter().convert(&shot).unwrap();
    assert_eq!(attempt, Attempt::Skipped("TargetExists".into()));
    assert_eq!(fs::read(&mine).unwrap(), b"user's own file");
    assert!(shot.path.is_file());
    let now = now_ms() + 10 * duration_ms(RETRY_MAX);
    assert!(
        fx.index
            .webp_candidates(now, now, &fx.gate.watched_folders(), 10, false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fx.index
            .webp_stats(&fx.gate.watched_folders())
            .unwrap()
            .pending,
        0
    );
}

// --- 감시 이벤트 -----------------------------------------------------------------------------

/// 휴지통으로 보내는 순간(관문이 잡혀 있는 동안) 감시자가 이벤트를 보낸 것처럼 파이프라인에 넣습니다.
fn trash_with_events(
    fx: &Fx,
    p: Arc<Mutex<Pipeline>>,
    src: PathBuf,
    target: PathBuf,
) -> OriginalRemoveFn {
    let bin = fx.bin.clone();
    Box::new(move |path| {
        bin.trash(path)?;
        let p = p.lock().unwrap();
        p.handle(WatchEvent::Created(target.clone()));
        p.handle(WatchEvent::Removed(src.clone()));
        Ok(())
    })
}

#[test]
fn watcher_events_during_a_conversion_do_not_create_or_remove_shots() {
    let fx = Fx::new();
    let p = Arc::new(Mutex::new(fx.pipeline()));
    let shot = fx.shot(&p.lock().unwrap(), "e.png", 6);
    let target = fx.shots.join("e.webp");
    let conv = fx.converter_with(trash_with_events(
        &fx,
        p.clone(),
        shot.path.clone(),
        target.clone(),
    ));

    assert!(matches!(
        conv.convert(&shot).unwrap(),
        Attempt::Converted { .. }
    ));
    // 관문이 이벤트를 붙잡았다가 변환이 끝난 뒤 풀었습니다.
    assert_eq!(fx.log.take(), vec!["webp:updated e.webp", "gate:released"]);
    // 파이프라인이 풀린 이벤트를 처리해도(다음 메시지 전에) 아무 일도 없습니다.
    let p = p.lock().unwrap();
    p.flush_parked();
    // 늦게 온 이벤트도 마찬가지입니다.
    p.handle(WatchEvent::Created(target.clone()));
    p.handle(WatchEvent::Removed(shot.path.clone()));
    assert!(fx.log.take().is_empty(), "no new shot, popup or removal");
    let row = fx.row(shot.id);
    assert_eq!(row.path, target);
    assert_eq!(row.ocr_text, shot.ocr_text);
    assert_eq!(fx.index.list_shots(None, 10).unwrap().items.len(), 1);
}

#[test]
fn events_reach_the_pipeline_when_the_user_removed_the_original_mid_conversion() {
    let fx = Fx::new();
    let p = Arc::new(Mutex::new(fx.pipeline()));
    let shot = fx.shot(&p.lock().unwrap(), "f.png", 7);
    let target = fx.shots.join("f.webp");
    let (src, pp) = (shot.path.clone(), p.clone());
    // 사용자가 원본을 지운 뒤라 휴지통이 실패합니다.
    let conv = fx.converter_with(Box::new(move |path| {
        fs::remove_file(path)?;
        pp.lock().unwrap().handle(WatchEvent::Removed(src.clone()));
        anyhow::bail!("not found")
    }));

    // .webp가 유일한 사본이므로 지우지 않고 DB를 마저 바꿉니다.
    assert!(matches!(
        conv.convert(&shot).unwrap(),
        Attempt::Converted { .. }
    ));
    let p = p.lock().unwrap();
    p.flush_parked();
    assert_eq!(fx.row(shot.id).path, target);
    assert!(target.is_file());
    assert_eq!(fx.log.take(), vec!["webp:updated f.webp", "gate:released"]);
}

#[test]
fn failed_conversion_releases_events_that_then_apply_normally() {
    let fx = Fx::new();
    let p = Arc::new(Mutex::new(fx.pipeline()));
    let shot = fx.shot(&p.lock().unwrap(), "g.png", 8);
    let target = fx.shots.join("g.webp");
    let pp = p.clone();
    let t = target.clone();
    let conv = fx.converter_with(Box::new(move |_path| {
        // 휴지통이 거부하기 전에 감시자가 .webp 생성을 알렸습니다.
        pp.lock().unwrap().handle(WatchEvent::Created(t.clone()));
        anyhow::bail!("in use")
    }));
    assert_eq!(
        conv.convert(&shot).unwrap(),
        Attempt::Failed("Trash".into())
    );
    let p = p.lock().unwrap();
    p.flush_parked();
    // 지운 .webp에 대한 늦은 생성 이벤트는 조용히 넘어갑니다.
    assert_eq!(fx.log.take(), vec!["gate:released"]);
    assert!(!target.exists());
    assert_eq!(fx.row(shot.id), shot);
    assert_eq!(fx.index.list_shots(None, 10).unwrap().items.len(), 1);
}

#[test]
fn backfill_skips_files_held_by_a_conversion() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let held = fx.shots.join("h.webp");
    write_png(&held, 9);
    let wake = || {};
    let hold = fx.gate.hold(&[&held], &wake);
    p.backfill(&fx.shots);
    assert!(fx.index.find_by_path(&held).unwrap().is_none());
    drop(hold);
    p.backfill(&fx.shots);
    assert!(fx.index.find_by_path(&held).unwrap().is_some());
}

// --- 크래시 복구 -----------------------------------------------------------------------------

/// 변환이 `.webp`를 확정한 뒤 앱이 꺼진 상태를 만듭니다. `stage`까지 기록이 남습니다.
fn interrupted(fx: &Fx, shot: &Shot, stage: ConversionStage) -> (i64, PathBuf) {
    let journal = fx
        .index
        .begin_conversion(shot, &imaging::webp_target_path(&shot.path), now_ms())
        .unwrap();
    let ConvertOutcome::Converted {
        target,
        before_bytes,
        after_bytes,
    } = imaging::convert_to_webp(&shot.path).unwrap()
    else {
        panic!("not converted");
    };
    if stage == ConversionStage::Committed {
        fx.index
            .mark_conversion_committed(journal, before_bytes, after_bytes, now_ms())
            .unwrap();
    }
    (journal, target)
}

#[test]
fn recovery_finishes_when_both_files_match() {
    for stage in [ConversionStage::Converting, ConversionStage::Committed] {
        let fx = Fx::new();
        let p = fx.pipeline();
        let shot = fx.shot(&p, "r1.png", 10);
        let (journal, target) = interrupted(&fx, &shot, stage);
        fs::write(imaging::webp_tmp_path(&shot.path), b"leftover").unwrap();

        assert_eq!(fx.converter().recover(), 1);
        assert_eq!(fx.files(), vec!["r1.webp"], "{stage:?}");
        assert!(fx.bin.holds("r1.png"));
        let row = fx.row(shot.id);
        assert_eq!(row.path, target);
        assert_eq!(row.ocr_text, shot.ocr_text);
        let j = fx.index.get_conversion(journal).unwrap().unwrap();
        assert_eq!(j.stage, ConversionStage::Done);
        assert!(j.before_bytes.is_some() && j.after_bytes.is_some());
        assert_eq!(fx.log.take(), vec!["webp:updated r1.webp"]);
    }
}

#[test]
fn recovery_deletes_our_webp_when_pixels_differ() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "r2.png", 11);
    let (journal, _target) = interrupted(&fx, &shot, ConversionStage::Committed);
    // 꺼진 사이 사용자가 원본을 고쳤습니다(크기·시각이 바뀜).
    std::thread::sleep(Duration::from_millis(20));
    write_png(&shot.path, 200);
    let edited = fs::read(&shot.path).unwrap();

    fx.converter().recover();
    assert_eq!(fx.files(), vec!["r2.png"]);
    assert_eq!(fs::read(&shot.path).unwrap(), edited);
    assert_eq!(fx.bin.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fx.row(shot.id), shot);
    let j = fx.index.get_conversion(journal).unwrap().unwrap();
    assert_eq!(j.stage, ConversionStage::Failed);
    assert_eq!(j.reason.as_deref(), Some("RecoverMismatch"));
}

#[test]
fn recovery_never_deletes_a_webp_that_is_not_ours() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "r3.png", 12);
    let target = fx.shots.join("r3.webp");
    // 변환을 부르기 직전에 꺼졌고, 같은 이름의 .webp는 사용자 파일입니다.
    let journal = fx.index.begin_conversion(&shot, &target, now_ms()).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    screenshot_like(50, 50, 1)
        .save_with_format(&target, image::ImageFormat::WebP)
        .unwrap();
    let theirs = fs::read(&target).unwrap();

    fx.converter().recover();
    assert_eq!(fs::read(&target).unwrap(), theirs);
    assert!(shot.path.is_file());
    assert_eq!(fx.bin.calls.load(Ordering::SeqCst), 0);
    let j = fx.index.get_conversion(journal).unwrap().unwrap();
    assert_eq!(j.stage, ConversionStage::Failed);
    assert_eq!(j.reason.as_deref(), Some("RecoverTargetNotOurs"));
}

#[test]
fn recovery_trash_failure_rolls_back() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "r4.png", 13);
    let (journal, target) = interrupted(&fx, &shot, ConversionStage::Committed);
    fx.bin.fail.store(true, Ordering::SeqCst);
    fx.converter().recover();
    assert!(!target.exists());
    assert!(shot.path.is_file());
    assert_eq!(fx.row(shot.id), shot);
    let j = fx.index.get_conversion(journal).unwrap().unwrap();
    assert_eq!(
        (j.stage, j.retry_at.is_some()),
        (ConversionStage::Failed, true)
    );
}

#[test]
fn recovery_with_only_the_webp_finishes_the_db_update() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "r5.png", 14);
    let (journal, target) = interrupted(&fx, &shot, ConversionStage::Committed);
    // 원본은 휴지통으로 갔고 DB를 바꾸기 전에 꺼졌습니다.
    fx.bin.trash(&shot.path).unwrap();

    fx.converter().recover();
    assert_eq!(fx.files(), vec!["r5.webp"]);
    let row = fx.row(shot.id);
    assert_eq!(row.path, target);
    assert_eq!(row.format.as_deref(), Some("webp"));
    assert_eq!(row.ocr_text, shot.ocr_text);
    assert_eq!(
        fx.index.get_conversion(journal).unwrap().unwrap().stage,
        ConversionStage::Done
    );
    // 이미 휴지통에 간 원본을 다시 보내지 않습니다.
    assert_eq!(fx.bin.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn recovery_with_only_the_source_removes_the_tmp_and_retries_later() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "r6.png", 15);
    let journal = fx
        .index
        .begin_conversion(&shot, &fx.shots.join("r6.webp"), now_ms())
        .unwrap();
    let tmp = imaging::webp_tmp_path(&shot.path);
    fs::write(&tmp, b"half written").unwrap();

    fx.converter().recover();
    assert_eq!(fx.files(), vec!["r6.png"]);
    assert_eq!(fx.row(shot.id), shot);
    let j = fx.index.get_conversion(journal).unwrap().unwrap();
    assert_eq!(j.stage, ConversionStage::Failed);
    assert_eq!(j.reason.as_deref(), Some("Interrupted"));
    assert!(j.retry_at.is_some());
}

#[test]
fn recovery_with_neither_file_gives_up() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "r7.png", 16);
    let journal = fx
        .index
        .begin_conversion(&shot, &fx.shots.join("r7.webp"), now_ms())
        .unwrap();
    fs::remove_file(&shot.path).unwrap();
    fx.converter().recover();
    let j = fx.index.get_conversion(journal).unwrap().unwrap();
    assert_eq!(
        (j.stage, j.reason.as_deref(), j.retry_at),
        (ConversionStage::Failed, Some("Missing"), None)
    );
    assert!(fx.index.open_conversions().unwrap().is_empty());
}

// --- 워커 --------------------------------------------------------------------------------------

fn spawn_worker(fx: &Fx, enabled: bool, policy: PowerPolicy, min_age: Duration) -> WebpHandle {
    spawn(
        fx.converter(),
        Options {
            enabled,
            ocr_disabled: false,
            policy,
            min_age,
            pause_between: Duration::ZERO,
        },
    )
    .unwrap()
}

#[test]
fn worker_runs_only_when_enabled_and_on_ac() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let a = fx.shot(&p, "w1.png", 20);
    let h = spawn_worker(&fx, false, PowerPolicy::Normal, Duration::ZERO);
    thread::sleep(Duration::from_millis(150));
    assert!(fx.row(a.id).path.ends_with("w1.png"), "disabled");

    h.set_policy(PowerPolicy::Throttle);
    h.set_enabled(true);
    thread::sleep(Duration::from_millis(150));
    assert!(fx.row(a.id).path.ends_with("w1.png"), "on battery");
    h.set_policy(PowerPolicy::Paused);
    thread::sleep(Duration::from_millis(100));
    assert!(fx.row(a.id).path.ends_with("w1.png"), "paused");

    h.set_policy(PowerPolicy::Normal);
    eventually(|| fx.row(a.id).path.ends_with("w1.webp"));

    // 끄면 새 장이 와도 바꾸지 않습니다.
    h.set_enabled(false);
    thread::sleep(Duration::from_millis(50));
    let b = fx.shot(&p, "w2.png", 21);
    h.wake();
    thread::sleep(Duration::from_millis(150));
    assert!(fx.row(b.id).path.ends_with("w2.png"));
    h.set_enabled(true);
    eventually(|| fx.row(b.id).path.ends_with("w2.webp"));
    h.stop();
}

#[test]
fn worker_converts_oldest_first_one_at_a_time() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let names = ["o1.png", "o2.png", "o3.png"];
    let shots: Vec<Shot> = names
        .iter()
        .enumerate()
        .map(|(i, n)| fx.shot(&p, n, 30 + i as u8))
        .collect();
    let h = spawn_worker(&fx, true, PowerPolicy::Normal, Duration::ZERO);
    eventually(|| {
        fx.index
            .webp_stats(&fx.gate.watched_folders())
            .unwrap()
            .converted
            == 3
    });
    h.stop();
    let order: Vec<String> = fx
        .log
        .take()
        .into_iter()
        .filter(|l| l.starts_with("webp:updated"))
        .collect();
    let mut expected: Vec<(i64, &str)> = shots
        .iter()
        .zip(names)
        .map(|(s, n)| (s.created_at, n))
        .collect();
    expected.sort_by_key(|&(at, _)| at);
    let expected: Vec<String> = expected
        .iter()
        .map(|(_, n)| format!("webp:updated {}", n.replace(".png", ".webp")))
        .collect();
    assert_eq!(order, expected);
    assert_eq!(fx.files(), vec!["o1.webp", "o2.webp", "o3.webp"]);
}

#[test]
fn worker_waits_for_the_age_rule_without_being_woken() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let min_age = Duration::from_millis(400);
    let h = spawn_worker(&fx, true, PowerPolicy::Normal, min_age);
    thread::sleep(Duration::from_millis(50));
    // 파일 시각이 지금인 새 장. OCR이 끝났다고 깨웁니다(회차 끝).
    let path = fx.shots.join("young.png");
    write_png(&path, 40);
    p.handle(WatchEvent::Created(path.clone()));
    let shot = fx.index.find_by_path(&path).unwrap().unwrap();
    fx.index.set_ocr(shot.id, OcrStatus::Done, None).unwrap();
    h.wake();
    thread::sleep(Duration::from_millis(100));
    assert!(fx.row(shot.id).path.ends_with("young.png"), "too young");
    // 더 깨우지 않아도 나이가 차면 바뀝니다.
    eventually(|| fx.row(shot.id).path.ends_with("young.webp"));
    h.stop();
}

#[test]
fn worker_records_a_skip_once_and_does_not_loop() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "s.png", 50);
    fs::write(fx.shots.join("s.webp"), b"mine").unwrap();
    let h = spawn_worker(&fx, true, PowerPolicy::Normal, Duration::ZERO);
    eventually(|| fx.journal().len() == 1);
    for _ in 0..3 {
        h.wake();
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(fx.journal().len(), 1);
    assert_eq!(fx.journal()[0].stage, ConversionStage::Skipped);
    assert!(shot.path.is_file());
    h.stop();
}

#[test]
fn worker_backs_off_after_a_trash_failure() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let shot = fx.shot(&p, "t.png", 60);
    fx.bin.fail.store(true, Ordering::SeqCst);
    let h = spawn_worker(&fx, true, PowerPolicy::Normal, Duration::ZERO);
    // 저널 행은 인코딩 전에 생기므로, 부하가 있을 때도 휴지통 호출 자체를 기다립니다.
    eventually(|| fx.bin.calls.load(Ordering::SeqCst) == 1);
    thread::sleep(Duration::from_millis(150));
    h.wake();
    thread::sleep(Duration::from_millis(100));
    // 다시 시도할 시각 전에는 집지 않습니다(빠른 반복 없음).
    assert_eq!(fx.bin.calls.load(Ordering::SeqCst), 1);
    assert!(shot.path.is_file());
    h.stop();
}

#[test]
fn worker_ignores_shots_of_folders_that_are_no_longer_watched() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let stale = fx.shot(&p, "stale.png", 70);
    drop(p);
    // 앱이 꺼진 사이 감시 폴더를 바꿨습니다. 다음 시작 때 옛 폴더의 행은 DB에 남아 있습니다.
    let other = fx.root.join("Other");
    fs::create_dir_all(&other).unwrap();
    let mut p = Pipeline {
        sink: Box::new(fx.log.clone()),
        index: fx.index.clone(),
        gate: fx.gate.clone(),
        thumbs_dir: fx.root.join("thumbs"),
        recent: Default::default(),
        folder_ids: HashMap::new(),
        user_folders: Vec::new(),
        implicit_folder: None,
        config: crate::pipeline::WatchConfig::default(),
    };
    p.set_folders(std::slice::from_ref(&other));
    assert!(fx.index.get_shot(stale.id).unwrap().is_some());

    let h = spawn_worker(&fx, true, PowerPolicy::Normal, Duration::ZERO);
    thread::sleep(Duration::from_millis(200));
    h.stop();
    assert!(
        stale.path.is_file(),
        "original in an unwatched folder was touched"
    );
    assert_eq!(fx.bin.calls.load(Ordering::SeqCst), 0);
    assert!(fx.journal().is_empty());
    assert_eq!(
        fx.index
            .webp_stats(&fx.gate.watched_folders())
            .unwrap()
            .pending,
        0
    );
}

#[test]
fn batch_converts_young_pngs_and_sends_original_to_bin() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let a = fx.shot(&p, "young_batch.png", 71);
    let conv = fx.converter();
    // 자동 변환은 끄고 최소 나이도 1시간으로 두어도, 수동 일괄 변환은 즉시 바꿉니다.
    let h = spawn(
        conv,
        Options {
            enabled: false,
            ocr_disabled: false,
            policy: PowerPolicy::Paused,
            min_age: Duration::from_secs(3600),
            pause_between: Duration::ZERO,
        },
    )
    .unwrap();

    let res = h.convert_existing(false).unwrap();
    h.stop();

    assert_eq!(res.converted, 1);
    assert_eq!(res.skipped, 0);
    assert_eq!(res.failed, 0);
    assert!(res.saved_bytes > 0);
    assert!(fx.row(a.id).path.ends_with("young_batch.webp"));
    assert!(!fx.shots.join("young_batch.png").exists());
    // 원본은 영구 삭제되지 않고 휴지통(가짜 휴지통)으로 갑니다.
    assert!(fx.bin.holds("young_batch.png"));
}

#[test]
fn worker_converts_unread_shots_when_ocr_is_disabled() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let a = fx.shot(&p, "o1.png", 30);
    // OCR을 끈 설정에서는 읽기 대기 상태로 영영 남습니다.
    fx.index.set_ocr(a.id, OcrStatus::Pending, None).unwrap();
    let h = spawn(
        fx.converter(),
        Options {
            enabled: true,
            ocr_disabled: false,
            policy: PowerPolicy::Normal,
            min_age: Duration::ZERO,
            pause_between: Duration::ZERO,
        },
    )
    .unwrap();
    thread::sleep(Duration::from_millis(150));
    assert!(fx.row(a.id).path.ends_with("o1.png"), "OCR on: waits");

    h.set_ocr_enabled(false);
    eventually(|| fx.row(a.id).path.ends_with("o1.webp"));
    h.stop();
}

#[test]
fn worker_converts_unread_shots_while_ocr_engine_is_unavailable() {
    let fx = Fx::new();
    let p = fx.pipeline();
    let a = fx.shot(&p, "u1.png", 30);
    fx.index.set_ocr(a.id, OcrStatus::Pending, None).unwrap();
    let h = spawn(
        fx.converter(),
        Options {
            enabled: true,
            ocr_disabled: false,
            policy: PowerPolicy::Normal,
            min_age: Duration::ZERO,
            pause_between: Duration::ZERO,
        },
    )
    .unwrap();
    thread::sleep(Duration::from_millis(150));
    assert!(fx.row(a.id).path.ends_with("u1.png"), "engine ok: waits");

    h.set_ocr_unavailable(true);
    eventually(|| fx.row(a.id).path.ends_with("u1.webp"));
    h.stop();
}
