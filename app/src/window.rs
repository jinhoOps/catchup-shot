//! 갤러리 창 수명주기: 열 때 생성하고, 포커스를 잃으면 숨기고,
//! 일정 시간 다시 열지 않으면 파괴해서 WebView2 프로세스를 해제합니다.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use tauri::{
    AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};

pub const GALLERY: &str = "gallery";

/// DESIGN.md §6-1 갤러리 크기. 해상도·배율과 관계없이 같은 체감이 되도록 작업 영역 대비 비율로 정합니다.
/// 갤러리가 차지하는 작업 영역 면적 비율.
const AREA_RATIO: f64 = 0.36;
/// 가로 ÷ 세로.
const ASPECT: f64 = 960.0 / 700.0;
/// 작업 영역 한 변 대비 최대 비율.
const MAX_SIDE_RATIO: f64 = 0.9;
/// 모니터를 못 찾았을 때 쓰는 크기(논리 px).
const FALLBACK_WIDTH: f64 = 960.0;
const FALLBACK_HEIGHT: f64 = 700.0;
/// 화면이 작거나 배율이 커도 이보다는 줄이지 않습니다(논리 px).
const MIN_WIDTH: f64 = 720.0;
const MIN_HEIGHT: f64 = 520.0;
const CENTER_OFFSET_RATIO: f64 = 0.04;

/// 트레이를 클릭하면 먼저 창이 포커스를 잃어 숨겨지고, 그다음 클릭 이벤트가 옵니다.
/// 이 시간 안에 blur로 숨겨졌다면 그 클릭은 "닫기"로 봅니다.
const BLUR_TOGGLE_GUARD: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct GalleryState {
    /// 숨길 때마다 올리고, 열 때도 올려서 대기 중인 파괴 예약을 무효화합니다.
    generation: AtomicU64,
    creating: AtomicBool,
    last_blur_hide: Mutex<Option<Instant>>,
}

struct CreatingReset(AppHandle);

impl Drop for CreatingReset {
    fn drop(&mut self) {
        self.0
            .state::<GalleryState>()
            .creating
            .store(false, Ordering::Release);
    }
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
        .unwrap_or_else(PoisonError::into_inner)
        .is_some_and(|t| t.elapsed() < BLUR_TOGGLE_GUARD);
    if !recently_blurred {
        open(app);
    }
}

/// 전역 단축키로 갤러리를 열거나 닫습니다.
///
/// Windows 단일 WebView 창(`has_children == false`)에서는 키보드 포커스가 자식 WebView2 HWND에
/// 있어서 `tao`의 `is_focused()`가 항상 `false`를 돌려줍니다. 갤러리는 포커스를 잃을 때
/// `WindowEvent::Focused(false)`로 스스로 숨으므로 `is_visible()`로 열림 여부를 판정합니다.
pub fn toggle_from_hotkey(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(GALLERY)
        && win.is_visible().unwrap_or(false)
    {
        hide(app);
    } else {
        open(app);
    }
}

pub fn open(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(GALLERY) {
        show_and_focus(app, &win);
        return;
    }
    if app
        .state::<GalleryState>()
        .creating
        .swap(true, Ordering::AcqRel)
    {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = CreatingReset(handle.clone());
        let win = match handle.get_webview_window(GALLERY) {
            Some(win) => win,
            None => match create(&handle) {
                Ok(win) => win,
                Err(err) => {
                    tracing::error!(%err, "failed to create gallery window");
                    return;
                }
            },
        };
        show_and_focus(&handle, &win);
    });
}

