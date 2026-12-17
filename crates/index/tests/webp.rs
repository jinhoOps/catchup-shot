//! WebP 변환 기록(저널)과 후보 조회 테스트.

use std::path::{Path, PathBuf};

use catchup_core::ShotSource;
use catchup_index::{ConversionStage, Index, NewShot, OcrStatus, Shot, WebpStats};

const HOUR: i64 = 60 * 60 * 1000;
const NOW: i64 = 100 * HOUR;
const CUTOFF: i64 = NOW - HOUR;

struct Db {
    index: Index,
    folder: i64,
}

impl Db {
    fn new() -> Self {
        let index = Index::open_in_memory().unwrap();
        let folder = index.upsert_folder(Path::new("C:/s")).unwrap();
        Self { index, folder }
    }

    /// 감시 폴더의 PNG, OCR 완료.
    fn png(&self, name: &str, created_at: i64) -> Shot {
        self.add(name, created_at, "png", OcrStatus::Done)
    }

    fn add(&self, name: &str, created_at: i64, format: &str, ocr: OcrStatus) -> Shot {
        let mut new = NewShot::new(
            PathBuf::from(format!("C:/s/{name}")),
            ShotSource::File,
            created_at,
        );
        new.folder_id = Some(self.folder);
        new.format = Some(format.to_owned());
        new.bytes = Some(1000);
        new.hash = Some(name.as_bytes().to_vec());
        let shot = self.index.insert_shot(&new).unwrap();
        self.index
            .set_ocr(shot.id, ocr, Some(&format!("text {name}")))
            .unwrap();
        self.index.get_shot(shot.id).unwrap().unwrap()
    }

    fn folders(&self) -> Vec<i64> {
        vec![self.folder]
    }

    fn candidates(&self) -> Vec<String> {
        self.index
            .webp_candidates(NOW, CUTOFF, &self.folders(), 100, false)
            .unwrap()
            .iter()
            .map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }
}

fn target(shot: &Shot) -> PathBuf {
    shot.path.with_extension("webp")
}

#[test]
fn candidates_are_old_unused_ocr_finished_pngs_oldest_first() {
    let db = Db::new();
    db.png("new.png", NOW - 10);
    db.png("old.png", 1);
    db.png("mid.png", 2 * HOUR);
    let used = db.png("used.png", 3);
    db.index.mark_used(used.id, NOW - 5).unwrap();
    let used_long_ago = db.png("used_long_ago.png", 4);
    db.index.mark_used(used_long_ago.id, CUTOFF - 1).unwrap();
    db.add("jpeg.jpg", 5, "jpg", OcrStatus::Done);
    db.add("webp.webp", 6, "webp", OcrStatus::Done);
    db.add("ocr_pending.png", 7, "png", OcrStatus::Pending);
    db.add("ocr_failed.png", 8, "png", OcrStatus::Failed);
    db.add("ocr_skipped.png", 9, "png", OcrStatus::Skipped);
    // 감시 폴더가 아닌 클립보드 항목은 원본 파일이 없습니다.
    let mut clip = NewShot::new(PathBuf::from("C:/clip/c.png"), ShotSource::Clipboard, 10);
    clip.format = Some("png".into());
    let clip = db.index.insert_shot(&clip).unwrap();
    db.index.set_ocr(clip.id, OcrStatus::Done, None).unwrap();

    assert_eq!(
        db.candidates(),
        vec!["old.png", "used_long_ago.png", "ocr_failed.png", "mid.png"]
    );
    assert_eq!(
        db.index
            .webp_candidates(NOW, CUTOFF, &db.folders(), 2, false)
            .unwrap()
            .len(),
        2,
        "limit"
    );
}

#[test]
fn skipped_and_failed_block_until_the_file_changes() {
    let db = Db::new();
    let a = db.png("a.png", 1);
    let b = db.png("b.png", 2);

    let ja = db.index.begin_conversion(&a, &target(&a), NOW).unwrap();
    // 진행 중인 기록도 후보에서 뺍니다.
    assert_eq!(db.candidates(), vec!["b.png"]);
    db.index
        .end_conversion(ja, ConversionStage::Skipped, "NotSmaller", None, NOW)
        .unwrap();
    let jb = db.index.begin_conversion(&b, &target(&b), NOW).unwrap();
    db.index
        .end_conversion(jb, ConversionStage::Failed, "verification", None, NOW)
        .unwrap();
    assert!(db.candidates().is_empty());
    assert_eq!(db.index.count_failed_conversions(&b).unwrap(), 1);
    assert_eq!(db.index.count_failed_conversions(&a).unwrap(), 0);

    // 이름이 바뀌면(다른 경로) 다시 후보가 됩니다.
    db.index
        .rename_path(&a.path, Path::new("C:/s/a2.png"))
        .unwrap();
    assert_eq!(db.candidates(), vec!["a2.png"]);
}

