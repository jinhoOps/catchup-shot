//! `catchup-index` 통합 테스트.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use catchup_core::ShotSource;
use catchup_index::{Cursor, Index, NewShot, OcrStats, OcrStatus, Shot};

fn shot(path: &str, created_at: i64) -> NewShot {
    NewShot::new(PathBuf::from(path), ShotSource::File, created_at)
}

fn add_with_text(index: &Index, path: &str, created_at: i64, text: &str) -> Shot {
    let s = index.insert_shot(&shot(path, created_at)).unwrap();
    assert!(index.set_ocr(s.id, OcrStatus::Done, Some(text)).unwrap());
    s
}

fn ids(shots: &[Shot]) -> Vec<i64> {
    shots.iter().map(|s| s.id).collect()
}

#[test]
fn fresh_db_migrates_and_reopen_is_noop() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("catchup.db");

    let first_id = {
        let index = Index::open(&db).unwrap();
        index.insert_shot(&shot("C:/s/a.png", 1)).unwrap().id
    };

    // 다시 열어도 마이그레이션이 다시 돌지 않고 데이터가 그대로 남아야 합니다.
    let index = Index::open(&db).unwrap();
    let got = index.get_shot(first_id).unwrap().unwrap();
    assert_eq!(got.path, Path::new("C:/s/a.png"));
    drop(index);

    let conn = rusqlite::Connection::open(&db).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 4);
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn insert_shot_round_trips_all_fields() {
    let index = Index::open_in_memory().unwrap();
    let folder = index.upsert_folder(Path::new("C:/shots")).unwrap();
    assert_eq!(index.upsert_folder(Path::new("C:/shots")).unwrap(), folder);
    assert_ne!(index.upsert_folder(Path::new("D:/other")).unwrap(), folder);

    let new = NewShot {
        folder_id: Some(folder),
        path: PathBuf::from("C:/shots/x.png"),
        source: ShotSource::Clipboard,
        created_at: 1_700_000_000_000,
        width: Some(1920),
        height: Some(1080),
        bytes: Some(123_456),
        hash: Some(vec![7; 32]),
        format: Some("png".to_owned()),
        color_profile: Some(true),
    };
    let s = index.insert_shot(&new).unwrap();
    assert_eq!(s.color_profile, Some(true));
    assert!(index.set_color_profile(s.id, false).unwrap());
    assert_eq!(
        index.get_shot(s.id).unwrap().unwrap().color_profile,
        Some(false)
    );
    assert_eq!(s.folder_id, Some(folder));
    assert_eq!(s.source, ShotSource::Clipboard);
    assert_eq!(s.width, Some(1920));
    assert_eq!(s.height, Some(1080));
    assert_eq!(s.bytes, Some(123_456));
    assert_eq!(s.hash.as_deref(), Some(&[7u8; 32][..]));
    assert_eq!(s.format.as_deref(), Some("png"));
    assert_eq!(s.ocr_status, OcrStatus::Pending);
    assert_eq!(s.thumb_path, None);
    assert_eq!(s.used_at, None);

    assert!(
        index
            .set_thumb(s.id, Path::new("C:/thumbs/1.webp"))
            .unwrap()
    );
    assert!(index.mark_used(s.id, 42).unwrap());
    let got = index.get_shot(s.id).unwrap().unwrap();
    assert_eq!(
        got.thumb_path.as_deref(),
        Some(Path::new("C:/thumbs/1.webp"))
    );
    assert_eq!(got.used_at, Some(42));

    assert!(!index.set_thumb(9999, Path::new("x")).unwrap());
    assert!(!index.mark_used(9999, 1).unwrap());
    assert!(!index.set_ocr(9999, OcrStatus::Done, None).unwrap());
    assert!(index.get_shot(9999).unwrap().is_none());
}