fn show_and_focus(app: &AppHandle, win: &WebviewWindow) {
    app.state::<GalleryState>()
        .generation
        .fetch_add(1, Ordering::SeqCst);

    if let Err(err) = place_centered_below(win) {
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
    let (width, height) = match app.primary_monitor()? {
        Some(monitor) => {
            let area = monitor
                .work_area()
                .size
                .to_logical::<f64>(monitor.scale_factor());
            fit_size(area.width, area.height)
        }
        None => (FALLBACK_WIDTH, FALLBACK_HEIGHT),
    };
    tracing::info!(width, height, "creating gallery window");
    let win = WebviewWindowBuilder::new(app, GALLERY, WebviewUrl::default())
        .title("Catchup")
        .inner_size(width, height)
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
                .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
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

/// 작업 표시줄을 제외한 화면 작업 영역의 중앙보다 약간 아래에 둡니다.
fn place_centered_below(win: &WebviewWindow) -> tauri::Result<()> {
    let Some(monitor) = win.primary_monitor()? else {
        return Ok(());
    };
    let area = monitor.work_area();
    let size = win.outer_size()?;
    let area_width = i64::from(area.size.width);
    let area_height = i64::from(area.size.height);
    let window_width = i64::from(size.width);
    let window_height = i64::from(size.height);
    let max_x_offset = (area_width - window_width).max(0);
    let max_y_offset = (area_height - window_height).max(0);
    let x_offset = ((area_width - window_width) / 2).clamp(0, max_x_offset);
    let y_offset = ((area_height - window_height) / 2
        + (area_height as f64 * CENTER_OFFSET_RATIO).round() as i64)
        .clamp(0, max_y_offset);
    let x = i64::from(area.position.x) + x_offset;
    let y = i64::from(area.position.y) + y_offset;
    win.set_position(PhysicalPosition::new(x as i32, y as i32))
}

/// 작업 영역(논리 px)에 맞춘 갤러리 크기(논리 px).
///
/// 면적이 작업 영역의 [`AREA_RATIO`]가 되도록 [`ASPECT`] 비율로 정하고, 한 변이 작업 영역의
/// [`MAX_SIDE_RATIO`]를 넘지 않게 줄입니다. 면적 비율은 DPI 배율과 무관하므로 FHD·QHD 어디서나
/// 화면에서 차지하는 몫이 같습니다.
fn fit_size(area_width: f64, area_height: f64) -> (f64, f64) {
    let mut height = (AREA_RATIO * area_width * area_height / ASPECT).sqrt();
    height = height
        .min(MAX_SIDE_RATIO * area_height)
        .min(MAX_SIDE_RATIO * area_width / ASPECT);
    let width = height * ASPECT;
    (width.max(MIN_WIDTH).round(), height.max(MIN_HEIGHT).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area_share((w, h): (f64, f64), aw: f64, ah: f64) -> f64 {
        w * h / (aw * ah)
    }

    #[test]
    fn fhd_and_qhd_get_the_same_share_of_the_screen() {
        // 작업 표시줄(100%에서 48px)을 뺀 작업 영역
        let fhd = fit_size(1920.0, 1032.0);
        let qhd = fit_size(2560.0, 1392.0);
        assert_eq!(fhd, (989.0, 721.0));
        assert_eq!(qhd, (1326.0, 967.0));
        for (size, aw, ah) in [(fhd, 1920.0, 1032.0), (qhd, 2560.0, 1392.0)] {
            assert!((area_share(size, aw, ah) - AREA_RATIO).abs() < 0.005);
        }
    }

    #[test]
    fn scaling_does_not_change_the_share() {
        // FHD 125%(1536 × 826 논리 px), QHD 150%(1707 × 928 논리 px)
        for (aw, ah) in [(1536.0, 826.0), (1707.0, 928.0)] {
            let size = fit_size(aw, ah);
            assert!((area_share(size, aw, ah) - AREA_RATIO).abs() < 0.005);
            assert!(area_share(size, aw, ah) < 0.5);
        }
    }

    #[test]
    fn never_smaller_than_the_minimum() {
        // FHD 150%(1280 × 688 논리 px)는 비율대로면 최소보다 작습니다.
        assert_eq!(fit_size(1280.0, 688.0), (MIN_WIDTH, MIN_HEIGHT));
    }
}
