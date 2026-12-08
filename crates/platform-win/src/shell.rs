//! 셸 연동: 탐색기에서 파일 보기([`reveal`]), 기본 브라우저로 웹 링크 열기([`open_url`]).

use std::path::Path;

use crate::{PlatformError, Result};

/// 탐색기에서 파일이 있는 폴더를 열고 그 파일을 선택합니다. 이미 열린 창이 있으면 재사용합니다.
///
/// 아무 스레드에서나 불러도 됩니다(Tauri async 커맨드, `spawn_blocking` 스레드 등). 호출 스레드에
/// COM이 초기화돼 있지 않으면 이 호출 동안만 STA로 초기화했다가 정리합니다.
/// 경로가 없거나 셸이 해석할 수 없으면 `PlatformError::Os`를 돌려줍니다.
pub fn reveal(path: &Path) -> Result<()> {
    imp::reveal(path)
}

/// `https://` 링크를 기본 브라우저로 엽니다(온보딩의 "GitHub에 별 주기" 버튼 등).
///
/// 셸에 임의 명령이나 파일을 넘기지 않도록 `https://`로 시작하고 호스트가 있으며 공백·제어 문자가 없는
/// 링크만 받습니다. 그 밖에는 [`PlatformError::InvalidInput`]입니다. 아무 스레드에서나 불러도 됩니다.
/// Windows가 아니면 [`PlatformError::Unsupported`].
pub fn open_url(url: &str) -> Result<()> {
    check_https_url(url)?;
    imp::open_url(url)
}

/// [`open_url`]이 받는 링크인지 확인합니다.
fn check_https_url(url: &str) -> Result<()> {
    const SCHEME: &str = "https://";
    let rest = url
        .get(..SCHEME.len())
        .filter(|scheme| scheme.eq_ignore_ascii_case(SCHEME))
        .map(|_| &url[SCHEME.len()..])
        .ok_or(PlatformError::InvalidInput(
            "https:// 링크만 열 수 있습니다",
        ))?;
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '"')
    {
        return Err(PlatformError::InvalidInput(
            "링크에 공백이나 제어 문자가 있습니다",
        ));
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || host.starts_with(['@', ':']) {
        return Err(PlatformError::InvalidInput("링크에 호스트가 없습니다"));
    }
    Ok(())
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};

    use crate::com::ComGuard;
    use crate::{PlatformError, Result, os_err};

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

    pub fn open_url(url: &str) -> Result<()> {
        // ShellExecute는 COM이 초기화된 스레드에서 부르라고 문서에 적혀 있습니다.
        let _com = ComGuard::init()?;
        let wide = HSTRING::from(url);
        // SAFETY: 모든 문자열은 이 호출 동안 살아 있는 NUL 종료 문자열입니다. 소유 창은 없습니다.
        let result = unsafe { ShellExecuteW(None, w!("open"), &wide, None, None, SW_SHOWNORMAL) };
        // 32 이하는 실패 코드입니다(Win16 호환 반환값).
        if result.0 as usize <= 32 {
            return Err(PlatformError::Os(format!(
                "ShellExecuteW 실패 (코드 {})",
                result.0 as usize
            )));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    use crate::{PlatformError, Result};

    pub fn reveal(_path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    pub fn open_url(_url: &str) -> Result<()> {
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

    #[test]
    fn https_urls_are_accepted() {
        for url in [
            "https://github.com/jinhoOps/catchup-shot",
            "HTTPS://example.com",
            "https://example.com:8443/a?b=c#d",
            "https://user@example.com/",
        ] {
            assert!(check_https_url(url).is_ok(), "{url}");
        }
    }

    #[test]
    fn open_url_rejects_anything_but_https() {
        for url in [
            "",
            "http://example.com",
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            "calc.exe",
            "javascript:alert(1)",
            "ms-settings:privacy",
            " https://example.com",
            "https://",
            "https:///path",
            "https://?q",
            "https://exa mple.com",
            "https://example.com/\nfoo",
            "https://example.com/\"x",
            "https:example.com",
            "https//example.com",
        ] {
            assert!(
                matches!(open_url(url), Err(PlatformError::InvalidInput(_))),
                "{url:?}"
            );
        }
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

    /// 기본 브라우저를 실제로 엽니다. 직접 돌리려면:
    /// `cargo test -p catchup-platform-win -- --ignored open_url`
    #[test]
    #[ignore = "브라우저를 엽니다"]
    fn open_url_opens_the_browser() {
        super::open_url("https://github.com/jinhoOps/catchup-shot").unwrap();
    }
}