#[test]
fn retry_at_blocks_only_until_then() {
    let db = Db::new();
    let a = db.png("a.png", 1);
    let j = db.index.begin_conversion(&a, &target(&a), NOW).unwrap();
    db.index
        .end_conversion(j, ConversionStage::Failed, "trash", Some(NOW + 500), NOW)
        .unwrap();
    assert!(db.candidates().is_empty());
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), false)
            .unwrap(),
        Some(NOW + 500)
    );
    let later = db
        .index
        .webp_candidates(NOW + 499, CUTOFF, &db.folders(), 10, false)
        .unwrap();
    assert!(later.is_empty(), "blocked until retry_at");
    let later = db
        .index
        .webp_candidates(NOW + 500, CUTOFF, &db.folders(), 10, false)
        .unwrap();
    assert_eq!(later.len(), 1);
    // 다시 시도할 장은 대기 수에 들어갑니다.
    assert_eq!(db.index.webp_stats(&db.folders()).unwrap().pending, 1);
}

#[test]
fn next_candidate_time_follows_age_and_use() {
    let db = Db::new();
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), false)
            .unwrap(),
        None
    );
    let a = db.png("a.png", NOW - 100);
    db.png("b.png", NOW - 50);
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), false)
            .unwrap(),
        Some(NOW - 100 + HOUR)
    );
    // 쓰면 그 시각부터 다시 한 시간.
    db.index.mark_used(a.id, NOW - 10).unwrap();
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), false)
            .unwrap(),
        Some(NOW - 50 + HOUR)
    );
    // OCR이 끝나지 않은 장은 OCR이 끝날 때 깨우므로 세지 않습니다.
    db.add("c.png", NOW - 90, "png", OcrStatus::Pending);
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), false)
            .unwrap(),
        Some(NOW - 50 + HOUR)
    );
    // 이미 후보인 장은 다음 시각이 아닙니다.
    db.png("old.png", 1);
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), false)
            .unwrap(),
        Some(NOW - 50 + HOUR)
    );
}

#[test]
fn finish_switches_the_row_and_keeps_ocr_text_and_search() {
    let db = Db::new();
    let a = db.png("a.png", 1);
    db.index
        .set_thumb(a.id, Path::new("C:/thumbs/1.webp"))
        .unwrap();
    db.index.mark_used(a.id, 5).unwrap();
    db.index
        .set_ocr(a.id, OcrStatus::Done, Some("결제 완료되었습니다"))
        .unwrap();
    let a = db.index.get_shot(a.id).unwrap().unwrap();
    let to = target(&a);

    let j = db.index.begin_conversion(&a, &to, NOW).unwrap();
    db.index
        .mark_conversion_committed(j, 1000, 400, NOW)
        .unwrap();
    assert_eq!(db.index.open_conversions().unwrap().len(), 1);
    let done = db
        .index
        .finish_conversion(j, a.id, &to, 400, b"newhash", NOW + 1)
        .unwrap();
    assert_eq!(done.replaced, None);
    let shot = done.shot.unwrap();
    assert_eq!(shot.id, a.id);
    assert_eq!(shot.path, to);
    assert_eq!(shot.format.as_deref(), Some("webp"));
    assert_eq!(shot.bytes, Some(400));
    assert_eq!(shot.hash.as_deref(), Some(&b"newhash"[..]));
    assert_eq!(shot.ocr_text, a.ocr_text);
    assert_eq!(shot.ocr_status, OcrStatus::Done);
    assert_eq!(shot.thumb_path, a.thumb_path);
    assert_eq!(shot.used_at, a.used_at);
    assert_eq!(shot.created_at, a.created_at);
    assert_eq!(db.index.search("결제 완료", 10).unwrap()[0].id, a.id);
    assert_eq!(db.index.search("결제", 10).unwrap()[0].id, a.id);

    let row = db.index.get_conversion(j).unwrap().unwrap();
    assert_eq!(row.stage, ConversionStage::Done);
    assert_eq!((row.before_bytes, row.after_bytes), (Some(1000), Some(400)));
    assert!(db.index.open_conversions().unwrap().is_empty());
    assert_eq!(
        db.index.webp_stats(&db.folders()).unwrap(),
        WebpStats {
            converted: 1,
            saved_bytes: 600,
            pending: 0
        }
    );

    // 다시 불러도(복구) 같은 결과.
    let again = db
        .index
        .finish_conversion(j, a.id, &to, 400, b"newhash", NOW + 2)
        .unwrap();
    assert_eq!(again.shot.unwrap().path, to);
}