#[test]
fn duplicate_path_insert_returns_same_row() {
    let index = Index::open_in_memory().unwrap();
    let a = index.insert_shot(&shot("C:/s/a.png", 10)).unwrap();
    let b = index.insert_shot(&shot("C:/s/a.png", 99)).unwrap();
    assert_eq!(a.id, b.id);
    // 기존 행을 그대로 돌려주므로 새 값으로 덮어쓰지 않습니다.
    assert_eq!(b.created_at, 10);
}

#[test]
fn pagination_with_duplicate_created_at() {
    let index = Index::open_in_memory().unwrap();
    // 25행, created_at은 5개씩 같은 값.
    for i in 0..25 {
        index
            .insert_shot(&shot(&format!("C:/s/{i:02}.png"), 1_000 + (i / 5)))
            .unwrap();
    }

    let mut all = Vec::new();
    let mut cursor: Option<Cursor> = None;
    let mut pages = 0;
    loop {
        let page = index.list_shots(cursor, 10).unwrap();
        pages += 1;
        assert!(page.items.len() <= 10);
        all.extend(page.items);
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
        assert!(pages < 10, "pagination did not terminate");
    }
    assert_eq!(pages, 3);
    assert_eq!(all.len(), 25);

    let unique: HashSet<i64> = all.iter().map(|s| s.id).collect();
    assert_eq!(unique.len(), 25);

    // (created_at, id) 내림차순.
    for w in all.windows(2) {
        assert!((w[0].created_at, w[0].id) > (w[1].created_at, w[1].id));
    }
}

#[test]
fn exact_page_size_has_no_trailing_cursor() {
    let index = Index::open_in_memory().unwrap();
    for i in 0..10 {
        index
            .insert_shot(&shot(&format!("C:/s/{i}.png"), i))
            .unwrap();
    }
    let page = index.list_shots(None, 10).unwrap();
    assert_eq!(page.items.len(), 10);
    assert_eq!(page.next_cursor, None);
    assert!(index.list_shots(None, 0).unwrap().items.is_empty());
}

#[test]
fn korean_search_fts_and_like() {
    let index = Index::open_in_memory().unwrap();
    let s = add_with_text(&index, "C:/s/receipt.png", 1, "결제완료 영수증");
    add_with_text(&index, "C:/s/other.png", 2, "hello world");

    assert_eq!(ids(&index.search("결제완", 10).unwrap()), vec![s.id]); // FTS
    assert_eq!(ids(&index.search("결제", 10).unwrap()), vec![s.id]); // LIKE
    assert_eq!(ids(&index.search("영수증", 10).unwrap()), vec![s.id]);
    assert_eq!(ids(&index.search("  영수증  ", 10).unwrap()), vec![s.id]);
    assert!(index.search("없음", 10).unwrap().is_empty());
    assert!(index.search("", 10).unwrap().is_empty());
    assert!(index.search("   ", 10).unwrap().is_empty());
}

#[test]
fn fuzzy_search_finds_ocr_misreads_after_exact_results() {
    let index = Index::open_in_memory().unwrap();
    // 만화 컷 OCR 결과: "무량공처"를 "무랑공서"로 읽음
    let misread = add_with_text(&index, "C:/s/manga.png", 300, "'무랑공서");
    let exact = add_with_text(&index, "C:/s/exact.png", 100, "무량공처 설명");
    let spaced = add_with_text(&index, "C:/s/spaced.png", 200, "무량 공처");
    add_with_text(&index, "C:/s/other.png", 400, "무료 배송 처리");

    // 정확한 결과가 먼저, 근사 결과는 가까운 순(띄어쓰기만 다름 → 비슷한 자모 둘)
    assert_eq!(
        ids(&index.search("무량공처", 10).unwrap()),
        vec![exact.id, spaced.id, misread.id]
    );
    // 정확한 결과로 다 찼으면 근사 검색을 하지 않습니다.
    assert_eq!(ids(&index.search("무량공처", 1).unwrap()), vec![exact.id]);
    // 2음절 이하는 근사 검색 없음
    assert!(
        index
            .search("무랑", 10)
            .unwrap()
            .iter()
            .all(|s| s.id != exact.id)
    );
}

