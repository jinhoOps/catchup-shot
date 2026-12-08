//! 첫 실행 온보딩 창(480 × 560, 프레임 없음, 작업 표시줄 제외). 열 때 만들고 닫으면 파괴합니다.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// 온보딩 창 라벨. `ui/onboarding.html`을 엽니다.
pub const ONBOARDING: &str = "onboarding";

const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 560.0;

/// 첫 실행 온보딩 창을 열거나, 이미 열려 있으면 앞으로 가져옵니다.
pub fn open(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(ONBOARDING) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    let built =
        WebviewWindowBuilder::new(app, ONBOARDING, WebviewUrl::App("onboarding.html".into()))
            .title("Catchup")
            .inner_size(WIDTH, HEIGHT)
            .decorations(false)
            .resizable(false)
            .skip_taskbar(true)
            .shadow(true)
            .center()
            .visible(false)
            .build();
    match built {
        Ok(win) => {
            let handle = app.clone();
            win.on_window_event(move |event| {
                // 어느 단계에서 닫아도 다시 띄우지 않도록 완료로 저장합니다.
                if matches!(
                    event,
                    WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
                ) {
                    crate::settings::mark_onboarding_done(&handle);
                }
            });
            let _ = win.show();
            let _ = win.set_focus();
        }
        Err(err) => tracing::error!(%err, "failed to create onboarding window"),
    }
}