#[test]
fn finish_replaces_a_stale_row_at_the_target_path() {
    let db = Db::new();
    let a = db.png("a.png", 1);
    let stale = db.add("a.webp", 2, "webp", OcrStatus::Pending);
    let j = db.index.begin_conversion(&a, &stale.path, NOW).unwrap();
    let done = db
        .index
        .finish_conversion(j, a.id, &stale.path, 10, b"h", NOW)
        .unwrap();
    assert_eq!(done.replaced, Some(stale.id));
    assert!(db.index.get_shot(stale.id).unwrap().is_none());
    assert_eq!(
        db.index.find_by_path(&stale.path).unwrap().unwrap().id,
        a.id
    );
}

#[test]
fn finish_on_a_vanished_row_still_closes_the_journal() {
    let db = Db::new();
    let a = db.png("a.png", 1);
    let j = db.index.begin_conversion(&a, &target(&a), NOW).unwrap();
    db.index.remove_by_path(&a.path).unwrap();
    let done = db
        .index
        .finish_conversion(j, a.id, &target(&a), 10, b"h", NOW)
        .unwrap();
    assert_eq!(done.shot, None);
    assert!(db.index.open_conversions().unwrap().is_empty());
}

#[test]
fn stats_count_pending_pngs_but_not_permanently_blocked_ones() {
    let db = Db::new();
    db.png("a.png", 1);
    // 1시간이 안 된 장, OCR 대기 장도 언젠가 바뀌므로 대기로 셉니다.
    db.png("fresh.png", NOW);
    db.add("ocr.png", 2, "png", OcrStatus::Pending);
    db.add("j.jpg", 3, "jpg", OcrStatus::Done);
    let skipped = db.png("skip.png", 4);
    let j = db
        .index
        .begin_conversion(&skipped, &target(&skipped), NOW)
        .unwrap();
    db.index
        .end_conversion(j, ConversionStage::Skipped, "Animated", None, NOW)
        .unwrap();
    assert_eq!(
        db.index.webp_stats(&db.folders()).unwrap(),
        WebpStats {
            converted: 0,
            saved_bytes: 0,
            pending: 3
        }
    );
}

#[test]
fn open_conversions_lists_unfinished_attempts_oldest_first() {
    let db = Db::new();
    let a = db.png("a.png", 1);
    let b = db.png("b.png", 2);
    let c = db.png("c.png", 3);
    let ja = db.index.begin_conversion(&a, &target(&a), NOW).unwrap();
    let jb = db.index.begin_conversion(&b, &target(&b), NOW).unwrap();
    db.index
        .mark_conversion_committed(jb, 1000, 10, NOW)
        .unwrap();
    let jc = db.index.begin_conversion(&c, &target(&c), NOW).unwrap();
    db.index
        .end_conversion(jc, ConversionStage::Failed, "x", None, NOW)
        .unwrap();
    let open = db.index.open_conversions().unwrap();
    assert_eq!(
        open.iter().map(|c| (c.id, c.stage)).collect::<Vec<_>>(),
        vec![
            (ja, ConversionStage::Converting),
            (jb, ConversionStage::Committed)
        ]
    );
    assert_eq!(open[0].source_path, a.path);
    assert_eq!(open[0].target_path, target(&a));
    assert_eq!(open[0].source_hash, a.hash);
    assert_eq!(open[0].before_bytes, Some(1000));
}

#[test]
fn stage_strings_round_trip() {
    for s in [
        ConversionStage::Converting,
        ConversionStage::Committed,
        ConversionStage::Done,
        ConversionStage::Failed,
        ConversionStage::Skipped,
    ] {
        assert_eq!(ConversionStage::parse(s.as_str()), Some(s));
    }
    assert_eq!(ConversionStage::parse("nope"), None);
    assert!(ConversionStage::Committed.is_open());
    assert!(!ConversionStage::Done.is_open());
}

