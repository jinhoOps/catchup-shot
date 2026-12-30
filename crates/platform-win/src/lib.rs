//! Windows 전용 연동: 파일 드래그 아웃([`drag`])과 끄는 동안 창 감추기([`drag_cover`]), 클립보드 이미지 넣기([`clipboard`])와 새 이미지 감시
//! ([`clipboard_watch`]), 전역 단축키([`hotkey`]), 탐색기에서 보기·웹 링크 열기·관리자 권한 실행([`shell`]),
//! 작업 표시줄 테마, 입력 유휴 시간([`idle`]), 화면 찍기([`screen`]), 알림 토스트 위치([`toast`]), 트레이 아이콘 늘 보이기([`tray_promote`]), Windows 시스템 옵션 점검([`system_check`]), 폴더 선택 대화 상자, 로그인 시 자동 실행, 전원 상태 알림, EcoQoS.
//!
//! `windows` 크레이트는 이 크레이트(와 `ocr`)에서만, `#[cfg(windows)]` 뒤에서만 씁니다.
//! 다른 OS에서는 모든 함수가 [`PlatformError::Unsupported`]를 돌려주거나 기본값을 냅니다.

pub mod autostart;
pub mod clipboard;
pub mod clipboard_watch;
#[cfg(windows)]
mod com;
pub mod dialog;
pub mod drag;
pub mod drag_cover;
pub mod ecoqos;
pub mod hotkey;
pub mod idle;
pub mod keyboard;
#[cfg(windows)]
mod msg_window;
pub mod power;
pub mod screen;
pub mod shell;
pub mod system_check;
pub mod theme;
pub mod toast;
pub mod tray_promote;

/// 이 크레이트의 에러.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// 이 OS에서는 지원하지 않습니다.
    #[error("이 OS에서는 지원하지 않습니다")]
    Unsupported,
    /// 잘못된 입력(빈 이미지, 크기가 맞지 않는 버퍼 등).
    #[error("잘못된 입력: {0}")]
    InvalidInput(&'static str),
    /// 다른 앱(또는 이 앱의 다른 등록)이 이미 쓰는 전역 단축키입니다. 메시지는 UI에 그대로 보여 줘도 됩니다.
    #[error("다른 앱이 이미 쓰는 단축키입니다")]
    HotkeyInUse,
    /// 사용자가 취소했습니다(예: UAC 확인 창에서 "아니요"). UI는 오류로 알리지 않아도 됩니다.
    #[error("사용자가 취소했습니다")]
    Cancelled,
    /// Win32/COM 호출 실패. 메시지에는 호출 이름과 HRESULT를 담습니다.
    #[error("{0}")]
    Os(String),
}

pub type Result<T> = std::result::Result<T, PlatformError>;

/// Win32/COM 오류를 `PlatformError::Os`로 바꿉니다. 메시지에 호출 이름과 HRESULT를 담습니다.
#[cfg(windows)]
pub(crate) fn os_err(call: &str, err: &windows::core::Error) -> PlatformError {
    PlatformError::Os(format!(
        "{call} 실패 (HRESULT 0x{:08X}): {}",
        err.code().0 as u32,
        err.message()
    ))
}
