//! 설정 창(DESIGN.md §6-4, 560 × 840). 열 때 만들고 닫으면 파괴합니다.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// 설정 창 라벨. `ui/settings.html`을 엽니다.
pub const SETTINGS: &str = "settings";

const WIDTH: f64 = 560.0;
const HEIGHT: f64 = 840.0;
const MIN_WIDTH: f64 = 500.0;
const MIN_HEIGHT: f64 = 600.0;
const WORK_AREA_MARGIN: f64 = 48.0;

static CREATING: AtomicBool = AtomicBool::new(false);

struct CreatingReset;

impl Drop for CreatingReset {
    fn drop(&mut self) {
        CREATING.store(false, Ordering::Release);
    }
}

/// 설정 창을 열거나, 이미 열려 있으면 앞으로 가져옵니다.
///
/// Windows에서 메인 스레드 콜백(트레이 메뉴 등)이나 동기 IPC 안에서 바로 WebView2 창을 만들면
/// 교착 상태가 날 수 있어(`wry#583`), 새 창 생성은 `spawn_blocking`으로 넘깁니다.
pub fn open(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(SETTINGS) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    if CREATING.swap(true, Ordering::AcqRel) {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = CreatingReset;
        create_and_show(&handle);
    });
}

/// 모니터 작업 영역(논리 높이)을 넘지 않도록 설정 창 높이를 맞춥니다.
fn fitted_height(work_area_logical_height: f64) -> f64 {
    let available = (work_area_logical_height - WORK_AREA_MARGIN).max(MIN_HEIGHT);
    HEIGHT.min(available)
}

fn create_and_show(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(SETTINGS) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    let height = app
        .primary_monitor()
        .ok()
        .flatten()
        .filter(|m| m.scale_factor() > 0.0)
        .map(|m| fitted_height(f64::from(m.work_area().size.height) / m.scale_factor()))
        .unwrap_or(HEIGHT);
    // 갤러리에서 열었다면 갤러리는 포커스를 잃어 스스로 숨습니다.
    let built = WebviewWindowBuilder::new(app, SETTINGS, WebviewUrl::App("settings.html".into()))
        .title("Catchup 설정")
        .inner_size(WIDTH, height)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .decorations(false)
        .resizable(true)
        .shadow(true)
        .center()
        .visible(false)
        .build();
    match built {
        Ok(win) => {
            let handle = app.clone();
            win.on_window_event(move |event| {
                // 단축키 녹화 중에 창이 닫혀도 전역 단축키가 풀린 채로 남지 않게 복원합니다.
                if let WindowEvent::Destroyed = event
                    && let Some(hotkey) = handle.try_state::<crate::hotkey::HotkeyManager>()
                {
                    hotkey.resume();
                }
            });
            let _ = win.show();
            let _ = win.set_focus();
        }
        Err(err) => tracing::error!(%err, "failed to create settings window"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitted_height_respects_ratio_and_work_area() {
        assert!((fitted_height(1392.0) - HEIGHT).abs() < 1e-6);
        assert!((fitted_height(1032.0) - HEIGHT).abs() < 1e-6);
        assert!((fitted_height(825.0) - 777.0).abs() < 1e-6);
        assert!((fitted_height(500.0) - MIN_HEIGHT).abs() < 1e-6);
    }
}
