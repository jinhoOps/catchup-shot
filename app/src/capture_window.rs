//! 영역 캡처 창: 단축키를 누른 순간의 화면을 얼려 모니터 전체에 덮고, 그 위에서 영역을 골라 바로 편집합니다.
//!
//! 화면은 창을 만들기 전에 찍습니다(WebView2가 뜨는 수백 ms 사이에 화면이 바뀌거나 이 창이 찍히지 않게).
//! 창은 숨긴 채 만들고, UI가 얼린 화면을 다 그린 뒤 [`show`]를 불러야 보입니다(하얀 화면 번쩍임 방지).
//! 닫으면 파괴해 WebView2를 해제합니다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use catchup_platform_win::screen::{self, ScreenShot};
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

/// 영역 캡처 창 라벨. `ui/capture.html`을 엽니다.
pub const CAPTURE: &str = "capture";

/// 창을 만드는 중에 단축키를 또 눌러도 한 번만 만듭니다.
static OPENING: AtomicBool = AtomicBool::new(false);

/// 숨은 창이 화면을 그려 보일 때까지 기다려 주는 시간. 이보다 오래 숨어 있으면 페이지를 못 불러온 것으로
/// 보고, 단축키를 다시 누를 때 새로 만듭니다.
const LOAD_TIMEOUT: Duration = Duration::from_secs(3);

struct OpeningReset;

impl Drop for OpeningReset {
    fn drop(&mut self) {
        OPENING.store(false, Ordering::Release);
    }
}

/// 찍어 두고 UI가 가져가기를 기다리는 화면. `app.manage()`로 등록합니다.
#[derive(Default)]
pub struct PendingFrame(Mutex<Option<ScreenShot>>);

/// 마지막으로 창을 만든 시각.
static CREATED_AT: Mutex<Option<Instant>> = Mutex::new(None);

impl PendingFrame {
    fn put(&self, frame: Option<ScreenShot>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = frame;
    }

    /// 화면을 꺼냅니다. 4K면 33MB라 넘겨준 뒤에는 들고 있지 않습니다.
    pub fn take(&self) -> Option<ScreenShot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// 전역 단축키로 영역 캡처를 시작합니다. 창 생성이 오래 걸리므로 메인 스레드에서 부르지 않습니다.
pub fn start(app: &AppHandle) {
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    let _reset = OpeningReset;
    if let Some(win) = app.get_webview_window(CAPTURE) {
        // 이미 고르는 중이면 새로 찍지 않습니다(편집하던 내용이 사라지지 않게).
        if win.is_visible().unwrap_or(false) {
            let _ = win.set_focus();
            return;
        }
        let loading = CREATED_AT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|at| at.elapsed() < LOAD_TIMEOUT);
        if loading {
            return;
        }
        tracing::warn!("capture window never became visible; recreating it");
        if let Err(err) = win.destroy() {
            tracing::error!(%err, "failed to destroy the stuck capture window");
            return;
        }
    }
    let started = Instant::now();
    let frame = match screen::capture_monitor_at_cursor() {
        Ok(frame) => frame,
        Err(err) => {
            tracing::error!(%err, "failed to capture the screen");
            return;
        }
    };
    let position = PhysicalPosition::new(frame.left, frame.top);
    let size = PhysicalSize::new(frame.width, frame.height);
    let pending = app.state::<PendingFrame>();
    pending.put(Some(frame));
    if let Err(err) = create(app, position, size) {
        pending.put(None);
        tracing::error!(%err, "failed to create capture window");
        if let Some(win) = app.get_webview_window(CAPTURE) {
            let _ = win.destroy();
        }
        return;
    }
    *CREATED_AT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    tracing::debug!(
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "capture window created"
    );
}

fn create(
    app: &AppHandle,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> tauri::Result<()> {
    let win = WebviewWindowBuilder::new(app, CAPTURE, WebviewUrl::App("capture.html".into()))
        .title("Catchup 영역 캡처")
        .decorations(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .shadow(false)
        .visible(false)
        .build()?;
    cover(&win, position, size)
}

/// 모니터를 정확히 덮습니다. 배율이 다른 모니터로 옮기면 Windows가 크기를 다시 조절하므로 옮긴 뒤에
/// 크기를 맞춥니다.
fn cover(
    win: &WebviewWindow,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> tauri::Result<()> {
    win.set_position(position)?;
    win.set_size(size)?;
    win.set_position(position)
}

/// UI가 얼린 화면을 그렸습니다. 창을 보이고 키보드 포커스를 가져옵니다.
pub fn show(win: &WebviewWindow) -> tauri::Result<()> {
    win.show()?;
    win.set_focus()
}
