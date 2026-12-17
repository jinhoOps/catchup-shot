//! Windows 시스템 옵션 점검(읽기 전용). 첫 실행 안내와 설정 창이 "캡처가 제대로 동작하는가"를 보여 줄 때 씁니다.
//!
//! 점검하는 것(모두 `HKCU`의 문서화되지 않은 설정 값이라 못 읽으면 [`SystemCheckState::Unknown`]):
//! - `Control Panel\Keyboard\PrintScreenKeyForSnippingEnabled`(DWORD): "PrtSc 키로 캡처 도구 열기".
//!   설정 앱의 접근성 > 키보드 스위치와 같은 값입니다. 값이 없으면 Windows 버전마다 기본값이 달라 알 수 없음으로 둡니다.
//! - `Software\Microsoft\Windows\CurrentVersion\PushNotifications\ToastEnabled`(DWORD): 설정 앱의 "알림" 최상위 스위치.
//!   값이 없으면 켜짐(기본값)으로 봅니다. 방해 금지(집중 지원)는 신뢰성 있게 읽을 방법이 없어 점검하지 않습니다.
//!
//! "캡처 도구 자동 저장"은 패키지 앱(캡처 도구) 설정 파일 안에 있어 안정적으로 읽을 수 없으므로 점검하지 않고
//! UI 안내 문구만 둡니다.

use catchup_core::{SystemCheckDto, SystemCheckState};

use crate::{PlatformError, Result};

/// 지금 Windows 설정을 읽어 점검 결과를 만듭니다. 아무 스레드에서나 불러도 됩니다.
/// Windows가 아니면 모두 `Unknown`입니다.
pub fn run() -> SystemCheckDto {
    SystemCheckDto {
        print_screen_snipping: print_screen_state(imp::read_dword(
            r"Control Panel\Keyboard",
            "PrintScreenKeyForSnippingEnabled",
        )),
        notifications: toast_state(imp::read_dword(
            r"Software\Microsoft\Windows\CurrentVersion\PushNotifications",
            "ToastEnabled",
        )),
    }
}

/// [`open_settings`]가 여는 Windows 설정 화면. 이 목록에 없는 주소는 거부합니다.
pub const ALLOWED_SETTINGS_PAGES: [&str; 2] = [
    "ms-settings:easeofaccess-keyboard",
    "ms-settings:notifications",
];

/// 허용 목록에 있는 `ms-settings:` 주소 하나를 설정 앱에서 엽니다. 목록 밖이면 [`PlatformError::InvalidInput`].
/// Windows가 아니면 [`PlatformError::Unsupported`].
pub fn open_settings(page: &str) -> Result<()> {
    if !ALLOWED_SETTINGS_PAGES.contains(&page) {
        return Err(PlatformError::InvalidInput(
            "허용되지 않은 Windows 설정 화면입니다",
        ));
    }
    crate::shell::open_checked_uri(page)
}

/// PrtSc 값 해석. 값이 없으면 알 수 없음.
fn print_screen_state(raw: Option<u32>) -> SystemCheckState {
    match raw {
        Some(0) => SystemCheckState::Off,
        Some(_) => SystemCheckState::On,
        None => SystemCheckState::Unknown,
    }
}

/// 토스트 값 해석. 값이 없으면 기본값인 켜짐.
#[cfg_attr(not(windows), allow(dead_code))]
fn toast_state(raw: Option<u32>) -> SystemCheckState {
    match raw {
        Some(0) => SystemCheckState::Off,
        _ => SystemCheckState::On,
    }
}

#[cfg(windows)]
mod imp {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::PCWSTR;

    /// `HKCU\<subkey>`의 DWORD 값을 읽습니다. 없거나 DWORD가 아니면 `None`.
    pub fn read_dword(subkey: &str, value: &str) -> Option<u32> {
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
        let subkey = wide(subkey);
        let value = wide(value);
        let mut data = 0u32;
        let mut size = 4u32;
        // SAFETY: 키·값 이름은 NUL 종료 버퍼이고, 출력 위치는 DWORD 4바이트이며 모두 호출 동안 살아 있습니다.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value.as_ptr()),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut data).cast()),
                Some(&raw mut size),
            )
        };
        status.is_ok().then_some(data)
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn read_dword(_subkey: &str, _value: &str) -> Option<u32> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_screen_values() {
        assert_eq!(print_screen_state(Some(1)), SystemCheckState::On);
        assert_eq!(print_screen_state(Some(0)), SystemCheckState::Off);
        assert_eq!(print_screen_state(None), SystemCheckState::Unknown);
    }

    #[test]
    fn missing_toast_value_means_on() {
        assert_eq!(toast_state(None), SystemCheckState::On);
        assert_eq!(toast_state(Some(0)), SystemCheckState::Off);
        assert_eq!(toast_state(Some(1)), SystemCheckState::On);
    }

    #[test]
    fn open_settings_rejects_unlisted_pages() {
        for page in [
            "",
            "ms-settings:",
            "ms-settings:windowsupdate",
            "https://example.com",
            r"C:\Windows\System32\calc.exe",
            "ms-settings:notifications ",
        ] {
            assert!(
                matches!(open_settings(page), Err(PlatformError::InvalidInput(_))),
                "{page:?}"
            );
        }
    }

    /// 실제 레지스트리를 읽어 결과를 출력합니다(읽기 전용).
    /// `cargo test -p catchup-platform-win -- --ignored --nocapture system_check`
    #[test]
    #[ignore = "HKCU를 읽습니다"]
    fn system_check_reads_this_pc() {
        eprintln!("{:?}", run());
    }
}