#[test]
fn only_currently_watched_folders_are_candidates() {
    let db = Db::new();
    db.png("watched.png", 1);
    // 앱이 꺼진 사이 감시에서 뺀 폴더의 행이 남아 있습니다.
    let old = db.index.upsert_folder(Path::new("C:/old")).unwrap();
    let mut new = NewShot::new(PathBuf::from("C:/old/stale.png"), ShotSource::File, 1);
    new.folder_id = Some(old);
    new.format = Some("png".into());
    let stale = db.index.insert_shot(&new).unwrap();
    db.index.set_ocr(stale.id, OcrStatus::Done, None).unwrap();

    assert_eq!(db.candidates(), vec!["watched.png"]);
    assert!(
        db.index
            .webp_candidates(NOW, CUTOFF, &[], 10, false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(db.index.webp_stats(&db.folders()).unwrap().pending, 1);
    assert_eq!(db.index.webp_stats(&[]).unwrap().pending, 0);
    assert_eq!(db.index.webp_stats(&[db.folder, old]).unwrap().pending, 2);
    let mut young = NewShot::new(PathBuf::from("C:/old/young.png"), ShotSource::File, NOW);
    young.folder_id = Some(old);
    young.format = Some("png".into());
    let young = db.index.insert_shot(&young).unwrap();
    db.index.set_ocr(young.id, OcrStatus::Done, None).unwrap();
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), false)
            .unwrap(),
        None
    );
}

#[test]
fn batch_candidates_ignore_age_and_retry_backoff_but_respect_ocr_flag() {
    let db = Db::new();
    // 방금 만든(1시간 미만) 완료 PNG와 방금 사용한 PNG 모두 수동 일괄 변환 대상에 들어갑니다.
    let recent = db.png("recent.png", NOW);
    db.index.mark_used(recent.id, NOW).unwrap();
    // OCR 대기 중인 PNG는 include_pending_ocr가 true일 때만 포함됩니다.
    let _pending_ocr = db.add("pending.png", NOW - 10, "png", OcrStatus::Pending);
    // 일시 실패(retry_at 있음)도 수동 일괄 변환에서는 다시 시도합니다.
    let transient = db.png("transient.png", NOW - 20);
    let j1 = db
        .index
        .begin_conversion(&transient, &target(&transient), NOW - 10)
        .unwrap();
    db.index
        .end_conversion(
            j1,
            ConversionStage::Failed,
            "Trash",
            Some(NOW + HOUR),
            NOW - 5,
        )
        .unwrap();
    // 영구 실패(retry_at 없음)나 건너뜀은 제외합니다.
    let skipped = db.png("skip.png", NOW - 30);
    let j2 = db
        .index
        .begin_conversion(&skipped, &target(&skipped), NOW - 10)
        .unwrap();
    db.index
        .end_conversion(j2, ConversionStage::Skipped, "Larger", None, NOW - 5)
        .unwrap();

    let strict: Vec<String> = db
        .index
        .webp_batch_candidates(&db.folders(), false, 10)
        .unwrap()
        .into_iter()
        .map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(strict, vec!["transient.png", "recent.png"]);

    let all: Vec<String> = db
        .index
        .webp_batch_candidates(&db.folders(), true, 10)
        .unwrap()
        .into_iter()
        .map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(all, vec!["transient.png", "pending.png", "recent.png"]);
}

#[test]
fn pending_ocr_counts_as_candidate_only_when_ocr_is_off() {
    let db = Db::new();
    db.add("pending.png", 1, "png", OcrStatus::Pending);
    // OCR이 켜져 있으면 읽기가 끝날 때까지 기다립니다.
    assert!(db.candidates().is_empty());
    // OCR이 꺼져 있으면 영영 끝나지 않으므로 기다리지 않습니다.
    let off = db
        .index
        .webp_candidates(NOW, CUTOFF, &db.folders(), 10, true)
        .unwrap();
    assert_eq!(off.len(), 1);
    // 아직 한 시간이 안 된 장은 다음 후보 시각에 잡힙니다.
    db.add("young.png", NOW - 100, "png", OcrStatus::Pending);
    assert_eq!(
        db.index
            .next_webp_candidate_at(NOW, HOUR, &db.folders(), true)
            .unwrap(),
        Some(NOW - 100 + HOUR)
    );
}
