//! 파일을 끄는 동안 시작한 창을 화면에서 감춥니다. 창에 가려 있던 앱에도 바로 놓을 수 있습니다.
//!
//! 창을 숨기면(`SW_HIDE`) 끄는 도중에 활성 창이 바뀌므로, DWM cloak으로 보이지만 않게 합니다.
//! cloak된 창은 살아 있는 채로 마우스가 뒤 창에 닿습니다.

/// 화면 좌표(물리 px)의 사각형. 오른쪽과 아래 끝은 들어가지 않습니다.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Bounds {
    fn contains(self, (x, y): (i32, i32)) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// 살아 있는 동안 커서를 지켜보다가 창 밖으로 나가면 창을 감추고, 놓으면(drop) 다시 보이게 합니다.
/// 창 안에서는 남겨 두므로, 조금 끌었다 놓은 파일이 뒤에 있던 앱에 떨어지지 않고 취소됩니다.
///
/// 드래그를 시작하기 직전에 만들고 드래그가 끝나면 바로 놓습니다. 감추지 못해도 드래그는 그대로 됩니다.
#[must_use = "바로 놓으면 창을 감추지 않습니다"]
pub struct DragCover {
    #[cfg(windows)]
    inner: imp::Cover,
}

impl DragCover {
    /// `hwnd`는 이 프로세스의 최상위 창이어야 합니다.
    pub fn start(hwnd: isize) -> Self {
        #[cfg(not(windows))]
        let _ = hwnd;
        Self {
            #[cfg(windows)]
            inner: imp::Cover::start(hwnd),
        }
    }

    /// 창이 아직 활성 창인지. 놓은 앱이 앞으로 나왔으면 `false`입니다.
    pub fn is_foreground(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.is_foreground()
        }
        #[cfg(not(windows))]
        {
            true
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::{self, RecvTimeoutError, Sender};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetWindowRect,
    };
    use windows::core::BOOL;

    use super::Bounds;

    /// 끄는 동안에만 도는 확인 간격. 메인 스레드는 OLE 드래그 루프에 있어 따로 봅니다.
    const CHECK_EVERY: Duration = Duration::from_millis(15);

    pub struct Cover {
        hwnd: isize,
        stop: Option<Sender<()>>,
        worker: Option<JoinHandle<()>>,
    }

    impl Cover {
        pub fn start(hwnd: isize) -> Self {
            let (stop, stopped) = mpsc::channel::<()>();
            let worker = bounds(hwnd).and_then(|window| {
                thread::Builder::new()
                    .name("drag-cover".into())
                    .spawn(move || {
                        while stopped.recv_timeout(CHECK_EVERY) == Err(RecvTimeoutError::Timeout) {
                            if cursor().is_some_and(|at| !window.contains(at)) {
                                set_cloak(hwnd, true);
                                return;
                            }
                        }
                    })
                    .ok()
            });
            Self {
                hwnd,
                stop: Some(stop),
                worker,
            }
        }

        pub fn is_foreground(&self) -> bool {
            // SAFETY: 인자가 없고 핸들 값만 돌려줍니다.
            unsafe { GetForegroundWindow() }.0 as isize == self.hwnd
        }
    }

    impl Drop for Cover {
        fn drop(&mut self) {
            // 스레드가 끝난 뒤에 되돌려야 늦게 감춘 창이 그대로 남지 않습니다.
            drop(self.stop.take());
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            set_cloak(self.hwnd, false);
        }
    }

    fn cursor() -> Option<(i32, i32)> {
        let mut at = POINT::default();
        // SAFETY: `at`은 이 스택 프레임의 유효한 출력 위치입니다.
        unsafe { GetCursorPos(&raw mut at) }.ok()?;
        Some((at.x, at.y))
    }

    fn bounds(hwnd: isize) -> Option<Bounds> {
        let mut rect = RECT::default();
        // SAFETY: `rect`는 이 스택 프레임의 유효한 출력 위치입니다. 창이 없으면 에러만 돌려줍니다.
        unsafe { GetWindowRect(HWND(hwnd as *mut core::ffi::c_void), &raw mut rect) }.ok()?;
        Some(Bounds {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    }

    fn set_cloak(hwnd: isize, on: bool) {
        let value = BOOL::from(on);
        // SAFETY: `value`는 호출 동안 살아 있는 BOOL이고 크기를 정확히 넘깁니다. 창이 이미 없으면
        // 에러만 돌려줍니다.
        let result = unsafe {
            DwmSetWindowAttribute(
                HWND(hwnd as *mut core::ffi::c_void),
                DWMWA_CLOAK,
                (&raw const value).cast(),
                size_of::<BOOL>() as u32,
            )
        };
        if let Err(err) = result {
            tracing::warn!(%err, on, "failed to cloak the drag source window");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_cover_the_window_but_not_its_far_edges() {
        let window = Bounds {
            left: -200,
            top: 50,
            right: 300,
            bottom: 400,
        };
        assert!(window.contains((-200, 50)));
        assert!(window.contains((299, 399)));
        assert!(!window.contains((-201, 100)));
        assert!(!window.contains((300, 100)));
        assert!(!window.contains((0, 49)));
        assert!(!window.contains((0, 400)));
    }
}
