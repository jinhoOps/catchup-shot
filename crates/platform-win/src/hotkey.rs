//! 전역 단축키(M6). Win32 `RegisterHotKey`를 씁니다.
//!
//! - [`Hotkey`]는 `"Ctrl+Alt+S"` 같은 문자열과 오갑니다([`Hotkey::parse`], `Display`). 설정에는 이 문자열을
//!   저장하면 됩니다. 파싱과 표시는 모든 OS에서 동작합니다.
//! - [`register`]는 전용 스레드에 메시지 전용 창을 만들고 그 창으로 단축키를 등록합니다. 돌려받은
//!   [`HotkeyGuard`]를 드롭하면 등록을 풀고 스레드를 정리합니다. 폴링하지 않습니다.
//! - 다른 앱이 이미 쓰는 조합이면 [`PlatformError::HotkeyInUse`]를 돌려줍니다. 그 `Display`는 UI에 그대로
//!   보여 줄 수 있는 문장입니다.
//!
//! 단축키는 `MOD_NOREPEAT`로 등록하므로 키를 누르고 있어도 한 번만 불립니다.

use std::fmt;
use std::str::FromStr;

use crate::{PlatformError, Result};

/// 전역 단축키 조합. Ctrl/Alt/Win 중 하나 이상이 있어야 합니다(Shift만으로는 안 됨).
///
/// `key`는 Windows 가상 키 코드(VK_*)입니다. 지원하는 키: `A`–`Z`, `0`–`9`, `F1`–`F24`, `Space`,
/// `PrintScreen`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`, `Left`, `Up`, `Right`, `Down`.
/// 직접 만든 값은 [`Hotkey::validate`]로 확인할 수 있고, [`register`]도 등록 전에 확인합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// 가상 키 코드(VK_*).
    pub key: u32,
}

/// 이름이 있는 키: (표시 이름, VK 코드, 파싱 때 받아 주는 다른 이름들).
const NAMED_KEYS: &[(&str, u32, &[&str])] = &[
    ("Space", 0x20, &["Spacebar"]),
    ("PageUp", 0x21, &["PgUp"]),
    ("PageDown", 0x22, &["PgDn", "PageDn"]),
    ("End", 0x23, &[]),
    ("Home", 0x24, &[]),
    ("Left", 0x25, &["ArrowLeft"]),
    ("Up", 0x26, &["ArrowUp"]),
    ("Right", 0x27, &["ArrowRight"]),
    ("Down", 0x28, &["ArrowDown"]),
    (
        "PrintScreen",
        0x2C,
        &["PrtSc", "PrtScn", "PrintScrn", "Snapshot"],
    ),
    ("Insert", 0x2D, &["Ins"]),
];
const VK_F1: u32 = 0x70;
const VK_F24: u32 = 0x87;

impl Hotkey {
    /// `"Ctrl+Alt+S"` 같은 문자열을 읽습니다. 대소문자와 `+` 주변 공백은 무시합니다.
    ///
    /// 수식 키는 `Ctrl`(`Control`), `Alt`, `Shift`, `Win`(`Windows`)이고 순서는 자유입니다. 키는 마지막에
    /// 정확히 하나만 옵니다. 수식 키가 겹치거나, 키가 없거나 둘 이상이거나, 모르는 키이거나,
    /// Ctrl/Alt/Win이 하나도 없으면 [`PlatformError::InvalidInput`]입니다.
    pub fn parse(text: &str) -> Result<Self> {
        let mut hotkey = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: 0,
        };
        let mut key = None;
        for raw in text.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                return Err(PlatformError::InvalidInput("단축키 형식이 잘못됐습니다"));
            }
            let lower = token.to_ascii_lowercase();
            let modifier = match lower.as_str() {
                "ctrl" | "control" => Some(&mut hotkey.ctrl),
                "alt" => Some(&mut hotkey.alt),
                "shift" => Some(&mut hotkey.shift),
                "win" | "windows" => Some(&mut hotkey.win),
                _ => None,
            };
            if let Some(flag) = modifier {
                if key.is_some() {
                    return Err(PlatformError::InvalidInput(
                        "수식 키는 일반 키보다 앞에 와야 합니다",
                    ));
                }
                if *flag {
                    return Err(PlatformError::InvalidInput("같은 수식 키가 두 번 나옵니다"));
                }
                *flag = true;
                continue;
            }
            if key.is_some() {
                return Err(PlatformError::InvalidInput(
                    "일반 키는 하나만 쓸 수 있습니다",
                ));
            }
            key = Some(
                key_from_name(token)
                    .ok_or(PlatformError::InvalidInput("지원하지 않는 키입니다"))?,
            );
        }
        hotkey.key = key.ok_or(PlatformError::InvalidInput("일반 키가 없습니다"))?;
        hotkey.validate()?;
        Ok(hotkey)
    }

    /// 등록할 수 있는 조합인지 확인합니다. Ctrl/Alt/Win 중 하나가 있고 지원하는 키여야 합니다.
    pub fn validate(&self) -> Result<()> {
        if key_name(self.key).is_none() {
            return Err(PlatformError::InvalidInput("지원하지 않는 키입니다"));
        }
        if !(self.ctrl || self.alt || self.win) {
            return Err(PlatformError::InvalidInput(
                "Ctrl, Alt, Win 중 하나는 함께 눌러야 합니다",
            ));
        }
        Ok(())
    }
}

