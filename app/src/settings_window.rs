//! 설정 창(DESIGN.md §6-4, 560 × 680). 열 때 만들고 닫으면 파괴합니다.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// 설정 창 라벨. `ui/settings.html`을 엽니다.
pub const SETTINGS: &str = "settings";

const WIDTH: f64 = 560.0;
const HEIGHT: f64 = 680.0;

/// 설정 창을 열거나, 이미 열려 있으면 앞으로 가져옵니다.
pub fn open(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(SETTINGS) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    // 갤러리에서 열었다면 갤러리는 포커스를 잃어 스스로 숨습니다.
    let built = WebviewWindowBuilder::new(app, SETTINGS, WebviewUrl::App("settings.html".into()))
        .title("Catchup 설정")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .resizable(false)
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