#[test]
fn fts_results_are_ranked_by_relevance_then_newest() {
    let index = Index::open_in_memory().unwrap();
    // 한 번만 나오고 긴 글 < 여러 번 나오는 짧은 글. 시간 순서와 반대로 둡니다.
    let weak = add_with_text(
        &index,
        "C:/s/1.png",
        300,
        "오늘의 메뉴와 공지사항 그리고 영수증 이야기와 다른 긴 문장들이 이어집니다",
    );
    let strong = add_with_text(&index, "C:/s/2.png", 100, "영수증 영수증 영수증");
    // 같은 텍스트(같은 점수)는 최신순
    let tie_old = add_with_text(&index, "C:/s/3.png", 150, "영수증 사본");
    let tie_new = add_with_text(&index, "C:/s/4.png", 200, "영수증 사본");

    assert_eq!(
        ids(&index.search("영수증", 10).unwrap()),
        vec![strong.id, tie_new.id, tie_old.id, weak.id]
    );
    assert_eq!(
        ids(&index.search("영수증", 2).unwrap()),
        vec![strong.id, tie_new.id]
    );
}

#[test]
fn like_results_are_newest_first_and_limited() {
    let index = Index::open_in_memory().unwrap();
    let old = add_with_text(&index, "C:/s/1.png", 100, "영수증 하나");
    let new = add_with_text(&index, "C:/s/2.png", 200, "영수증 영수증 둘");
    let mid = add_with_text(&index, "C:/s/3.png", 150, "또 영수증");

    assert_eq!(
        ids(&index.search("영수", 10).unwrap()),
        vec![new.id, mid.id, old.id]
    );
    assert_eq!(ids(&index.search("영수", 2).unwrap()), vec![new.id, mid.id]);
}

#[test]
fn updating_ocr_text_updates_search() {
    let index = Index::open_in_memory().unwrap();
    let s = add_with_text(&index, "C:/s/a.png", 1, "결제완료 영수증");
    assert_eq!(ids(&index.search("영수증", 10).unwrap()), vec![s.id]);

    index
        .set_ocr(s.id, OcrStatus::Done, Some("배송 조회"))
        .unwrap();
    assert!(index.search("영수증", 10).unwrap().is_empty());
    assert!(index.search("결제", 10).unwrap().is_empty());
    assert_eq!(ids(&index.search("배송 조회", 10).unwrap()), vec![s.id]);

    index.set_ocr(s.id, OcrStatus::Failed, None).unwrap();
    assert!(index.search("배송 조회", 10).unwrap().is_empty());
}

#[test]
fn remove_by_path_removes_from_search() {
    let index = Index::open_in_memory().unwrap();
    let s = add_with_text(&index, "C:/s/a.png", 1, "결제완료 영수증");
    assert!(index.remove_by_path(Path::new("C:/s/a.png")).unwrap());
    assert!(!index.remove_by_path(Path::new("C:/s/a.png")).unwrap());
    assert!(index.get_shot(s.id).unwrap().is_none());
    assert!(index.search("영수증", 10).unwrap().is_empty());
    assert!(index.search("결제", 10).unwrap().is_empty());

    // FTS 인덱스가 깨지지 않았는지 확인합니다.
    let other = add_with_text(&index, "C:/s/b.png", 2, "영수증 다시");
    assert_eq!(ids(&index.search("영수증", 10).unwrap()), vec![other.id]);
}

