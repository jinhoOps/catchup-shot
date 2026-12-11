//! 스크린샷에서 글자를 읽습니다(M3).
//!
//! [`OcrEngine`] 트레이트가 앱과의 계약이고, Windows에서는 `Windows.Media.Ocr`로 구현합니다.
//! 다른 OS에서는 [`default_engine`]이 [`Error::Unsupported`]를 돌려줍니다.
//!
//! 개인정보: 읽은 텍스트는 로그에 남기지 않습니다(CLAUDE.md §6).

use std::path::Path;

mod lang;
mod normalize;
#[cfg(windows)]
mod win;

pub use lang::{is_language_installed, language_matches, pick_language_indices};
pub use normalize::{dedup_layout_lines, merge_lines, normalize_line};

/// 이미지 안의 단어 하나와 원본 이미지 좌표(px).
#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 이미지 안의 글자 한 줄과 포함된 단어 목록.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub words: Vec<OcrWord>,
}

/// OCR 에러.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 이 OS에서는 OCR을 쓸 수 없습니다.
    #[error("이 OS에서는 OCR을 지원하지 않습니다")]
    Unsupported,
    /// 한국어, 일본어, 중국어, 영어 중 설치된 OCR 언어가 하나도 없습니다.
    #[error("설치된 OCR 언어가 없습니다")]
    NoLanguage,
    /// 이미지를 열거나 디코딩할 수 없습니다.
    #[error("이미지를 읽을 수 없습니다: {0}")]
    Image(String),
    /// OS API 호출이 실패했습니다.
    #[error("{0}")]
    Os(String),
}

/// 이 크레이트의 `Result`.
pub type Result<T> = std::result::Result<T, Error>;

/// 글자 인식 엔진. 한 인스턴스를 여러 스레드에서 같이 쓸 수 있어야 합니다.
pub trait OcrEngine: Send + Sync {
    /// `path` 이미지에서 읽은 글자를 줄 단위(`\n`)로 돌려줍니다. 글자가 없으면 빈 문자열입니다.
    ///
    /// 블로킹 호출입니다. 앱은 전용 워커 스레드에서 부릅니다.
    fn recognize(&self, path: &Path) -> Result<String>;

    /// `path` 이미지에서 단어 좌표를 포함한 줄 목록을 돌려줍니다.
    fn recognize_layout(&self, _path: &Path) -> Result<Vec<OcrLine>> {
        Err(Error::Unsupported)
    }

    /// 이 엔진이 읽는 언어 태그(BCP-47, 예: `"ko"`, `"ja"`, `"en-US"`).
    fn languages(&self) -> Vec<String>;
}

/// 기본 OCR 엔진으로 이미지에서 단어 좌표 포함 줄 목록을 추출합니다.
///
/// [`OcrEngine::recognize`]와 마찬가지로 STA 스레드(UI 메인 스레드)에서 부르면 [`Error::Os`]를 돌려주므로
/// 전용 스레드나 MTA 스레드에서 호출하세요.
pub fn recognize_layout(path: &Path) -> Result<Vec<OcrLine>> {
    default_engine()?.recognize_layout(path)
}

/// 이 PC에서 쓸 수 있는 기본 엔진을 만듭니다.
///
/// Windows에서는 `Windows.Media.Ocr`을 씁니다. 설치된 OCR 언어 중 한국어(`ko`), 일본어(`ja`),
/// 중국어 간체(`zh-Hans`), 중국어 번체(`zh-Hant`)마다 엔진을 하나씩 만들고, 모두 없을 때만 영어(`en`) 엔진을
/// 씁니다. 모두 없으면 [`Error::NoLanguage`], 다른 OS에서는 [`Error::Unsupported`]입니다.
///
/// # 스레드
/// 돌려준 엔진은 어느 스레드에서 불러도 되지만, [`OcrEngine::recognize`]는 WinRT 비동기 작업을
/// 블로킹으로 기다립니다. 그래서 처음 부르는 스레드를 MTA로 초기화합니다(`RoInitialize`).
/// 이미 STA로 초기화된 스레드(UI 스레드, Tauri 메인 스레드)에서는 부르지 마세요.
/// 전용 `std::thread` 워커나 `spawn_blocking` 스레드면 됩니다.
pub fn default_engine() -> Result<Box<dyn OcrEngine>> {
    #[cfg(windows)]
    {
        Ok(Box::new(win::WinOcr::new()?))
    }
    #[cfg(not(windows))]
    {
        Err(Error::Unsupported)
    }
}

/// 이 PC에 설치된 OCR 인식 언어 태그 전체(예: `["ko", "en-US"]`). 대상 언어가 아닌 것도 포함합니다.
///
/// 설정 화면에서 "일본어 OCR 팩 없음" 같은 안내를 띄울 때 씁니다. 다른 OS에서는 [`Error::Unsupported`]입니다.
pub fn installed_languages() -> Result<Vec<String>> {
    #[cfg(windows)]
    {
        win::installed_languages()
    }
    #[cfg(not(windows))]
    {
        Err(Error::Unsupported)
    }
}

/// 사용자의 첫 번째 Windows 표시 언어 태그(예: `"ko-KR"`). 목록이 비어 있으면 `None`입니다.
///
/// 설정 화면에서 이 언어의 OCR 팩은 지우지 못하게 막을 때 씁니다. 다른 OS에서는 [`Error::Unsupported`]입니다.
pub fn user_language() -> Result<Option<String>> {
    #[cfg(windows)]
    {
        win::user_language()
    }
    #[cfg(not(windows))]
    {
        Err(Error::Unsupported)
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn stub_is_unsupported() {
        assert!(matches!(default_engine(), Err(Error::Unsupported)));
        assert!(matches!(installed_languages(), Err(Error::Unsupported)));
        assert!(matches!(user_language(), Err(Error::Unsupported)));
    }
}
