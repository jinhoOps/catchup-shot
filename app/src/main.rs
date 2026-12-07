// 릴리스 빌드에서는 콘솔 창을 띄우지 않습니다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod ocr_queue;
mod pipeline;
mod popup;
mod scheduler;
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
        .manage(window::GalleryState::default())
        .manage(tray::TrayState::default())
        .invoke_handler(tauri::generate_handler![
            commands::list_shots,
            commands::search,
            commands::start_drag,
            commands::copy_png,
            commands::reveal,
            commands::hide_gallery,
            commands::open_settings,
            commands::get_settings,
            commands::set_settings,
            commands::get_watch_folders,
            commands::pick_folder,
            commands::get_launch_at_login,
            commands::set_launch_at_login,
            commands::app_version
        ])
        .setup(|app| {
            let handle = app.handle();
            let storage = storage::Storage::open(handle)?;
            // 설정은 파이프라인보다 먼저 읽습니다(감시 폴더, 미니 팝업 여부).
            let settings = settings::load(&storage.settings_path);
            let folders = storage::watch_folders(handle, &settings)?;
            let battery_saver = settings.battery_saver;
            app.manage(settings::SettingsState::new(settings));
            // 전원 정책은 OCR 워커보다 먼저 정합니다(워커 수가 정책을 따름).
            let scheduler = scheduler::Scheduler::start(battery_saver);
            #[cfg(debug_assertions)]
            ocr_queue::requeue_all_from_env(&storage.index);
            // OCR 워커가 먼저 떠 있어야 파이프라인이 새 스크린샷마다 깨울 수 있습니다.
            let ocr = ocr_queue::spawn(handle.clone(), storage.index.clone(), scheduler.policy())?;
            let follower = ocr.clone();
            scheduler.subscribe(Box::new(move |policy| follower.set_policy(policy)));
            app.manage(scheduler);
            app.manage(ocr.clone());
            let pipeline = pipeline::spawn(
                handle.clone(),
                ocr,
                storage.index.clone(),
                storage.thumbs_dir.clone(),
                folders,
            )?;
            app.manage(pipeline);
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
