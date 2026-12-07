use tauri::AppHandle;

use crate::window;

/// Esc를 누르면 UI가 호출합니다.
#[tauri::command]
pub fn hide_gallery(app: AppHandle) {
    window::hide(&app);
}

#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}
