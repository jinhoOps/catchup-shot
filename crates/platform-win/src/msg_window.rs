//! 전용 스레드에서 도는 메시지 전용 창(`HWND_MESSAGE`). [`crate::hotkey`]와 [`crate::clipboard_watch`]가
//! 함께 씁니다.
//!
//! [`spawn`]은 새 스레드에 창을 만들고, 그 스레드에서 `setup`으로 처리기를 만든 뒤 메시지 루프를 돌립니다.
//! 돌려받은 [`MessageThread`]를 드롭하면 루프를 멈추고 [`Handler::teardown`] → 창 파괴 → 처리기 드롭 순서로
//! 정리합니다. 폴링하지 않습니다.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, HWND_MESSAGE, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WNDCLASSEXW,
};
use windows::core::PCWSTR;

use crate::{PlatformError, Result, os_err};

/// 드롭이 창 스레드에 보내는 종료 요청.
const WM_STOP: u32 = WM_APP + 1;

/// 창 스레드에서 메시지를 처리하는 쪽. 모든 메서드는 그 스레드에서만 불립니다.
pub(crate) trait Handler: 'static {
    /// 창 메시지 하나를 처리합니다. 처리했으면 결과를, 아니면 `None`(기본 창 프로시저로 넘김)을 돌려줍니다.
    /// 패닉하면 안 됩니다(`extern "system"` 밖으로 풀리면 프로세스가 중단됨). 사용자 콜백은
    /// `catch_unwind`로 감싸서 부릅니다.
    fn handle(&self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT>;

    /// 창을 파괴하기 직전에 한 번 불립니다. `setup`에서 등록한 것을 해제합니다.
    fn teardown(&self, hwnd: HWND);
}

/// [`spawn`]이 돌려주는 창 스레드 핸들. 드롭하면 스레드를 멈추고 끝날 때까지 기다립니다.
#[derive(Debug)]
pub(crate) struct MessageThread {
    /// 스레드 사이로 넘기려고 정수로 들고 있는 창 핸들.
    hwnd: isize,
    thread: Option<JoinHandle<()>>,
}

impl Drop for MessageThread {
    fn drop(&mut self) {
        // 스레드가 이미 끝났으면 창도 없어서 PostMessageW가 실패합니다. 그래도 join은 바로 끝납니다.
        // SAFETY: 창 핸들 값만 넘깁니다. 이미 파괴된 창이면 실패를 돌려줄 뿐입니다.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_STOP,
                WPARAM(0),
                LPARAM(0),
            )
        };
        if let Some(thread) = self.thread.take() {
            // 콜백 안에서 핸들을 드롭하면 자기 자신을 join하게 되므로 건너뜁니다.
            // 그 경우 스레드는 위 종료 메시지를 받고 스스로 정리합니다.
            if thread.thread().id() != thread::current().id() {
                let _ = thread.join();
            }
        }
    }
}

/// 새 스레드 `thread_name`에 `class_name` 클래스의 메시지 전용 창을 만들고 메시지 루프를 돌립니다.
///
/// `setup`은 그 스레드에서 창 핸들을 받아 처리기를 만듭니다(예: `RegisterHotKey`). `setup`이 실패하면
/// 창을 파괴하고 그 에러를 돌려줍니다. 클래스 이름은 처리기 타입마다 달라야 합니다(창 프로시저가 타입별).
pub(crate) fn spawn<H, F>(thread_name: &str, class_name: PCWSTR, setup: F) -> Result<MessageThread>
where
    H: Handler,
    F: FnOnce(HWND) -> Result<H> + Send + 'static,
{
    // PCWSTR은 Send가 아니므로 정적 문자열 주소를 정수로 넘깁니다.
    let class_addr = class_name.0 as usize;
    let (ready_tx, ready_rx) = mpsc::channel::<Result<isize>>();
    let thread = thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || run::<H, F>(PCWSTR(class_addr as *const u16), setup, &ready_tx))
        .map_err(|e| PlatformError::Os(format!("{thread_name} 스레드를 만들지 못했습니다: {e}")))?;
    match ready_rx.recv() {
        Ok(Ok(hwnd)) => Ok(MessageThread {
            hwnd,
            thread: Some(thread),
        }),
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => {
            let _ = thread.join();
            Err(PlatformError::Os(format!(
                "{thread_name} 스레드가 준비 전에 끝났습니다"
            )))
        }
    }
}

