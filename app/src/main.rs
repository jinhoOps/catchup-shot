// 릴리스 빌드에서는 콘솔 창을 띄우지 않습니다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod pipeline;
mod popup;
mod settings;
mod settings_window;
mod storage;
mod tray;
mod window;

use tauri::Manager;
use tracing_subscriber::EnvFilter;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    tauri::Builder::default()
        // single-instance는 다른 플러그인보다 먼저 등록해야 합니다.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tracing::info!("second instance launched; opening gallery");
            window::open(app);
        }))
        // TODO(settings worker): settings.json에서 읽어 옵니다.
        .manage(settings::SettingsState::default())
        .manage(window::GalleryState::default())
        .manage(tray::TrayState::default())
        .invoke_handler(tauri::generate_handler![
            commands::list_shots,
            commands::start_drag,
            commands::copy_png,
            commands::reveal,
            commands::hide_gallery,
            commands::open_settings,
            commands::app_version
        ])
        .setup(|app| {
            let handle = app.handle();
            let storage = storage::Storage::open(handle)?;
            let folders = storage::watch_folders(handle, &settings::current(handle))?;
            pipeline::spawn(
                handle.clone(),
                storage.index.clone(),
                storage.thumbs_dir.clone(),
                folders,
            )?;
            app.manage(storage);
            tray::build(handle)?;
            tracing::info!("{} started (tray only)", catchup_core::APP_NAME);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build Catchup")
        .run(|_app, event| {
            // 갤러리 창을 파괴해도 트레이 앱은 계속 살아 있어야 합니다.
            // 트레이의 "종료"는 app.exit(0)으로 code가 Some이라 그대로 종료됩니다.
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit();
            }
        });
}
