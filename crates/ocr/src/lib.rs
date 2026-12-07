//! 스크린샷에서 글자를 읽습니다(M3).
//!
//! [`OcrEngine`] 트레이트가 앱과의 계약이고, Windows에서는 `Windows.Media.Ocr`로 구현합니다.
//! 다른 OS에서는 [`default_engine`]이 [`Error::Unsupported`]를 돌려줍니다.
//!
//! 개인정보: 읽은 텍스트는 로그에 남기지 않습니다(CLAUDE.md §6).

use std::path::Path;

mod normalize;

pub use normalize::{merge_lines, normalize_line};

/// OCR 에러.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 이 OS에서는 OCR을 쓸 수 없습니다.
    #[error("이 OS에서는 OCR을 지원하지 않습니다")]
    Unsupported,
    /// 한국어, 영어, 일본어 중 설치된 OCR 언어가 하나도 없습니다.
    #[error("설치된 OCR 언어가 없습니다")]
    NoLanguage,
    /// 이미지를 열거나 디코딩할 수 없습니다.
    #[error("이미지를 읽을 수 없습니다: {0}")]
    Image(String),
    /// OS API 호출이 실패했습니다.
    #[error("{0}")]
    Os(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// 글자 인식 엔진. 한 인스턴스를 여러 스레드에서 같이 쓸 수 있어야 합니다.
pub trait OcrEngine: Send + Sync {
    /// `path` 이미지에서 읽은 글자를 줄 단위(`\n`)로 돌려줍니다. 글자가 없으면 빈 문자열입니다.
    ///
    /// 블로킹 호출입니다. 앱은 전용 워커 스레드에서 부릅니다.
    fn recognize(&self, path: &Path) -> Result<String>;

    /// 이 엔진이 읽는 언어 태그(BCP-47, 예: `"ko"`, `"ja"`, `"en-US"`).
    fn languages(&self) -> Vec<String>;
}

/// 이 PC에서 쓸 수 있는 기본 엔진을 만듭니다.
///
/// TODO(ocr worker): Windows 구현. 지금은 스텁입니다.
pub fn default_engine() -> Result<Box<dyn OcrEngine>> {
    Err(Error::Unsupported)
}
