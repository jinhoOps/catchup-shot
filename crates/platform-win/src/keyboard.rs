//! 전역 단축키 뒤 현재 활성 창에 `Ctrl+V`를 대신 눌러 주는 입력 헬퍼.

#[cfg(not(windows))]
use crate::PlatformError;
use crate::Result;

/// 눌려 있는 수식 키가 모두 떨어질 때까지 잠깐 기다린 뒤 `Ctrl+V`를 보냅니다.
///
/// Windows가 아니면 [`PlatformError::Unsupported`]를 돌려줍니다.
pub fn paste_shortcut() -> Result<()> {
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
    #[cfg(windows)]
    {
        imp::paste_shortcut()
    }
}

#[cfg(windows)]
mod imp {
    use std::mem::size_of;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
        VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
    };

    use crate::{Result, os_err};

    const WAIT_STEP: Duration = Duration::from_millis(15);
    const WAIT_TIMEOUT: Duration = Duration::from_millis(450);

    const MODIFIER_VKS: [VIRTUAL_KEY; 11] = [
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LWIN,
        VK_RWIN,
    ];

    fn is_down(vk: VIRTUAL_KEY) -> bool {
        // SAFETY: 읽기 전용 키 상태 조회입니다.
        let state = unsafe { GetAsyncKeyState(i32::from(vk.0)) };
        (state as u16) & 0x8000 != 0
    }

    fn held_modifiers() -> Vec<u16> {
        MODIFIER_VKS
            .iter()
            .copied()
            .filter(|&vk| is_down(vk))
            .map(|vk| vk.0)
            .collect()
    }

    fn key_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    pub(super) fn build_paste_inputs(release_vks: &[u16]) -> Vec<INPUT> {
        let mut inputs = Vec::with_capacity(release_vks.len() + 4);
        for &vk in release_vks {
            inputs.push(key_input(VIRTUAL_KEY(vk), KEYEVENTF_KEYUP));
        }
        inputs.push(key_input(VK_CONTROL, KEYBD_EVENT_FLAGS(0)));
        inputs.push(key_input(VK_V, KEYBD_EVENT_FLAGS(0)));
        inputs.push(key_input(VK_V, KEYEVENTF_KEYUP));
        inputs.push(key_input(VK_CONTROL, KEYEVENTF_KEYUP));
        inputs
    }

    pub fn paste_shortcut() -> Result<()> {
        let deadline = Instant::now() + WAIT_TIMEOUT;
        let mut remaining = held_modifiers();
        while !remaining.is_empty() && Instant::now() < deadline {
            thread::sleep(WAIT_STEP);
            remaining = held_modifiers();
        }
        let inputs = build_paste_inputs(&remaining);
        // SAFETY: `inputs`는 초기화된 유효한 `INPUT` 슬라이스입니다.
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            return Err(os_err("SendInput", &windows::core::Error::from_thread()));
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn build_paste_inputs_releases_modifiers_before_ctrl_v() {
            let inputs = build_paste_inputs(&[VK_MENU.0, VK_SHIFT.0]);
            assert_eq!(inputs.len(), 6);
            for input in &inputs {
                assert_eq!(input.r#type, INPUT_KEYBOARD);
            }
            unsafe {
                assert_eq!(inputs[0].Anonymous.ki.wVk, VK_MENU);
                assert_eq!(inputs[0].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
                assert_eq!(inputs[1].Anonymous.ki.wVk, VK_SHIFT);
                assert_eq!(inputs[1].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
                assert_eq!(inputs[2].Anonymous.ki.wVk, VK_CONTROL);
                assert_eq!(inputs[2].Anonymous.ki.dwFlags, KEYBD_EVENT_FLAGS(0));
                assert_eq!(inputs[3].Anonymous.ki.wVk, VK_V);
                assert_eq!(inputs[3].Anonymous.ki.dwFlags, KEYBD_EVENT_FLAGS(0));
                assert_eq!(inputs[4].Anonymous.ki.wVk, VK_V);
                assert_eq!(inputs[4].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
                assert_eq!(inputs[5].Anonymous.ki.wVk, VK_CONTROL);
                assert_eq!(inputs[5].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            }
        }
    }
}
