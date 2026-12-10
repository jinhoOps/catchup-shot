//! Windows 알림 토스트 창 찾기와 감시. 미니 팝업이 토스트에 가려지지 않게 자리를 비키는 데 씁니다.
//!
//! 알림 토스트(캡처 도구의 "스크린샷이 복사됨" 등)는 `ShellExperienceHost.exe`의
//! `Windows.UI.Core.CoreWindow` 창(제목은 지역화된 "새 알림")입니다. 이 창은 z-band가
//! `ZBID_IMMERSIVE_NOTIFICATION`(4)이라 일반 TOPMOST 창(band 1)이 언제 뜨든 그 위로 올라갈 수
//! 없습니다. 그래서 팝업은 토스트와 겹치지 않는 자리로 옮겨야 합니다.
//!
//! - 이 창은 `EnumWindows`·`FindWindowEx`에 나오지 않아 화면 좌표로 찾습니다([`visible_toast`]).
//! - 같은 HWND가 계속 재사용되며, 나타날 때 `EVENT_OBJECT_UNCLOAKED`, 크기가 바뀔 때
//!   `EVENT_OBJECT_LOCATIONCHANGE`, 사라질 때 `EVENT_OBJECT_CLOAKED`가 옵니다([`watch`]).
//!
//! 좌표는 모두 물리 픽셀(화면 좌표)입니다.

/// 화면의 사각형(물리 px, 오른쪽·아래는 포함하지 않음).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `probes` 좌표 중 하나에 보이는 알림 토스트 창이 있으면 그 창의 사각형을 돌려줍니다.
///
/// 이전에 찾은 토스트 창이 있으면 좌표를 보지 않고 그 창의 상태를 바로 읽습니다.
/// 토스트가 숨어 있거나(cloaked) 찾지 못하면 `None`. Windows가 아니면 항상 `None`.
pub fn visible_toast(probes: &[(i32, i32)]) -> Option<ScreenRect> {
    imp::visible_toast(probes)
}

/// 알림 토스트가 나타나거나 크기가 바뀌거나 사라질 때마다 `on_change`를 부릅니다
/// (보이면 `Some(사각형)`, 사라지면 `None`). 이미 감시 중이면 콜백만 바꿉니다.
///
/// 이벤트 기반(`SetWinEventHook`, out-of-context)이라 폴링하지 않습니다. **메시지 루프가 도는
/// 스레드**(예: Tauri 메인 스레드)에서 불러야 하고, 콜백도 그 스레드에서 불립니다.
/// [`unwatch`]도 같은 스레드에서 불러야 합니다. 토스트 호스트 프로세스를 찾지 못하면 `false`.
pub fn watch(on_change: Box<dyn Fn(Option<ScreenRect>)>) -> bool {
    imp::watch(on_change)
}

