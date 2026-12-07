//! 파일 드래그 아웃. 탐색기에서 파일을 끄는 것과 같은 셸 데이터 객체(CF_HDROP 포함)를 써서
//! 카카오톡, 슬랙 같은 앱에 그대로 놓을 수 있게 합니다.

use std::path::Path;

use crate::Result;

/// 드래그가 끝난 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragOutcome {
    /// 어딘가에 놓였습니다(복사).
    Dropped,
    /// 사용자가 취소했거나 놓을 수 없는 곳에서 놓았습니다.
    Cancelled,
}

/// `path` 파일 하나를 끌기 시작하고, 놓거나 취소할 때까지 기다립니다.
///
/// - OLE가 초기화된 UI 스레드(Tauri 메인 스레드)에서 마우스 버튼이 눌린 동안 불러야 합니다.
/// - `hwnd`는 드래그를 시작한 창의 핸들입니다.
/// - 원본 파일은 옮기지 않습니다. 허용하는 효과는 복사뿐입니다.
pub fn start_file_drag(hwnd: isize, path: &Path) -> Result<DragOutcome> {
    let _ = (hwnd, path);
    // TODO(M2 worker): SHDoDragDrop 구현
    Err(crate::PlatformError::Unsupported)
}
