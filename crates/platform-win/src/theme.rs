//! 작업 표시줄 테마. 트레이 아이콘을 어두운/밝은 작업 표시줄용 중 무엇으로 그릴지 정합니다(DESIGN.md §9).

/// 작업 표시줄이 밝은 테마인지. 알 수 없으면 Windows 기본값(어두운 작업 표시줄)으로 보고 `false`를 돌려줍니다.
///
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\SystemUsesLightTheme`를 읽습니다.
/// 값을 읽는 비용이 작아서 아이콘을 바꿀 때마다 불러도 됩니다.
pub fn taskbar_is_light() -> bool {
    imp::taskbar_is_light()
}

#[cfg(windows)]
mod imp {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;

    pub fn taskbar_is_light() -> bool {
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: 출력 버퍼는 u32 하나이고 size가 그 크기를 정확히 알려 줍니다. 문자열은 정적 상수입니다.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&raw mut size),
            )
        };
        status.is_ok() && value != 0
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn taskbar_is_light() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reading_the_theme_never_panics() {
        let _ = super::taskbar_is_light();
    }
}
