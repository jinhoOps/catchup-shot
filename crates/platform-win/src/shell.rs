//! 탐색기 연동.

use std::path::Path;

use crate::Result;

/// 탐색기에서 파일이 있는 폴더를 열고 그 파일을 선택합니다. 이미 열린 창이 있으면 재사용합니다.
///
/// 아무 스레드에서나 불러도 됩니다(Tauri async 커맨드, `spawn_blocking` 스레드 등). 호출 스레드에
/// COM이 초기화돼 있지 않으면 이 호출 동안만 STA로 초기화했다가 정리합니다.
/// 경로가 없거나 셸이 해석할 수 없으면 `PlatformError::Os`를 돌려줍니다.
pub fn reveal(path: &Path) -> Result<()> {
    imp::reveal(path)
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName};
    use windows::core::HSTRING;

    use crate::{PlatformError, Result, os_err};

    /// 이 호출에서 CoInitializeEx가 성공했을 때만 CoUninitialize를 부릅니다.
    struct ComGuard {
        owns: bool,
    }

    impl ComGuard {
        fn init() -> Result<Self> {
            // SAFETY: 예약 인자는 None이고, 성공(S_OK/S_FALSE)하면 Drop에서 짝이 맞는 CoUninitialize를 부릅니다.
            let hr =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            if hr.is_ok() {
                Ok(Self { owns: true })
            } else if hr == RPC_E_CHANGED_MODE {
                // 이미 MTA로 초기화된 스레드입니다. 그대로 쓰고 정리하지 않습니다.
                Ok(Self { owns: false })
            } else {
                Err(os_err(
                    "CoInitializeEx",
                    &windows::core::Error::from_hresult(hr),
                ))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.owns {
                // SAFETY: 같은 스레드에서 성공한 CoInitializeEx 한 번과 짝을 이룹니다.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// `SHParseDisplayName`이 돌려준 PIDL. Drop에서 `CoTaskMemFree`로 해제합니다.
    struct Pidl(*mut ITEMIDLIST);

    impl Drop for Pidl {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: 셸이 CoTaskMemAlloc으로 할당한 PIDL이고 한 번만 해제합니다.
                unsafe { CoTaskMemFree(Some(self.0.cast_const().cast())) };
            }
        }
    }

    pub fn reveal(path: &Path) -> Result<()> {
        let _com = ComGuard::init()?;
        let wide = HSTRING::from(path);

        let mut pidl = Pidl(std::ptr::null_mut());
        // SAFETY: `wide`는 NUL 종료 문자열이고 `pidl.0`은 유효한 출력 위치입니다. 성공하면 PIDL 소유권은
        // `pidl`로 넘어와 Drop에서 해제됩니다.
        unsafe { SHParseDisplayName(&wide, None, &raw mut pidl.0, 0, None) }
            .map_err(|e| os_err("SHParseDisplayName", &e))?;
        if pidl.0.is_null() {
            return Err(PlatformError::Os(
                "SHParseDisplayName이 빈 PIDL을 돌려줬습니다".into(),
            ));
        }

        // cidl이 0이면 pidlFolder는 선택할 항목 하나를 가리키는 완전한 PIDL이어야 합니다(공식 문서).
        // SAFETY: `pidl.0`은 위에서 얻은 유효한 절대 PIDL이고 이 호출 동안 살아 있습니다.
        unsafe { SHOpenFolderAndSelectItems(pidl.0, None, 0) }
            .map_err(|e| os_err("SHOpenFolderAndSelectItems", &e))
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    use crate::{PlatformError, Result};

    pub fn reveal(_path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_path_returns_an_error() {
        let missing = std::env::temp_dir().join("catchup-platform-win-test-missing-dir-91c2/a.png");
        assert!(!missing.exists());
        assert!(reveal(&missing).is_err());
    }
}

#[cfg(all(test, windows))]
mod manual_tests {
    /// 탐색기 창을 실제로 엽니다. 직접 돌리려면:
    /// `cargo test -p catchup-platform-win -- --ignored reveal`
    #[test]
    #[ignore = "탐색기 창을 엽니다"]
    fn reveal_existing_file_opens_explorer() {
        let path = std::env::temp_dir().join("catchup-platform-win-reveal-test.txt");
        std::fs::write(&path, b"catchup reveal test").unwrap();
        super::reveal(&path).unwrap();
    }
}