/// [`watch`]로 건 감시를 풉니다. 감시 중이 아니면 아무것도 하지 않습니다.
pub fn unwatch() {
    imp::unwatch();
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::WindowsAndMessaging::{
        CHILDID_SELF, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, GA_ROOT, GetAncestor,
        GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
        OBJID_WINDOW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WindowFromPoint,
    };
    use windows::core::PWSTR;

    use super::ScreenRect;

    const HOST_EXE: &str = "shellexperiencehost.exe";
    const HOST_CLASS: &str = "Windows.UI.Core.CoreWindow";

    /// 마지막으로 확인한 토스트 창 HWND(0이면 없음). 같은 창이 계속 재사용됩니다.
    static TOAST_HWND: AtomicIsize = AtomicIsize::new(0);

    struct Watch {
        hook: HWINEVENTHOOK,
        on_change: Box<dyn Fn(Option<ScreenRect>)>,
    }

    thread_local! {
        /// 이 스레드에 건 감시. 훅 콜백과 해제가 같은 스레드에서 일어나므로 thread-local로 둡니다.
        static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
    }

    fn cached() -> Option<HWND> {
        let raw = TOAST_HWND.load(Ordering::Acquire);
        if raw == 0 {
            return None;
        }
        let hwnd = HWND(raw as *mut _);
        // SAFETY: IsWindow는 아무 핸들 값이나 받아 유효한지만 확인합니다.
        if unsafe { IsWindow(Some(hwnd)) }.as_bool() && is_toast_host(hwnd) {
            Some(hwnd)
        } else {
            TOAST_HWND.store(0, Ordering::Release);
            None
        }
    }

    fn class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 64];
        // SAFETY: 버퍼는 스택 배열이고 길이를 함께 넘깁니다.
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..usize::try_from(len).unwrap_or(0)])
    }

    fn process_exe(pid: u32) -> Option<String> {
        // SAFETY: 조회 전용 권한으로 여는 핸들이고, 아래에서 반드시 닫습니다.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        // SAFETY: 버퍼 포인터와 그 길이(size)를 함께 넘깁니다. 핸들은 위에서 연 유효한 핸들입니다.
        let ok = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &raw mut size,
            )
        }
        .is_ok();
        // SAFETY: OpenProcess로 연 핸들을 한 번만 닫습니다.
        let _ = unsafe { CloseHandle(handle) };
        ok.then(|| String::from_utf16_lossy(&buf[..size as usize]))
    }

    fn is_host_exe(path: &str) -> bool {
        path.rsplit(['\\', '/'])
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case(HOST_EXE))
    }

    fn window_pid(hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: pid는 이 함수의 지역 변수입니다. 잘못된 HWND면 0을 돌려줄 뿐입니다.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
        pid
    }

    fn is_toast_host(hwnd: HWND) -> bool {
        class_name(hwnd) == HOST_CLASS
            && process_exe(window_pid(hwnd)).is_some_and(|exe| is_host_exe(&exe))
    }

    /// 창이 보이고(가려지지 않고) 높이가 있으면 그 사각형.
    fn shown_rect(hwnd: HWND) -> Option<ScreenRect> {
        // SAFETY: 아무 핸들이나 받아 보이는지만 확인합니다.
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return None;
        }
        let mut cloaked: u32 = 0;
        // SAFETY: DWMWA_CLOAKED는 u32 하나를 씁니다. 출력 버퍼와 그 크기를 정확히 넘깁니다.
        let read = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if read.is_err() || cloaked != 0 {
            return None;
        }
        let mut rect = RECT::default();
        // SAFETY: rect는 이 함수의 지역 변수입니다.
        unsafe { GetWindowRect(hwnd, &raw mut rect) }.ok()?;
        (rect.bottom > rect.top && rect.right > rect.left).then_some(ScreenRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    }

    pub fn visible_toast(probes: &[(i32, i32)]) -> Option<ScreenRect> {
        if let Some(hwnd) = cached() {
            return shown_rect(hwnd);
        }
        for &(x, y) in probes {
            // SAFETY: 좌표만 받는 조회 함수입니다.
            let hit = unsafe { WindowFromPoint(POINT { x, y }) };
            if hit.is_invalid() {
                continue;
            }
            // SAFETY: WindowFromPoint가 돌려준 핸들의 최상위 창을 묻습니다(잘못돼도 null).
            let root = unsafe { GetAncestor(hit, GA_ROOT) };
            if !root.is_invalid() && is_toast_host(root) {
                TOAST_HWND.store(root.0 as isize, Ordering::Release);
                return shown_rect(root);
            }
        }
        None
    }

    /// 토스트 호스트 프로세스 ID. 이미 찾은 토스트 창이 있으면 그 창에서, 없으면 프로세스 목록에서.
    fn host_pid() -> Option<u32> {
        if let Some(hwnd) = cached() {
            return Some(window_pid(hwnd));
        }
        // SAFETY: 프로세스 목록 스냅숏을 만들고 아래에서 반드시 닫습니다.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        // SAFETY: entry.dwSize를 채운 구조체를 넘기고, snap은 위에서 만든 유효한 스냅숏입니다.
        let mut more = unsafe { Process32FirstW(snap, &raw mut entry) }.is_ok();
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            if is_host_exe(&String::from_utf16_lossy(&entry.szExeFile[..len])) {
                found = Some(entry.th32ProcessID);
                break;
            }
            // SAFETY: 위와 같습니다.
            more = unsafe { Process32NextW(snap, &raw mut entry) }.is_ok();
        }
        // SAFETY: CreateToolhelp32Snapshot으로 만든 핸들을 한 번만 닫습니다.
        let _ = unsafe { CloseHandle(snap) };
        found
    }

    unsafe extern "system" fn on_event(
        _hook: HWINEVENTHOOK,
        _event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if hwnd.is_invalid() || id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
            return;
        }
        let known = TOAST_HWND.load(Ordering::Acquire) == hwnd.0 as isize;
        if !known {
            if !is_toast_host(hwnd) {
                return;
            }
            TOAST_HWND.store(hwnd.0 as isize, Ordering::Release);
        }
        let rect = shown_rect(hwnd);
        WATCH.with(|watch| {
            // 콜백 안에서 unwatch를 부르면 빌림이 겹치므로 try_borrow로 피합니다.
            if let Ok(watch) = watch.try_borrow()
                && let Some(watch) = watch.as_ref()
            {
                (watch.on_change)(rect);
            }
        });
    }

    pub fn watch(on_change: Box<dyn Fn(Option<ScreenRect>)>) -> bool {
        let replaced = WATCH.with(|watch| {
            let mut watch = watch.borrow_mut();
            match watch.as_mut() {
                Some(existing) => {
                    existing.on_change = on_change;
                    None
                }
                None => Some(on_change),
            }
        });
        let Some(on_change) = replaced else {
            return true;
        };
        let Some(pid) = host_pid() else {
            tracing::debug!("toast host process not found; not watching toasts");
            return false;
        };
        // SHOW(0x8002)부터 UNCLOAKED(0x8018)까지: 표시·숨김·위치 변경·cloak 이벤트를 한 훅으로 받습니다.
        // 토스트 호스트 프로세스로 한정해서 다른 창의 이벤트(커서 이동 등)는 오지 않습니다.
        // SAFETY: 콜백은 'static 함수이고 out-of-context라 DLL이 필요 없습니다. 반환된 훅은
        // 이 스레드의 WATCH에 보관했다가 같은 스레드의 unwatch에서 해제합니다.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_UNCLOAKED,
                None,
                Some(on_event),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_invalid() {
            tracing::warn!("SetWinEventHook for toast failed");
            return false;
        }
        WATCH.with(|watch| *watch.borrow_mut() = Some(Watch { hook, on_change }));
        true
    }

    pub fn unwatch() {
        let taken = WATCH.with(|watch| watch.try_borrow_mut().ok().and_then(|mut w| w.take()));
        if let Some(watch) = taken {
            // SAFETY: 이 스레드에서 SetWinEventHook으로 건 훅을 한 번만 해제합니다.
            let _ = unsafe { UnhookWinEvent(watch.hook) };
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn matches_host_exe_case_insensitively() {
            assert!(super::is_host_exe(
                r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe"
            ));
            assert!(!super::is_host_exe(r"C:\Windows\explorer.exe"));
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ScreenRect;

    pub fn visible_toast(_probes: &[(i32, i32)]) -> Option<ScreenRect> {
        None
    }

    pub fn watch(_on_change: Box<dyn Fn(Option<ScreenRect>)>) -> bool {
        false
    }

    pub fn unwatch() {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn probing_and_unwatching_never_panic() {
        let _ = super::visible_toast(&[(0, 0)]);
        super::unwatch();
    }
}