/// 창 스레드 본문. 준비 결과를 `ready`로 알리고, 종료 요청을 받을 때까지 메시지를 돌립니다.
fn run<H, F>(class_name: PCWSTR, setup: F, ready: &mpsc::Sender<Result<isize>>)
where
    H: Handler,
    F: FnOnce(HWND) -> Result<H>,
{
    let hwnd = match create_window::<H>(class_name) {
        Ok(hwnd) => hwnd,
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    let handler = match setup(hwnd) {
        Ok(handler) => Box::new(handler),
        Err(err) => {
            destroy_window(hwnd);
            let _ = ready.send(Err(err));
            return;
        }
    };
    // SAFETY: `hwnd`는 이 스레드가 방금 만든 창입니다. `handler`는 아래에서 창을 파괴하고 포인터를
    // 지운 뒤에야 드롭되므로, 창 프로시저가 보는 동안 살아 있습니다.
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, std::ptr::from_ref(&*handler) as isize) };
    let _ = ready.send(Ok(hwnd.0 as isize));

    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg`는 올바른 출력 버퍼입니다. 이 스레드의 모든 메시지를 받습니다.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        // 0 = WM_QUIT, -1 = 에러. 둘 다 정리하고 끝냅니다.
        if got.0 == 0 || got.0 == -1 {
            break;
        }
        // SAFETY: `GetMessageW`가 채운 메시지를 그대로 넘깁니다.
        unsafe { DispatchMessageW(&msg) };
    }

    handler.teardown(hwnd);
    destroy_window(hwnd);
    drop(handler);
}

fn create_window<H: Handler>(class_name: PCWSTR) -> Result<HWND> {
    // SAFETY: NULL 이름은 이 프로세스의 실행 파일 모듈을 뜻합니다.
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| os_err("GetModuleHandleW", &e))?;
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc::<H>),
        hInstance: instance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    // SAFETY: `class`는 올바르게 채운 구조체이고 클래스 이름은 정적 상수입니다.
    if unsafe { RegisterClassExW(&class) } == 0 {
        let err = windows::core::Error::from_thread();
        // 같은 종류의 창이 이미 등록했으면 그대로 씁니다. 클래스는 프로세스가 끝날 때까지 둡니다.
        if err.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
            return Err(os_err("RegisterClassExW", &err));
        }
    }
    // SAFETY: 위에서 등록한 클래스로 보이지 않는 메시지 전용 창을 만듭니다.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            class_name,
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| os_err("CreateWindowExW", &e))
}

fn destroy_window(hwnd: HWND) {
    // SAFETY: 이 스레드가 만든 창입니다. 파괴 전에 처리기 포인터를 지워 창 프로시저가
    // 곧 드롭될 처리기를 보지 않게 합니다.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(hwnd);
    }
}

extern "system" fn wndproc<H: Handler>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_STOP {
        // SAFETY: 이 스레드의 메시지 루프에 WM_QUIT를 넣을 뿐입니다.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: `GWLP_USERDATA`에는 `run`이 넣은 `H` 포인터나 0만 들어갑니다. 처리기는 포인터를 0으로
    // 지운 뒤에만 드롭되고, 이 창 프로시저는 같은 스레드에서만 불립니다. 클래스마다 `H`가 하나라서
    // 다른 타입의 포인터를 볼 일은 없습니다.
    let handler = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const H).as_ref() };
    if let Some(result) = handler.and_then(|h| h.handle(hwnd, msg, wparam, lparam)) {
        return result;
    }
    // SAFETY: 받은 인자를 그대로 기본 창 프로시저에 넘깁니다.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
