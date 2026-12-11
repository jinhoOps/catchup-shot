//! 로그인 시 자동 실행. `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`의 `Catchup` 값을 씁니다.
//!
//! 사용자 하이브(HKCU)만 건드리므로 관리자 권한이 필요 없습니다.

use std::path::Path;

use crate::Result;

/// `Run` 키 아래 값 이름.
pub const VALUE_NAME: &str = "Catchup";

/// `Run` 값에 넣을 명령줄. 경로에 공백이 있어도 되도록 따옴표로 감쌉니다.
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// 자동 실행이 켜져 있는지. `Run` 키에 `Catchup` 값이 있을 때만 `true`입니다.
pub fn is_enabled() -> Result<bool> {
    imp::is_enabled(VALUE_NAME)
}

/// 로그인할 때 `exe`를 실행하도록 등록합니다. 이미 있으면 덮어씁니다.
pub fn enable(exe: &Path) -> Result<()> {
    imp::enable(VALUE_NAME, &command_line(exe))
}

/// 자동 실행 등록을 지웁니다. 등록돼 있지 않으면 아무것도 하지 않습니다.
pub fn disable() -> Result<()> {
    imp::disable(VALUE_NAME)
}

/// 켜져 있는 자동 실행이 `exe`가 아닌 다른 실행 파일을 가리키면 `exe`로 고칩니다.
/// 꺼져 있으면 그대로 둡니다. 고쳤으면 `true`입니다.
///
/// 설치 위치가 바뀌었거나 개발 빌드가 등록해 둔 경로를 설치된 앱이 시작할 때 바로잡는 데 씁니다.
pub fn repoint(exe: &Path) -> Result<bool> {
    let Some(current) = imp::registered(VALUE_NAME)? else {
        return Ok(false);
    };
    let wanted = command_line(exe);
    if same_command(&current, &wanted) {
        return Ok(false);
    }
    imp::enable(VALUE_NAME, &wanted)?;
    Ok(true)
}

/// 두 명령줄이 같은 실행 파일을 가리키는지. Windows 경로라 대소문자와 바깥 따옴표는 무시합니다.
fn same_command(a: &str, b: &str) -> bool {
    a.trim().trim_matches('"').to_lowercase() == b.trim().trim_matches('"').to_lowercase()
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };
    use windows::core::{HSTRING, w};

    use crate::{Result, os_err};

    const RUN_KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

    fn check(call: &str, status: WIN32_ERROR) -> Result<()> {
        if status.is_ok() {
            Ok(())
        } else {
            Err(os_err(
                call,
                &windows::core::Error::from(status.to_hresult()),
            ))
        }
    }

    pub fn is_enabled(name: &str) -> Result<bool> {
        let name = HSTRING::from(name);
        // 크기만 묻습니다(데이터 버퍼 없음).
        let mut size = 0u32;
        // SAFETY: 문자열은 NUL 종료이고, 데이터 버퍼 없이 크기 출력 위치만 넘깁니다.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                &name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&raw mut size),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        check("RegGetValueW", status)?;
        Ok(true)
    }

    pub fn enable(name: &str, command: &str) -> Result<()> {
        let name = HSTRING::from(name);
        // REG_SZ 데이터는 NUL 종료 UTF-16입니다. 크기는 바이트 단위로 NUL을 포함합니다.
        let data: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = u32::try_from(data.len() * 2)
            .map_err(|_| crate::PlatformError::InvalidInput("명령줄이 너무 깁니다"))?;
        // SAFETY: `data`는 호출 동안 살아 있고 `bytes`가 정확한 크기입니다. 키가 없으면 새로 만듭니다.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                &name,
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                bytes,
            )
        };
        check("RegSetKeyValueW", status)
    }

    pub fn registered(name: &str) -> Result<Option<String>> {
        let name = HSTRING::from(name);
        let mut size = 0u32;
        // SAFETY: 문자열은 NUL 종료이고, 데이터 버퍼 없이 크기 출력 위치만 넘깁니다.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                &name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&raw mut size),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check("RegGetValueW", status)?;
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        // SAFETY: `data`는 `size` 바이트 이상이고 호출 동안 살아 있습니다. `size`에는 실제로 쓴 바이트 수가 돌아옵니다.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                &name,
                RRF_RT_REG_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&raw mut size),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check("RegGetValueW", status)?;
        data.truncate((size as usize) / 2);
        while data.last() == Some(&0) {
            data.pop();
        }
        Ok(Some(String::from_utf16_lossy(&data)))
    }

    pub fn disable(name: &str) -> Result<()> {
        let name = HSTRING::from(name);
        // SAFETY: 문자열은 NUL 종료입니다.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, &name) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check("RegDeleteKeyValueW", status)
    }

    #[cfg(test)]
    mod manual_tests {
        /// 실제 HKCU Run 키에 테스트용 값(`CatchupTest`)을 썼다가 지웁니다. `Catchup` 값은 건드리지 않습니다.
        /// 직접 돌리려면: `cargo test -p catchup-platform-win -- --ignored autostart`
        #[test]
        #[ignore = "HKCU Run 레지스트리를 씁니다"]
        fn autostart_round_trip_on_a_test_value() {
            let name = "CatchupTest";
            super::disable(name).unwrap();
            assert!(!super::is_enabled(name).unwrap());
            assert_eq!(super::registered(name).unwrap(), None);
            let command = r#""C:\Program Files\Catchup\catchup.exe""#;
            super::enable(name, command).unwrap();
            assert!(super::is_enabled(name).unwrap());
            assert_eq!(super::registered(name).unwrap().as_deref(), Some(command));
            super::disable(name).unwrap();
            assert!(!super::is_enabled(name).unwrap());
            super::disable(name).unwrap(); // 두 번 지워도 괜찮습니다.
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::{PlatformError, Result};

    pub fn is_enabled(_name: &str) -> Result<bool> {
        Err(PlatformError::Unsupported)
    }

    pub fn enable(_name: &str, _command: &str) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    pub fn disable(_name: &str) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    pub fn registered(_name: &str) -> Result<Option<String>> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn command_line_is_quoted() {
        let exe = PathBuf::from(r"C:\Program Files\Catchup\catchup.exe");
        assert_eq!(
            command_line(&exe),
            r#""C:\Program Files\Catchup\catchup.exe""#
        );
    }

    #[test]
    fn same_command_ignores_case_and_quotes() {
        assert!(same_command(
            r#""C:\Users\me\AppData\Local\Catchup\catchup.exe""#,
            r"c:\users\ME\appdata\local\catchup\Catchup.exe",
        ));
        assert!(!same_command(
            r#""D:\src\catchup-shot\target\debug\catchup.exe""#,
            r#""C:\Users\me\AppData\Local\Catchup\catchup.exe""#,
        ));
    }
}