#[test]
fn special_characters_do_not_error() {
    let index = Index::open_in_memory().unwrap();
    let s = add_with_text(&index, "C:/s/a.png", 1, r#"100% "quoted" a_b c\d"#);
    add_with_text(&index, "C:/s/b.png", 2, "100 percent axb");

    for q in [
        "\"",
        "\"\"",
        "\"\"\"",
        "%",
        "_",
        "%%",
        "__",
        "\\",
        "a\"b",
        "OR",
        "a*",
        "NEAR(",
        "-x",
        "\"quoted\"",
        "'; DROP TABLE shots; --",
    ] {
        index.search(q, 10).unwrap();
    }

    // 와일드카드가 아니라 글자 그대로 매칭돼야 합니다.
    assert_eq!(ids(&index.search("%", 10).unwrap()), vec![s.id]);
    assert_eq!(ids(&index.search("_", 10).unwrap()), vec![s.id]);
    assert_eq!(ids(&index.search("a_", 10).unwrap()), vec![s.id]);
    assert_eq!(ids(&index.search("\\", 10).unwrap()), vec![s.id]);
    assert_eq!(ids(&index.search("0% \"q", 10).unwrap()), vec![s.id]);
    assert_eq!(ids(&index.search("\"quoted\"", 10).unwrap()), vec![s.id]);
}

#[test]
fn rename_path_moves_row_and_replaces_target() {
    let index = Index::open_in_memory().unwrap();
    let a = add_with_text(&index, "C:/s/a.png", 1, "영수증");
    let b = index.insert_shot(&shot("C:/s/b.png", 2)).unwrap();

    assert!(
        index
            .rename_path(Path::new("C:/s/a.png"), Path::new("C:/s/c.png"))
            .unwrap()
    );
    let got = index.get_shot(a.id).unwrap().unwrap();
    assert_eq!(got.path, Path::new("C:/s/c.png"));
    assert_eq!(ids(&index.search("영수증", 10).unwrap()), vec![a.id]);

    assert!(
        !index
            .rename_path(Path::new("C:/s/missing.png"), Path::new("C:/s/z.png"))
            .unwrap()
    );
    assert!(
        index
            .rename_path(Path::new("C:/s/c.png"), Path::new("C:/s/c.png"))
            .unwrap()
    );

    // 덮어쓰기 rename: 대상 경로의 기존 행은 지워집니다.
    assert!(
        index
            .rename_path(Path::new("C:/s/c.png"), Path::new("C:/s/b.png"))
            .unwrap()
    );
    assert!(index.get_shot(b.id).unwrap().is_none());
    let got = index.get_shot(a.id).unwrap().unwrap();
    assert_eq!(got.path, Path::new("C:/s/b.png"));
    assert_eq!(ids(&index.search("영수증", 10).unwrap()), vec![a.id]);
}

#[test]
fn pending_ocr_lists_only_pending_newest_first() {
    let index = Index::open_in_memory().unwrap();
    let a = index.insert_shot(&shot("C:/s/a.png", 1)).unwrap();
    let b = index.insert_shot(&shot("C:/s/b.png", 2)).unwrap();
    let c = index.insert_shot(&shot("C:/s/c.png", 3)).unwrap();
    index
        .set_ocr(b.id, OcrStatus::Done, Some("텍스트"))
        .unwrap();

    assert_eq!(ids(&index.pending_ocr(10).unwrap()), vec![c.id, a.id]);
    assert_eq!(ids(&index.pending_ocr(1).unwrap()), vec![c.id]);
    assert_eq!(index.count_pending_ocr().unwrap(), 2);

    index.set_ocr(a.id, OcrStatus::Skipped, None).unwrap();
    index.set_ocr(c.id, OcrStatus::Failed, None).unwrap();
    assert!(index.pending_ocr(10).unwrap().is_empty());
    assert_eq!(index.count_pending_ocr().unwrap(), 0);
    assert_eq!(
        index.get_shot(a.id).unwrap().unwrap().ocr_status,
        OcrStatus::Skipped
    );
}

#[test]
fn shot_and_page_are_serde() {
    let index = Index::open_in_memory().unwrap();
    let s = index.insert_shot(&shot("C:/s/a.png", 1)).unwrap();
    let page = index.list_shots(None, 10).unwrap();
    assert_eq!(page.items, vec![s]);
    // Shot/Page가 serde로 UI에 넘어갈 수 있는지 컴파일 타임에 확인합니다.
    fn assert_serde<T: serde::Serialize + serde::de::DeserializeOwned>() {}
    assert_serde::<catchup_index::Page>();
    assert_serde::<Shot>();
}

#[test]
fn fts_index_stays_consistent_after_mutations() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("catchup.db");
    {
        let index = Index::open(&db).unwrap();
        let a = add_with_text(&index, "C:/s/a.png", 1, "결제완료 영수증");
        let b = index.insert_shot(&shot("C:/s/b.png", 2)).unwrap();
        add_with_text(&index, "C:/s/c.png", 3, "배송 조회");
        index
            .set_ocr(a.id, OcrStatus::Done, Some("수정된 텍스트"))
            .unwrap();
        index
            .set_ocr(b.id, OcrStatus::Done, Some("새 텍스트"))
            .unwrap();
        index
            .rename_path(Path::new("C:/s/a.png"), Path::new("C:/s/b.png"))
            .unwrap();
        index.remove_by_path(Path::new("C:/s/c.png")).unwrap();
    }
    let conn = rusqlite::Connection::open(&db).unwrap();
    // 외부 콘텐츠 테이블과 FTS 색인이 어긋나면 오류를 냅니다.
    conn.execute(
        "INSERT INTO shots_fts(shots_fts, rank) VALUES ('integrity-check', 1)",
        [],
    )
    .unwrap();
}