impl FromStr for Hotkey {
    type Err = PlatformError;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

/// `Ctrl+Alt+Shift+Win+<키>` 순서의 정규 문자열. [`Hotkey::parse`]가 그대로 다시 읽습니다.
/// 지원하지 않는 키 코드는 `VK0x..`로 보여 줍니다(이 형태는 다시 읽지 못함).
impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        match key_name(self.key) {
            Some(name) => f.write_str(&name),
            None => write!(f, "VK0x{:02X}", self.key),
        }
    }
}

/// 키 이름(대소문자 무시)을 VK 코드로 바꿉니다.
fn key_from_name(name: &str) -> Option<u32> {
    let bytes = name.as_bytes();
    if let [c] = bytes {
        let c = c.to_ascii_uppercase();
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(u32::from(c));
        }
        return None;
    }
    if let Some(rest) = name.strip_prefix(['F', 'f'])
        && let Ok(n) = rest.parse::<u32>()
        && (1..=24).contains(&n)
        && !rest.starts_with('0')
    {
        return Some(VK_F1 + n - 1);
    }
    NAMED_KEYS
        .iter()
        .find(|(canon, _, aliases)| {
            canon.eq_ignore_ascii_case(name) || aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
        })
        .map(|&(_, vk, _)| vk)
}

/// VK 코드의 정규 이름. 지원하지 않는 키면 `None`.
fn key_name(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map(String::from),
        VK_F1..=VK_F24 => Some(format!("F{}", vk - VK_F1 + 1)),
        _ => NAMED_KEYS
            .iter()
            .find(|&&(_, code, _)| code == vk)
            .map(|&(name, _, _)| name.to_owned()),
    }
}

/// 전역 단축키를 등록합니다. 누를 때마다 `on_press`를 부릅니다.
///
/// `on_press`는 단축키 전용 스레드에서 불리므로 오래 걸리는 일을 하면 안 됩니다(다른 스레드로 넘기세요).
/// 패닉하면 그 호출만 버리고 단축키는 계속 동작합니다. 돌려받은 [`HotkeyGuard`]를 드롭하면 등록이 풀립니다.
///
/// - 조합이 잘못됐으면 [`PlatformError::InvalidInput`].
/// - 다른 앱(또는 이 앱의 다른 등록)이 이미 쓰는 조합이면 [`PlatformError::HotkeyInUse`].
/// - Windows가 아니면 [`PlatformError::Unsupported`].
pub fn register(hotkey: Hotkey, on_press: Box<dyn Fn() + Send + 'static>) -> Result<HotkeyGuard> {
    hotkey.validate()?;
    imp::register(hotkey, on_press).map(|inner| HotkeyGuard {
        hotkey,
        _inner: inner,
    })
}

/// [`register`]의 등록 핸들. 드롭하면 단축키 등록을 풀고 전용 스레드를 정리합니다.
#[derive(Debug)]
pub struct HotkeyGuard {
    hotkey: Hotkey,
    /// 드롭될 때 스레드를 멈추려고만 들고 있습니다.
    _inner: imp::Registration,
}

impl HotkeyGuard {
    /// 등록된 조합.
    pub fn hotkey(&self) -> Hotkey {
        self.hotkey
    }
}

