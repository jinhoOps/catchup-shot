//! 간단 스크린샷 편집 창(920 × 680, 최소 640 × 460). 열 때 만들고 닫으면 파괴합니다.

use std::sync::atomic::{AtomicBool, Ordering};

use catchup_core::{EditorOpenPayload, events};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// 편집 창 라벨. `ui/editor.html`을 엽니다.
pub const EDITOR: &str = "editor";

const WIDTH: f64 = 920.0;
const HEIGHT: f64 = 680.0;
const MIN_WIDTH: f64 = 640.0;
const MIN_HEIGHT: f64 = 460.0;

static CREATING: AtomicBool = AtomicBool::new(false);

struct CreatingReset;

impl Drop for CreatingReset {
    fn drop(&mut self) {
        CREATING.store(false, Ordering::Release);
    }
}

/// 편집 창을 열거나, 이미 열려 있으면 해당 스크린샷을 불러오며 앞으로 가져옵니다.
///
/// Windows에서 메인 스레드 콜백이나 동기 IPC 안에서 WebView2 창을 만들면 교착 상태가 날 수 있어
/// (`wry#583`), 새 창 생성은 `spawn_blocking`으로 넘깁니다.
pub fn open(app: &AppHandle, id: i64) {
    if let Some(win) = app.get_webview_window(EDITOR) {
        focus_with_shot(&win, id);
        return;
    }
    if CREATING.swap(true, Ordering::AcqRel) {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = CreatingReset;
        create_and_show(&handle, id);
    });
}

fn focus_with_shot(win: &WebviewWindow, id: i64) {
    let _ = win.emit(events::EDITOR_OPEN, EditorOpenPayload { id });
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}

fn create_and_show(app: &AppHandle, id: i64) {
    if let Some(win) = app.get_webview_window(EDITOR) {
        focus_with_shot(&win, id);
        return;
    }
    let url = WebviewUrl::App(format!("editor.html?id={id}").into());
    let built = WebviewWindowBuilder::new(app, EDITOR, url)
        .title("Catchup 편집")
        .inner_size(WIDTH, HEIGHT)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .decorations(false)
        .resizable(true)
        .shadow(true)
        .center()
        .visible(false)
        .build();
    match built {
        Ok(win) => {
            let _ = win.show();
            let _ = win.set_focus();
        }
        Err(err) => tracing::error!(%err, id, "failed to create editor window"),
    }
}
