//! 설정 창 "고급"의 OCR 언어 팩 조회와 Windows 기능 추가(M6).
//!
//! PowerShell 명령줄은 UI 입력을 이어 붙이지 않고 고정 표([`install_args`])에서만 만듭니다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use catchup_core::OcrLanguageDto;
use catchup_platform_win::PlatformError;

/// 설정 UI에 보여 줄 OCR 언어 목록과 순서.
pub const SUPPORTED_TAGS: [&str; 5] = ["ko", "en", "ja", "zh-Hans", "zh-Hant"];

/// 지금 PC에 설치된 OCR 언어 상태를 돌려줍니다.
pub fn list() -> anyhow::Result<Vec<OcrLanguageDto>> {
    let installed =
        catchup_ocr::installed_languages().context("설치된 OCR 언어를 확인하지 못했어요")?;
    Ok(SUPPORTED_TAGS
        .iter()
        .map(|&tag| OcrLanguageDto {
            tag: tag.to_owned(),
            installed: catchup_ocr::is_language_installed(&installed, tag),
        })
        .collect())
}

/// 추가할 수 있는 OCR 언어(`ja`, `zh-Hans`, `zh-Hant`)의 고정 PowerShell 인수.
pub fn install_args(tag: &str) -> Option<&'static str> {
    match tag {
        "ja" => Some(
            r#"-NoProfile -NonInteractive -WindowStyle Hidden -Command "Add-WindowsCapability -Online -Name Language.OCR~~~ja-JP~0.0.1.0""#,
        ),
        "zh-Hans" => Some(
            r#"-NoProfile -NonInteractive -WindowStyle Hidden -Command "Add-WindowsCapability -Online -Name Language.OCR~~~zh-CN~0.0.1.0""#,
        ),
        "zh-Hant" => Some(
            r#"-NoProfile -NonInteractive -WindowStyle Hidden -Command "Add-WindowsCapability -Online -Name Language.OCR~~~zh-TW~0.0.1.0""#,
        ),
        _ => None,
    }
}

/// `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`의 절대 경로.
pub fn powershell_path() -> anyhow::Result<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let path = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    anyhow::ensure!(path.is_absolute(), "PowerShell 위치를 찾지 못했어요");
    Ok(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    Cancelled,
}

/// 고정 표에서 인수를 찾아 관리자 권한으로 실행합니다.
pub fn install_with(
    tag: &str,
    runner: impl FnOnce(&Path, &str) -> catchup_platform_win::Result<u32>,
) -> anyhow::Result<InstallOutcome> {
    let args = install_args(tag).context("추가할 수 없는 OCR 언어예요")?;
    let program = powershell_path()?;
    match runner(&program, args) {
        Ok(0) => Ok(InstallOutcome::Installed),
        Ok(code) => anyhow::bail!("설치 명령이 실패했어요 (코드 {code})"),
        Err(PlatformError::Cancelled) => Ok(InstallOutcome::Cancelled),
        Err(err) => Err(anyhow::Error::new(err)),
    }
}

/// 동시에 여러 언어 팩 설치를 돌리지 않도록 막는 잠금.
#[derive(Default)]
pub struct OcrInstallLock(Arc<AtomicBool>);

pub struct OcrInstallGuard(Arc<AtomicBool>);

impl Drop for OcrInstallGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl OcrInstallLock {
    pub fn try_acquire(&self) -> anyhow::Result<OcrInstallGuard> {
        anyhow::ensure!(
            self.0
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok(),
            "이미 다른 OCR 언어를 설치하는 중이에요"
        );
        Ok(OcrInstallGuard(self.0.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_args_uses_strict_allowlist_only() {
        assert!(
            install_args("ja")
                .unwrap()
                .contains("Language.OCR~~~ja-JP~0.0.1.0")
        );
        assert!(
            install_args("zh-Hans")
                .unwrap()
                .contains("Language.OCR~~~zh-CN~0.0.1.0")
        );
        assert!(
            install_args("zh-Hant")
                .unwrap()
                .contains("Language.OCR~~~zh-TW~0.0.1.0")
        );
        for bad in ["ko", "en", "", "ja; calc.exe", "zh-Hans-CN", "../ja"] {
            assert!(install_args(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn install_with_maps_exit_codes_and_uac_cancel() {
        assert_eq!(
            install_with("ja", |prog, args| {
                assert!(prog.is_absolute());
                assert!(args.contains("Language.OCR~~~ja-JP~0.0.1.0"));
                Ok(0)
            })
            .unwrap(),
            InstallOutcome::Installed
        );
        assert_eq!(
            install_with("zh-Hans", |_, _| Err(PlatformError::Cancelled)).unwrap(),
            InstallOutcome::Cancelled
        );
        let err = install_with("zh-Hant", |_, _| Ok(1)).unwrap_err();
        assert!(err.to_string().contains("코드 1"), "{err}");
        assert!(install_with("ko", |_, _| Ok(0)).is_err());
    }

    #[test]
    fn install_lock_rejects_concurrent_install_until_dropped() {
        let lock = OcrInstallLock::default();
        let guard = lock.try_acquire().unwrap();
        assert!(lock.try_acquire().is_err());
        drop(guard);
        assert!(lock.try_acquire().is_ok());
    }
}