#[cfg(windows)]
mod imp {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use windows::Win32::Foundation::{
        ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
    };
    use windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY;
    use windows::core::w;

    use super::Hotkey;
    use crate::msg_window::{self, Handler, MessageThread};
    use crate::{PlatformError, Result, os_err};

    /// 창마다 따로 매기는 단축키 번호. 창 하나에 단축키 하나만 둡니다.
    const HOTKEY_ID: i32 = 1;

    pub type Registration = MessageThread;

    struct HotkeyHandler {
        on_press: Box<dyn Fn() + Send>,
    }

    impl Handler for HotkeyHandler {
        fn handle(&self, _hwnd: HWND, msg: u32, wparam: WPARAM, _: LPARAM) -> Option<LRESULT> {
            if msg != WM_HOTKEY || wparam.0 != HOTKEY_ID as usize {
                return None;
            }
            // 창 프로시저(extern "system") 밖으로 패닉이 풀려 나가면 프로세스가 중단되므로 여기서 막습니다.
            let _ = catch_unwind(AssertUnwindSafe(|| (self.on_press)()));
            Some(LRESULT(0))
        }

        fn teardown(&self, hwnd: HWND) {
            // SAFETY: 이 창 스레드에서 같은 창으로 등록한 번호를 풉니다. 실패해도 창 파괴로 정리됩니다.
            let _ = unsafe { UnregisterHotKey(Some(hwnd), HOTKEY_ID) };
        }
    }

