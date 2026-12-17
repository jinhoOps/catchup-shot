// 릴리스 빌드에서는 콘솔 창을 띄우지 않습니다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard_capture;
mod commands;
mod drag_cache;
mod edited_saves;
mod editor_window;
mod hotkey;
mod logging;
mod ocr_languages;
mod ocr_queue;
mod onboarding_window;
mod organize_queue;
mod organizer;
mod pipeline;
mod popup;
mod scheduler;
mod settings;
mod settings_window;
mod storage;
mod tray;
mod updater;
mod webp_gate;
mod webp_queue;
mod window;

use tauri::Manager;

fn main() {
    logging::init();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting");

    let app = tauri::Builder::default()
        // single-instance는 다른 플러그인보다 먼저 등록해야 합니다.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tracing::info!("second instance launched; opening gallery");
            window::open(app);
        }))
        // 업데이트 확인·설치는 Rust에서만 부릅니다. 프론트엔드에는 플러그인 권한을 주지 않습니다.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(window::GalleryState::default())
        .manage(tray::TrayState::default())
        .manage(ocr_languages::OcrInstallLock::default())
        .invoke_handler(tauri::generate_handler![
            commands::list_shots,
            commands::search,
            commands::start_drag,
            commands::start_drag_many,
            commands::copy_shot_files,
            commands::copy_png,
            commands::copy_original,
            commands::copy_text,
            commands::copy_shot_text,
            commands::reveal,
            commands::trash_shots,
            commands::hide_gallery,
            commands::open_settings,
            commands::open_editor,
            commands::get_shot,
            commands::get_shot_image,
            commands::recognize_shot_text,
            commands::save_edited_image,
            commands::save_edited_image_as,
            commands::copy_edited_image,
            commands::reveal_edited,
            commands::reveal_edited_path,
            commands::open_url,
            commands::get_system_checks,
            commands::open_system_settings,
            commands::get_settings,
            commands::set_settings,
            commands::get_hotkey_errors,
            commands::set_hotkey_suspended,
            commands::get_organize_stats,
            commands::organize_existing_shots,
            commands::convert_existing_webp,
            commands::get_ocr_languages,
            commands::install_ocr_language,
            commands::remove_ocr_language,
            commands::get_watch_folders,
            commands::pick_folder,
            commands::get_launch_at_login,
            commands::set_launch_at_login,
            commands::get_app_version,
            commands::get_webp_stats,
            commands::get_ocr_stats,
            commands::check_update,
            commands::get_pending_update,
            commands::install_update
        ])
        .setup(|app| {
            let handle = app.handle();
            let storage = storage::Storage::open(handle)?;
            // 디버그 빌드에서 CATCHUP_DATA_DIR로 데이터 폴더를 옮겼으면 그 썸네일 폴더 하나만 asset scope에 더합니다.
            #[cfg(debug_assertions)]
            if std::env::var_os("CATCHUP_DATA_DIR").is_some() {
                app.asset_protocol_scope()
                    .allow_directory(&storage.thumbs_dir, false)?;
            }
            // 설정은 파이프라인보다 먼저 읽습니다(감시 폴더, 미니 팝업 여부).
            let settings = settings::load(&storage.settings_path);
            let folders = storage::watch_folders(handle, &settings)?;
            let clipboard_dir = storage::clipboard_folder(handle)?;
            let implicit_folder = storage::implicit_watch_folder(handle, &settings)?;
            let watch_config = settings::watch_config(&settings);
            let power_options = settings::power_options(&settings);
            let gallery_hotkey = settings.gallery_hotkey.clone();
            let paste_latest_hotkey = settings.paste_latest_hotkey.clone();
            let ocr_enabled = settings.ocr_enabled;
            let webp_opt_in = settings.webp_opt_in;
            let webp_original_policy = settings.webp_original_policy;
            let auto_update_check = settings.auto_update_check;
            let clipboard_capture = settings.clipboard_capture;
            let onboarding_done = settings.onboarding_done;
            app.manage(settings::SettingsState::new(settings));
            app.manage(hotkey::start(handle, &gallery_hotkey, &paste_latest_hotkey));
            // 전원 정책은 OCR 워커보다 먼저 정합니다(워커 수가 정책을 따름).
            let scheduler = scheduler::Scheduler::start_with(power_options);
            #[cfg(debug_assertions)]
            ocr_queue::requeue_all_from_env(&storage.index);
            // OCR 워커가 먼저 떠 있어야 파이프라인이 새 스크린샷마다 깨울 수 있습니다.
            let ocr = ocr_queue::spawn(
                handle.clone(),
                storage.index.clone(),
                scheduler.policy(),
                ocr_enabled,
            )?;
            let follower = ocr.clone();
            scheduler.subscribe(Box::new(move |policy| follower.set_policy(policy)));
            // WebP 변환(M5): 끝나지 않은 변환을 파이프라인(백필)보다 먼저 마무리합니다. 휴지통 호출이 COM을
            // 초기화하므로 메인 스레드가 아닌 스레드에서 돌리고 끝날 때까지 기다립니다.
            let gate = std::sync::Arc::new(webp_gate::ConversionGate::default());
            let converter = webp_queue::converter(
                handle,
                storage.index.clone(),
                gate.clone(),
                webp_original_policy,
            );
            let converter = std::thread::Builder::new()
                .name("catchup-webp-recover".into())
                .spawn(move || {
                    converter.recover();
                    converter
                })?
                .join()
                .map_err(|_| anyhow::anyhow!("WebP 복구 스레드가 비정상 종료했습니다"))?;
            let webp = webp_queue::spawn(
                converter,
                webp_queue::Options {
                    enabled: webp_opt_in,
                    ocr_disabled: !ocr_enabled,
                    policy: scheduler.policy(),
                    min_age: webp_queue::min_age_from_env(),
                    pause_between: webp_queue::PAUSE_BETWEEN,
                },
            )?;
            let follower = webp.clone();
            scheduler.subscribe(Box::new(move |policy| follower.set_policy(policy)));
            app.manage(webp);
            app.manage(gate.clone());
            drag_cache::DragCache::new(storage.drag_dir.clone()).clear();
            app.manage(scheduler);
            app.manage(ocr.clone());
            let recent = std::sync::Arc::new(pipeline::RecentIngests::default());
            let organize = organize_queue::spawn(
                handle.clone(),
                storage.index.clone(),
                gate.clone(),
                settings::organize_config(&watch_config, &folders, implicit_folder.as_deref()),
                organize_queue::min_age_from_env(),
            )?;
            app.manage(organize);
            let pipeline = pipeline::spawn(
                handle.clone(),
                ocr,
                storage.index.clone(),
                gate,
                storage.thumbs_dir.clone(),
                recent.clone(),
                folders,
                implicit_folder,
                watch_config,
            )?;
            let clip = clipboard_capture::ClipboardCapture::new(clipboard_dir, recent);
            if clipboard_capture {
                clip.set_enabled(true);
            }
            app.manage(clip);
            app.manage(pipeline);
            app.manage(updater::UpdaterState::default());
            app.manage(edited_saves::EditedSaves::default());
            app.manage(storage);
            tray::build(handle)?;
            if !onboarding_done {
                onboarding_window::open(handle);
            }
            updater::check_on_startup(handle, auto_update_check);
            repoint_autostart();
            tracing::info!("{} started (tray only)", catchup_core::APP_NAME);
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(err) => {
            // setup()이 실패해도 여기로 옵니다(DB를 못 여는 경우 등). 조용히 사라지지 않게 남깁니다.
            tracing::error!("cannot start: {err:#}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| {
        // 갤러리 창을 파괴해도 트레이 앱은 계속 살아 있어야 합니다.
        // 트레이의 "종료"는 app.exit(0)으로 code가 Some이라 그대로 종료됩니다.
        if let tauri::RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        } else if let tauri::RunEvent::Exit = event {
            tracing::info!("exiting");
            if let Some(clip) = app.try_state::<clipboard_capture::ClipboardCapture>() {
                clip.set_enabled(false);
            }
        }
    });
}

/// 로그인 자동 실행이 켜져 있는데 다른 실행 파일(이전 설치 위치, 개발 빌드)을 가리키면
/// 지금 실행 중인 설치본으로 바로잡습니다. 디버그 빌드는 레지스트리를 건드리지 않습니다.
fn repoint_autostart() {
    if cfg!(debug_assertions) {
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => catchup_core::normalize_path(&exe),
        Err(err) => {
            tracing::warn!(%err, "cannot locate the running executable for autostart");
            return;
        }
    };
    match catchup_platform_win::autostart::repoint(&exe) {
        Ok(true) => tracing::info!("autostart now points at this installation"),
        Ok(false) => {}
        Err(err) => tracing::warn!(%err, "cannot check the autostart entry"),
    }
}
