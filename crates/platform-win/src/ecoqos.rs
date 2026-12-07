//! 무거운 작업 스레드에 EcoQoS(전력 효율 모드)를 겁니다(CLAUDE.md §4-2, M4).
//!
//! TODO(m4-power worker): Windows 구현. 지금은 스텁입니다.

use crate::{PlatformError, Result};

/// 지금 스레드를 EcoQoS로 돌립니다(효율 코어 우선, 낮은 클럭). OCR 워커 스레드가 시작할 때 부릅니다.
/// 지원하지 않는 Windows 버전에서는 아무 일도 하지 않고 `Ok`를 돌려줘도 됩니다.
pub fn enable_for_current_thread() -> Result<()> {
    Err(PlatformError::Unsupported)
}