#[test]
fn find_by_path_returns_row_or_none() {
    let index = Index::open_in_memory().expect("open");
    let inserted = index.insert_shot(&shot("/s/a.png", 1)).expect("insert");
    let found = index
        .find_by_path(Path::new("/s/a.png"))
        .expect("find")
        .expect("row");
    assert_eq!(found.id, inserted.id);
    assert!(
        index
            .find_by_path(Path::new("/s/missing.png"))
            .expect("find")
            .is_none()
    );
}

/// Windows 경로는 대소문자를 구분하지 않으므로 DB도 그렇게 비교합니다.
#[test]
fn paths_compare_case_insensitively() {
    let index = Index::open_in_memory().expect("open");
    let a = index.insert_shot(&shot("/S/Shot.PNG", 1)).expect("insert");
    let b = index
        .insert_shot(&shot("/s/shot.png", 2))
        .expect("insert dup");
    assert_eq!(a.id, b.id, "case-only duplicate must map to the same row");
    assert!(
        index
            .find_by_path(Path::new("/s/SHOT.png"))
            .expect("find")
            .is_some()
    );
}

#[test]
fn case_only_rename_keeps_the_row() {
    let index = Index::open_in_memory().expect("open");
    let a = index.insert_shot(&shot("/s/a.png", 1)).expect("insert");
    assert!(
        index
            .rename_path(Path::new("/s/a.png"), Path::new("/s/A.png"))
            .expect("rename")
    );
    let row = index
        .get_shot(a.id)
        .expect("get")
        .expect("row still exists");
    assert_eq!(row.path, PathBuf::from("/s/A.png"));
}

#[test]
fn ocr_stats_counts_total_done_and_pending() {
    let index = Index::open_in_memory().expect("open");
    assert_eq!(index.ocr_stats().expect("empty"), OcrStats::default());

    let _pending = index
        .insert_shot(&shot("/s/pending.png", 1))
        .expect("insert");
    let _done = add_with_text(&index, "/s/done.png", 2, "hello");
    let failed = index
        .insert_shot(&shot("/s/failed.png", 3))
        .expect("insert");
    assert!(index.set_ocr(failed.id, OcrStatus::Failed, None).unwrap());

    assert_eq!(
        index.ocr_stats().expect("stats"),
        OcrStats {
            total: 3,
            done: 1,
            pending: 1,
        }
    );
}

