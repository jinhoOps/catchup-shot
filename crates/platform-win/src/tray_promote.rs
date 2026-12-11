//! 작업 표시줄 숨김 영역(`^`)에서 이 앱 아이콘을 꺼내 늘 보이게 합니다.
//!
//! Windows 11은 알림 영역 아이콘마다 `HKCU\Control Panel\NotifyIconSettings\<번호>` 키를 두고,
//! `ExecutablePath`가 그 아이콘을 띄운 실행 파일, `IsPromoted`(DWORD 1)가 "작업 표시줄에 표시"입니다.
//! 설정 앱의 "기타 시스템 트레이 아이콘" 스위치와 같은 값이며, 탐색기가 키를 지켜보고 있어 바로 반영됩니다.
//! 문서화된 API가 아니므로 키가 없거나 모양이 다르면 아무것도 바꾸지 않습니다.
//! Windows 10은 이 키가 없어서(아이콘 정보가 `IconStreams` 바이너리 하나에 있음) 아무것도 하지 않습니다.
//!
//! `ExecutablePath`가 이 실행 파일과 같은 항목의 `IsPromoted`만 씁니다. 다른 앱의 항목은 건드리지 않습니다.

use std::path::Path;

use crate::Result;

/// [`promote`] 결과.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PromoteOutcome {
    /// 이 실행 파일의 항목 수. 0이면 아직 탐색기가 항목을 만들지 않았거나 Windows 10입니다.
    pub found: usize,
    /// 이번에 `IsPromoted`를 1로 바꾼 항목 수.
    pub changed: usize,
}

/// `exe`가 띄운 알림 영역 아이콘을 작업 표시줄에 늘 보이게 합니다. 이미 그렇다면 쓰지 않습니다.
pub fn promote(exe: &Path) -> Result<PromoteOutcome> {
    imp::promote(&exe.to_string_lossy())
}

/// 레지스트리의 `ExecutablePath`가 `exe`를 가리키는지. Windows 경로라 대소문자와 구분자 모양은 무시합니다.
#[cfg_attr(not(windows), allow(dead_code))]
fn same_exe(stored: &str, exe: &str) -> bool {
    let norm = |s: &str| s.trim().trim_matches('"').replace('/', "\\").to_lowercase();
    !stored.trim().is_empty() && norm(stored) == norm(exe)
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, RRF_RT_REG_DWORD,
        RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
    };
    use windows::core::{PCWSTR, PWSTR, w};

    use super::{PromoteOutcome, same_exe};
    use crate::{Result, os_err};

    const SETTINGS_KEY: PCWSTR = w!(r"Control Panel\NotifyIconSettings");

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

    /// 열린 키를 드롭할 때 닫습니다.
    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: `RegOpenKeyExW`가 연 핸들이고 한 번만 닫습니다.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    pub fn promote(exe: &str) -> Result<PromoteOutcome> {
        let mut raw = HKEY::default();
        // SAFETY: 키 이름은 NUL 종료 상수이고, 출력 핸들 위치는 호출 동안 살아 있습니다.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                None,
                KEY_READ | KEY_SET_VALUE,
                &raw mut raw,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(PromoteOutcome::default()); // Windows 10
        }
        check("RegOpenKeyExW", status)?;
        let key = Key(raw);

        let mut outcome = PromoteOutcome::default();
        let mut name = [0u16; 256];
        for index in 0.. {
            let mut len = name.len() as u32;
            // SAFETY: `name`은 `len` 글자만큼 쓸 수 있고 호출 동안 살아 있습니다.
            let status = unsafe {
                RegEnumKeyExW(
                    key.0,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &raw mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if status.is_err() {
                continue; // 이름이 너무 긴 키 등은 우리 것이 아닙니다.
            }
            // 하위 키 이름(NUL 종료).
            let mut sub: Vec<u16> = name[..len as usize].to_vec();
            sub.push(0);
            let sub = PCWSTR(sub.as_ptr());
            let Some(path) = read_string(&key, sub, w!("ExecutablePath")) else {
                continue;
            };
            if !same_exe(&path, exe) {
                continue;
            }
            outcome.found += 1;
            if read_dword(&key, sub, w!("IsPromoted")) == Some(1) {
                continue;
            }
            let one: u32 = 1;
            // SAFETY: `sub`·값 이름은 NUL 종료이고, 데이터는 DWORD 4바이트입니다.
            let status = unsafe {
                RegSetKeyValueW(
                    key.0,
                    sub,
                    w!("IsPromoted"),
                    REG_DWORD.0,
                    Some((&raw const one).cast()),
                    4,
                )
            };
            check("RegSetKeyValueW", status)?;
            outcome.changed += 1;
        }
        Ok(outcome)
    }

    fn read_string(key: &Key, sub: PCWSTR, value: PCWSTR) -> Option<String> {
        let mut size = 0u32;
        // SAFETY: 데이터 버퍼 없이 크기만 묻습니다. 이름은 NUL 종료입니다.
        let status = unsafe {
            RegGetValueW(
                key.0,
                sub,
                value,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&raw mut size),
            )
        };
        if status.is_err() || size == 0 {
            return None;
        }
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        // SAFETY: `data`는 `size` 바이트 이상이고 호출 동안 살아 있습니다.
        let status = unsafe {
            RegGetValueW(
                key.0,
                sub,
                value,
                RRF_RT_REG_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&raw mut size),
            )
        };
        if status.is_err() {
            return None;
        }
        data.truncate((size as usize) / 2);
        while data.last() == Some(&0) {
            data.pop();
        }
        Some(String::from_utf16_lossy(&data))
    }

    fn read_dword(key: &Key, sub: PCWSTR, value: PCWSTR) -> Option<u32> {
        let mut data = 0u32;
        let mut size = 4u32;
        // SAFETY: 출력 위치는 DWORD 4바이트이고 호출 동안 살아 있습니다.
        let status = unsafe {
            RegGetValueW(
                key.0,
                sub,
                value,
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut data).cast()),
                Some(&raw mut size),
            )
        };
        status.is_ok().then_some(data)
    }

    #[cfg(test)]
    mod manual_tests {
        /// 실제 레지스트리를 읽어 설치된 Catchup 항목을 찾습니다. 이미 1이면 아무것도 쓰지 않습니다.
        /// 직접 돌리려면: `cargo test -p catchup-platform-win -- --ignored tray_promote`
        #[test]
        #[ignore = "HKCU NotifyIconSettings를 읽고, 꺼져 있으면 씁니다"]
        fn tray_promote_finds_the_installed_app() {
            let local = std::env::var("LOCALAPPDATA").unwrap();
            let exe = std::path::Path::new(&local).join(r"Catchup\catchup.exe");
            let outcome = crate::tray_promote::promote(&exe).unwrap();
            eprintln!("{outcome:?}");
            assert!(outcome.found >= 1);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::PromoteOutcome;
    use crate::{PlatformError, Result};

    pub fn promote(_exe: &str) -> Result<PromoteOutcome> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_exe_ignores_case_quotes_and_slashes() {
        assert!(same_exe(
            r"C:\Users\me\AppData\Local\Catchup\catchup.exe",
            r#""c:/users/ME/appdata/local/catchup/Catchup.exe""#,
        ));
        assert!(!same_exe(
            r"D:\src\catchup-shot\target\debug\catchup.exe",
            r"C:\Users\me\AppData\Local\Catchup\catchup.exe",
        ));
        assert!(!same_exe("", ""));
    }
}
