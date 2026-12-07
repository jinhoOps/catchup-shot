//! 클립보드에 이미지 넣기. 앱마다 읽는 형식이 달라서 PNG와 DIB를 함께 올립니다.

use crate::Result;

/// 이미지를 클립보드에 넣습니다. 기존 클립보드 내용은 지워집니다.
///
/// - `png`: 등록 형식 `"PNG"`로 그대로 올립니다(알파 보존).
/// - `rgba`: `width * height * 4` 바이트. `CF_DIBV5`(와 필요하면 `CF_DIB`)로 변환해 올립니다.
pub fn set_image(png: &[u8], width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let _ = (png, width, height, rgba);
    // TODO(M2 worker): 구현
    Err(crate::PlatformError::Unsupported)
}
