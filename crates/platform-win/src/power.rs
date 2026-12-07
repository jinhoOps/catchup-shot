//! 전원 상태 읽기와 변경 알림(M4). 정책 판정은 `catchup_core::PowerPolicy`가 합니다.
//!
//! TODO(m4-power worker): Windows 구현. 지금은 스텁입니다.

use catchup_core::PowerStatus;

use crate::{PlatformError, Result};

/// 지금의 전원 상태(AC 여부, 배터리 %, 절전 모드)를 읽습니다.
pub fn status() -> Result<PowerStatus> {
    Err(PlatformError::Unsupported)
}

/// 전원 상태가 바뀔 때마다 `on_change`를 부릅니다. 폴링하지 않고 OS 알림으로 동작합니다.
///
/// 돌려받은 [`PowerWatch`]를 드롭하면 알림이 멈춥니다. `on_change`는 알림 전용 스레드에서 불리므로
/// 오래 걸리는 일을 하면 안 됩니다.
pub fn watch(on_change: Box<dyn Fn(PowerStatus) + Send + 'static>) -> Result<PowerWatch> {
    let _ = on_change;
    Err(PlatformError::Unsupported)
}

/// [`watch`]의 구독 핸들. 드롭하면 구독을 끊고 알림 스레드를 정리합니다.
#[derive(Debug)]
pub struct PowerWatch {
    _private: (),
}
