//! 탐색기 연동.

use std::path::Path;

use crate::Result;

/// 탐색기에서 파일이 있는 폴더를 열고 그 파일을 선택합니다. 이미 열린 창이 있으면 재사용합니다.
pub fn reveal(path: &Path) -> Result<()> {
    let _ = path;
    // TODO(M2 worker): SHOpenFolderAndSelectItems 구현
    Err(crate::PlatformError::Unsupported)
}