    pub fn register(
        hotkey: Hotkey,
        on_press: Box<dyn Fn() + Send + 'static>,
    ) -> Result<Registration> {
        let mut mods = MOD_NOREPEAT;
        for (on, flag) in [
            (hotkey.ctrl, MOD_CONTROL),
            (hotkey.alt, MOD_ALT),
            (hotkey.shift, MOD_SHIFT),
            (hotkey.win, MOD_WIN),
        ] {
            if on {
                mods |= flag;
            }
        }
        msg_window::spawn("catchup-hotkey", w!("CatchupHotkey"), move |hwnd| {
            // SAFETY: `hwnd`는 이 스레드가 만든 살아 있는 창이고, 등록은 teardown에서 풉니다.
            match unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID, mods, hotkey.key) } {
                Ok(()) => Ok(HotkeyHandler { on_press }),
                Err(err) if err.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() => {
                    Err(PlatformError::HotkeyInUse)
                }
                Err(err) => Err(os_err("RegisterHotKey", &err)),
            }
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Hotkey;
    use crate::{PlatformError, Result};

    #[derive(Debug)]
    pub struct Registration;

    pub fn register(
        hotkey: Hotkey,
        on_press: Box<dyn Fn() + Send + 'static>,
    ) -> Result<Registration> {
        let _ = (hotkey, on_press);
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(ctrl: bool, alt: bool, shift: bool, win: bool, key: u32) -> Hotkey {
        Hotkey {
            ctrl,
            alt,
            shift,
            win,
            key,
        }
    }

    #[test]
    fn parses_modifiers_and_letter() {
        assert_eq!(
            Hotkey::parse("Ctrl+Alt+S").unwrap(),
            hk(true, true, false, false, 0x53)
        );
        assert_eq!(
            Hotkey::parse("Win+1").unwrap(),
            hk(false, false, false, true, 0x31)
        );
    }

    #[test]
    fn parse_is_case_and_space_insensitive_and_order_free() {
        let expected = hk(true, false, true, false, 0x41);
        for text in ["ctrl+shift+a", "  SHIFT + Control +A ", "Shift+Ctrl+a"] {
            assert_eq!(Hotkey::parse(text).unwrap(), expected, "{text}");
        }
    }

    #[test]
    fn display_is_canonical_order() {
        let all = hk(true, true, true, true, 0x2C);
        assert_eq!(all.to_string(), "Ctrl+Alt+Shift+Win+PrintScreen");
        assert_eq!(
            Hotkey::parse("win+shift+alt+ctrl+prtsc")
                .unwrap()
                .to_string(),
            "Ctrl+Alt+Shift+Win+PrintScreen"
        );
        assert_eq!(hk(false, true, false, false, 0x37).to_string(), "Alt+7");
    }

    #[test]
    fn every_supported_key_round_trips() {
        let mut keys: Vec<u32> = (0x30..=0x39)
            .chain(0x41..=0x5A)
            .chain(VK_F1..=VK_F24)
            .collect();
        keys.extend(NAMED_KEYS.iter().map(|&(_, vk, _)| vk));
        for key in keys {
            let h = hk(true, false, false, false, key);
            let text = h.to_string();
            assert_eq!(Hotkey::parse(&text).unwrap(), h, "{text}");
            assert_eq!(text.parse::<Hotkey>().unwrap(), h, "{text}");
        }
    }

    #[test]
    fn function_keys_and_aliases() {
        assert_eq!(Hotkey::parse("Ctrl+F1").unwrap().key, 0x70);
        assert_eq!(Hotkey::parse("Ctrl+f12").unwrap().key, 0x7B);
        assert_eq!(Hotkey::parse("Ctrl+F24").unwrap().key, 0x87);
        assert_eq!(Hotkey::parse("Alt+PgDn").unwrap().key, 0x22);
        assert_eq!(Hotkey::parse("Alt+ArrowLeft").unwrap().key, 0x25);
        assert_eq!(Hotkey::parse("Win+space").unwrap().key, 0x20);
        assert_eq!(Hotkey::parse("Ctrl+Ins").unwrap().key, 0x2D);
    }

    #[test]
    fn rejects_bad_input() {
        for text in [
            "",
            "S",
            "Shift+S",     // Shift만으로는 안 됨
            "Ctrl+Alt",    // 키 없음
            "Ctrl+A+B",    // 키 둘
            "Ctrl+Ctrl+A", // 수식 키 중복
            "Ctrl++A",     // 빈 토큰
            "Ctrl+A+",     // 빈 토큰
            "A+Ctrl",      // 수식 키가 뒤에
            "Ctrl+F0",
            "Ctrl+F25",
            "Ctrl+F01",
            "Ctrl+F+1",
            "Ctrl+Esc", // 지원하지 않는 키
            "Ctrl+Ä",
            "Ctrl+Hyper+A",
        ] {
            assert!(
                matches!(Hotkey::parse(text), Err(PlatformError::InvalidInput(_))),
                "{text:?}"
            );
        }
    }

    #[test]
    fn validate_checks_hand_built_values() {
        assert!(hk(false, false, true, false, 0x41).validate().is_err());
        assert!(hk(true, false, false, false, 0x1B).validate().is_err()); // Esc
        assert!(hk(false, false, false, true, 0x41).validate().is_ok());
        assert_eq!(
            hk(true, false, false, false, 0x1B).to_string(),
            "Ctrl+VK0x1B"
        );
    }

    #[test]
    fn register_rejects_invalid_hotkey_before_touching_the_os() {
        let bad = hk(false, false, true, false, 0x41);
        assert!(matches!(
            register(bad, Box::new(|| {})),
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[cfg(not(windows))]
    #[test]
    fn register_is_unsupported_off_windows() {
        let ok = Hotkey::parse("Ctrl+Alt+Shift+F23").unwrap();
        assert!(matches!(
            register(ok, Box::new(|| {})),
            Err(PlatformError::Unsupported)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn register_and_drop_an_unlikely_combo() {
        let hotkey = Hotkey::parse("Ctrl+Alt+Shift+F23").unwrap();
        let guard = match register(hotkey, Box::new(|| {})) {
            Ok(guard) => guard,
            Err(PlatformError::HotkeyInUse) => {
                println!("{hotkey}를 다른 앱이 쓰고 있어 건너뜁니다");
                return;
            }
            Err(err) => panic!("등록 실패: {err}"),
        };
        assert_eq!(guard.hotkey(), hotkey);

        // 같은 조합을 두 번 등록하면 "이미 쓰는 단축키"여야 합니다.
        match register(hotkey, Box::new(|| {})) {
            Err(PlatformError::HotkeyInUse) => {}
            other => panic!("두 번째 등록은 HotkeyInUse여야 합니다: {other:?}"),
        }
        drop(guard);

        // 드롭 뒤에는 등록이 풀려서 다시 등록할 수 있어야 합니다.
        let again = register(hotkey, Box::new(|| {})).expect("드롭 뒤 다시 등록");
        std::thread::spawn(move || drop(again))
            .join()
            .expect("다른 스레드에서 드롭해도 패닉하지 않아야 합니다");
    }
}
