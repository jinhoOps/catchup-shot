//! `Windows.Media.Ocr`로 커밋된 픽스처를 실제로 읽어 봅니다.
//!
//! 언어 팩이 없는 PC(예: CI)에서는 메모만 출력하고 통과합니다.
#![cfg(windows)]

use std::path::PathBuf;

use catchup_ocr::{Error, OcrEngine, default_engine};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

/// `primary` 언어 엔진이 들어 있으면 엔진을, 아니면 메모를 출력하고 `None`.
fn engine_with(primary: &str) -> Option<Box<dyn OcrEngine>> {
    let engine = match default_engine() {
        Ok(engine) => engine,
        Err(Error::NoLanguage) => {
            eprintln!("건너뜀: 설치된 OCR 언어 팩이 없습니다");
            return None;
        }
        Err(e) => panic!("엔진을 만들 수 없습니다: {e}"),
    };
    let has = engine
        .languages()
        .iter()
        .any(|tag| tag.split('-').next() == Some(primary));
    if has {
        Some(engine)
    } else {
        eprintln!(
            "건너뜀: '{primary}' OCR 언어 팩이 없습니다 (사용 중: {:?})",
            engine.languages()
        );
        None
    }
}

#[test]
fn recognizes_korean_and_latin() {
    let Some(engine) = engine_with("ko") else {
        return;
    };
    let text = engine
        .recognize(&fixture("ko_en.png"))
        .expect("픽스처를 읽어야 합니다");
    assert!(text.contains("결제"), "결제 없음: {text:?}");
    assert!(text.contains("Payment"), "Payment 없음: {text:?}");
    assert!(text.contains("12345"), "12345 없음: {text:?}");
    assert!(text.contains("영수증"), "영수증 없음: {text:?}");
}

#[test]
fn recognizes_japanese_without_inner_spaces() {
    let Some(engine) = engine_with("ja") else {
        return;
    };
    let text = engine
        .recognize(&fixture("ja.png"))
        .expect("픽스처를 읽어야 합니다");
    assert!(text.contains("保存"), "保存 없음: {text:?}");
    assert!(text.contains("設定"), "設定 없음: {text:?}");
}

#[test]
fn engine_reports_target_languages_only() {
    let engine = match default_engine() {
        Ok(engine) => engine,
        Err(Error::NoLanguage) => return,
        Err(e) => panic!("엔진을 만들 수 없습니다: {e}"),
    };
    let langs = engine.languages();
    assert!(!langs.is_empty());
    for tag in &langs {
        let primary = tag.split('-').next().unwrap_or_default();
        assert!(
            ["ko", "ja", "zh", "en"].contains(&primary),
            "대상이 아닌 언어: {tag}"
        );
    }
    // 영어는 한국어·일본어·중국어가 모두 없을 때만 씁니다.
    let has_cjk = langs
        .iter()
        .any(|t| t.starts_with("ko") || t.starts_with("ja") || t.starts_with("zh"));
    let has_en = langs.iter().any(|t| t.starts_with("en"));
    assert!(!(has_cjk && has_en), "{langs:?}");
}

#[test]
fn missing_file_is_image_error() {
    let Ok(engine) = default_engine() else {
        return;
    };
    let dir = std::env::temp_dir().join("catchup-ocr-test-missing");
    let err = engine
        .recognize(&dir.join("does-not-exist.png"))
        .expect_err("없는 파일은 에러여야 합니다");
    assert!(matches!(err, Error::Image(_)), "{err:?}");
}

#[test]
fn non_image_file_is_image_error() {
    let Ok(engine) = default_engine() else {
        return;
    };
    // 크레이트의 Cargo.toml(텍스트)을 이미지로 열어 봅니다.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let err = engine
        .recognize(&path)
        .expect_err("이미지가 아닌 파일은 에러여야 합니다");
    assert!(matches!(err, Error::Image(_)), "{err:?}");
}

#[test]
fn engine_is_shared_across_threads() {
    let Some(engine) = engine_with("ko") else {
        return;
    };
    let engine: std::sync::Arc<dyn OcrEngine> = engine.into();
    let handles: Vec<_> = (0..3)
        .map(|_| {
            let engine = engine.clone();
            std::thread::spawn(move || engine.recognize(&fixture("ko_en.png")))
        })
        .collect();
    for handle in handles {
        let text = handle
            .join()
            .expect("스레드가 끝나야 합니다")
            .expect("픽스처를 읽어야 합니다");
        assert!(text.contains("Payment"));
    }
}

#[test]
fn user_language_is_a_language_tag() {
    let tag = catchup_ocr::user_language()
        .expect("표시 언어를 읽어야 합니다")
        .expect("표시 언어가 하나는 있어야 합니다");
    assert!(
        tag.split('-')
            .next()
            .is_some_and(|p| (2..=3).contains(&p.len())),
        "{tag}"
    );
}