#[test]
fn hide_shot_excludes_from_listing_search_and_ocr_without_deleting_row() {
    let index = Index::open_in_memory().expect("open");
    let visible = add_with_text(&index, "/s/visible.png", 1, "결제 완료");
    let to_hide = add_with_text(&index, "/s/hidden.png", 2, "결제 대기");
    let pending_hidden = index
        .insert_shot(&shot("/s/pending-hidden.png", 3))
        .expect("insert");

    assert!(index.hide_shot(to_hide.id).expect("hide 1"));
    assert!(!index.hide_shot(to_hide.id).expect("hide again"));
    assert!(index.hide_shot(pending_hidden.id).expect("hide 2"));

    let listed: Vec<i64> = index
        .list_shots(None, 20)
        .expect("list")
        .items
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(listed, vec![visible.id]);

    assert_eq!(
        index
            .search("결제", 20)
            .expect("search short")
            .into_iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        vec![visible.id]
    );
    assert_eq!(
        index
            .search("결제 대", 20)
            .expect("search fts")
            .into_iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        Vec::<i64>::new()
    );
    assert!(index.pending_ocr(10).expect("pending").is_empty());
    assert_eq!(index.count_pending_ocr().expect("count"), 0);
    assert_eq!(
        index.ocr_stats().expect("stats"),
        OcrStats {
            total: 1,
            done: 1,
            pending: 0,
        }
    );

    // 원본 행은 유지되어 재색인 시 다시 드러나지 않습니다.
    let kept = index
        .find_by_path(Path::new("/s/hidden.png"))
        .expect("find")
        .expect("row kept");
    assert!(kept.hidden);
    assert!(
        index
            .insert_shot(&shot("/s/hidden.png", 99))
            .expect("reinsert")
            .hidden
    );
}

#[test]
fn spaced_words_match_separately_after_the_exact_phrase() {
    let index = Index::open_in_memory().unwrap();
    // 두 단어가 다른 줄·다른 순서에 있음
    let apart = add_with_text(
        &index,
        "C:/s/apart.png",
        300,
        "완료 처리됨\n결제 수단: 카드",
    );
    let phrase = add_with_text(&index, "C:/s/phrase.png", 100, "결제 완료되었습니다");
    add_with_text(&index, "C:/s/only.png", 400, "결제 대기");

    // 그대로 이어진 문구가 먼저, 단어마다 따로 맞는 결과는 그 뒤(최신순)
    assert_eq!(
        ids(&index.search("결제 완료", 10).unwrap()),
        vec![phrase.id, apart.id]
    );
    // 순서를 바꿔도 찾습니다.
    assert_eq!(
        ids(&index.search("완료 결제", 10).unwrap()),
        vec![apart.id, phrase.id]
    );
    // 모든 단어가 있어야 합니다.
    assert!(index.search("결제 환불", 10).unwrap().is_empty());
}

#[test]
fn file_names_and_dates_are_searchable_for_longer_words() {
    let index = Index::open_in_memory().unwrap();
    let at = 1_765_000_000_000; // 2025-12-06 경(현지 시간대에 따라 다름)
    let named = add_with_text(&index, r"C:\Shots\invoice-march.png", at, "합계 12,000원");
    let other = add_with_text(&index, "C:/Shots/ab.png", 5, "nothing");

    // 파일 이름(폴더 이름은 보지 않음)
    assert_eq!(ids(&index.search("invoice", 10).unwrap()), vec![named.id]);
    assert!(index.search("Shots", 10).unwrap().is_empty());
    // OCR 글자와 파일 이름을 섞어도 됩니다.
    assert_eq!(
        ids(&index.search("march 합계", 10).unwrap()),
        vec![named.id]
    );

    // 만든 날짜(현지 시간)
    let day: String = rusqlite::Connection::open_in_memory()
        .unwrap()
        .query_row(
            "SELECT strftime('%Y-%m-%d', ?1 / 1000, 'unixepoch', 'localtime')",
            [at],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ids(&index.search(&day, 10).unwrap()), vec![named.id]);

    // 2글자 이하는 OCR 글자에서만 찾습니다("ab.png"에 걸리지 않음).
    assert!(!ids(&index.search("ab", 10).unwrap()).contains(&other.id));
}
