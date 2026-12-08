//! 갤러리 창 수명주기: 열 때 생성하고, 포커스를 잃으면 숨기고,
//! 일정 시간 다시 열지 않으면 파괴해서 WebView2 프로세스를 해제합니다.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tauri::{
    AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};

pub const GALLERY: &str = "gallery";

/// DESIGN.md §6-1 갤러리 크기.
const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 520.0;
const MARGIN: i32 = 12;

/// 트레이를 클릭하면 먼저 창이 포커스를 잃어 숨겨지고, 그다음 클릭 이벤트가 옵니다.
/// 이 시간 안에 blur로 숨겨졌다면 그 클릭은 "닫기"로 봅니다.
const BLUR_TOGGLE_GUARD: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct GalleryState {
    /// 숨길 때마다 올리고, 열 때도 올려서 대기 중인 파괴 예약을 무효화합니다.
    generation: AtomicU64,
    last_blur_hide: Mutex<Option<Instant>>,
}

pub fn toggle(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(GALLERY)
        && win.is_visible().unwrap_or(false)
    {
        hide(app);
        return;
    }
    let state = app.state::<GalleryState>();
    let recently_blurred = state
        .last_blur_hide
        .lock()
        .unwrap()
        .is_some_and(|t| t.elapsed() < BLUR_TOGGLE_GUARD);
    if !recently_blurred {
        open(app);
    }
}

/// 전역 단축키로 갤러리를 열거나 닫습니다. 보이고 포커스가 있으면 숨기고, 아니면 열어 포커스합니다.
pub fn toggle_from_hotkey(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(GALLERY)
        && win.is_visible().unwrap_or(false)
        && win.is_focused().unwrap_or(false)
    {
        hide(app);
    } else {
        open(app);
    }
}

pub fn open(app: &AppHandle) {
    let win = match app.get_webview_window(GALLERY) {
        Some(win) => win,
        None => match create(app) {
            Ok(win) => win,
            Err(err) => {
                tracing::error!(%err, "failed to create gallery window");
                return;
            }
        },
    };

    app.state::<GalleryState>()
        .generation
        .fetch_add(1, Ordering::SeqCst);

    if let Err(err) = place_bottom_right(&win) {
        tracing::warn!(%err, "failed to position gallery window");
    }
    let _ = win.show();
    let _ = win.unminimize();
    let _ = win.set_focus();
    // 갤러리를 열었으면 새 스크린샷을 본 것으로 칩니다. 배지는 각 항목을 쓸 때까지 남습니다.
    crate::tray::acknowledge(app);
}

pub fn hide(app: &AppHandle) {
    let Some(win) = app.get_webview_window(GALLERY) else {
        return;
    };
    if win.is_visible().unwrap_or(false) {
        let _ = win.hide();
        schedule_destroy(app);
    }
}

fn create(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    tracing::info!("creating gallery window");
    let win = WebviewWindowBuilder::new(app, GALLERY, WebviewUrl::default())
        .title("Catchup")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .shadow(true) // Windows 11에서 둥근 모서리와 그림자
        .visible(false)
        .build()?;

    let handle = app.clone();
    win.on_window_event(move |event| {
        if let WindowEvent::Focused(false) = event {
            *handle
                .state::<GalleryState>()
                .last_blur_hide
                .lock()
                .unwrap() = Some(Instant::now());
            hide(&handle);
        }
    });

    Ok(win)
}

fn schedule_destroy(app: &AppHandle) {
    let state = app.state::<GalleryState>();
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let idle = crate::settings::current(app).gallery_idle_destroy();
    let app = app.clone();

    thread::spawn(move || {
        thread::sleep(idle);
        if app
            .state::<GalleryState>()
            .generation
            .load(Ordering::SeqCst)
            != generation
        {
            return; // 그사이 다시 열렸거나 새로 숨겨짐
        }
        if let Some(win) = app.get_webview_window(GALLERY)
            && !win.is_visible().unwrap_or(true)
        {
            tracing::info!("gallery idle for {idle:?}; destroying webview");
            let _ = win.destroy();
        }
    });
}

/// 작업 표시줄 위, 화면 오른쪽 아래에 붙입니다.
fn place_bottom_right(win: &WebviewWindow) -> tauri::Result<()> {
    let Some(monitor) = win.primary_monitor()? else {
        return Ok(());
    };
    let area = monitor.work_area();
    let size = win.outer_size()?;
    let x = area.position.x + area.size.width as i32 - size.width as i32 - MARGIN;
    let y = area.position.y + area.size.height as i32 - size.height as i32 - MARGIN;
    win.set_position(PhysicalPosition::new(x, y))
}
