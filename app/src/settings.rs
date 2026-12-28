//! 사용자 설정: `%LOCALAPPDATA%\Catchup\settings.json` 읽기/저장과 런타임 상태.
//!
//! 앱 전역에서 [`current`]로 읽고, 설정 창은 [`update`]로 바꿉니다. 감시 폴더가 바뀌면
//! 파이프라인에 알려 새 폴더를 감시·백필하고 뺀 폴더의 색인을 정리합니다.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

use anyhow::Context;
use catchup_core::{PowerOptions, Settings, normalize_path, path_key};
use catchup_platform_win::hotkey::Hotkey;
use tauri::{AppHandle, Manager};

use crate::clipboard_capture::ClipboardCapture;
use crate::hotkey::{HotkeyManager, HotkeySlot};
use crate::ocr_queue::OcrHandle;
use crate::organize_queue::{OrganizeConfig, OrganizeHandle};
use crate::pipeline::{PipelineHandle, WatchConfig};
use crate::scheduler::Scheduler;
use crate::storage::{self, Storage};
use crate::webp_queue::WebpHandle;

/// `app.manage()`로 등록하는 설정 상태.
#[derive(Default)]
pub struct SettingsState(pub RwLock<Settings>);

impl SettingsState {
    pub fn new(settings: Settings) -> Self {
        Self(RwLock::new(settings))
    }
}

/// 지금 설정의 복사본.
pub fn current(app: &AppHandle) -> Settings {
    app.state::<SettingsState>()
        .0
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// 설정에서 파이프라인 감시·정리 설정만 뽑아옵니다.
pub fn watch_config(settings: &Settings) -> WatchConfig {
    WatchConfig {
        watch_subfolders: settings.watch_subfolders || settings.organize_by_date,
        organize_by_date: settings.organize_by_date,
        date_folder_format: settings.date_folder_format.clone(),
    }
}

/// 지연 정리 워커용 설정.
pub fn organize_config(
    config: &WatchConfig,
    folders: &[PathBuf],
    implicit: Option<&Path>,
) -> OrganizeConfig {
    OrganizeConfig {
        enabled: config.organize_by_date,
        user_folders: folders.to_vec(),
        implicit_folder: implicit.map(Path::to_path_buf),
        date_folder_format: config.date_folder_format.clone(),
    }
}

/// 설정에서 OCR 전원 정책 세부 옵션을 뽑아옵니다.
pub fn power_options(settings: &Settings) -> PowerOptions {
    PowerOptions {
        throttle_on_battery: settings.ocr_throttle_on_battery,
        pause_on_battery_saver: settings.ocr_pause_on_battery_saver,
    }
}

fn parse_optional_hotkey(raw: &str) -> anyhow::Result<Option<Hotkey>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(Hotkey::parse(trimmed).map_err(anyhow::Error::msg)?))
    }
}

/// 같은 조합을 두 동작에 지정하지 못하게 합니다.
fn ensure_distinct_hotkeys(settings: &Settings) -> anyhow::Result<()> {
    let mut seen = HashSet::new();
    for slot in HotkeySlot::ALL {
        if let Some(hotkey) = parse_optional_hotkey(slot.of(settings))? {
            anyhow::ensure!(
                seen.insert(hotkey),
                "단축키는 동작마다 서로 다르게 지정해야 해요"
            );
        }
    }
    Ok(())
}

/// 설정을 검증·정규화해 저장하고, 상태를 바꾸고, 각 워커·파이프라인에 반영합니다.
/// 저장한 값을 돌려줍니다. 에러 메시지는 그대로 사용자에게 보여 줄 수 있는 한국어입니다.
pub fn update(app: &AppHandle, mut settings: Settings) -> anyhow::Result<Settings> {
    let state = app.state::<SettingsState>();
    let storage = app.state::<Storage>();
    settings.date_folder_format =
        catchup_core::validate_date_folder_format(&settings.date_folder_format)
            .map_err(anyhow::Error::msg)?;
    if settings.organize_by_date {
        settings.watch_subfolders = true;
    }
    settings.battery_saver =
        settings.ocr_throttle_on_battery || settings.ocr_pause_on_battery_saver;

    ensure_distinct_hotkeys(&settings)?;

    // 동시에 두 번 저장해도 파일과 상태가 어긋나지 않도록 쓰기 잠금을 쥔 채 저장합니다.
    let mut guard = state.0.write().unwrap_or_else(PoisonError::into_inner);
    // 기본 폴더만 쓰던 상태에서 다른 설정을 바꿀 때는 빈 목록(기본 폴더 사용)을 그대로 둡니다.
    settings.watch_folders = if settings.watch_folders.is_empty() && guard.watch_folders.is_empty()
    {
        Vec::new()
    } else {
        normalize_folders(&settings.watch_folders)?
    };

    let hotkeys = app.try_state::<HotkeyManager>();
    // 이번에 새로 등록한 단축키. 뒤에서 실패하면 직전 값으로 되돌립니다.
    let mut applied = Vec::new();
    let roll_back = |applied: &[HotkeySlot]| {
        if let Some(hk) = &hotkeys {
            for slot in applied {
                hk.rollback(*slot, slot.of(&guard));
            }
        }
    };
    if let Some(hk) = &hotkeys {
        let was_suspended = hk.is_suspended();
        for slot in HotkeySlot::ALL {
            if !was_suspended && slot.of(&guard) == slot.of(&settings) {
                continue;
            }
            match hk.apply(slot, slot.of(&settings)) {
                Ok(canon) => {
                    *slot.of_mut(&mut settings) = canon;
                    applied.push(slot);
                }
                Err(err) => {
                    roll_back(&applied);
                    anyhow::bail!("{err}");
                }
            }
        }
    }

    if let Err(err) = save(&storage.settings_path, &settings) {
        roll_back(&applied);
        return Err(err).context("설정을 저장하지 못했어요");
    }

    let power_changed = guard.ocr_throttle_on_battery != settings.ocr_throttle_on_battery
        || guard.ocr_pause_on_battery_saver != settings.ocr_pause_on_battery_saver
        || guard.battery_saver != settings.battery_saver;
    let ocr_enabled_changed = guard.ocr_enabled != settings.ocr_enabled;
    let webp_changed = guard.webp_opt_in != settings.webp_opt_in;
    let pipeline_changed = guard.watch_folders != settings.watch_folders
        || guard.clipboard_capture != settings.clipboard_capture
        || guard.watch_subfolders != settings.watch_subfolders
        || guard.organize_by_date != settings.organize_by_date
        || guard.date_folder_format != settings.date_folder_format;
    let clipboard_changed = guard.clipboard_capture != settings.clipboard_capture;
    let popup_changed = guard.mini_popup != settings.mini_popup
        || guard.mini_popup_thumbnail != settings.mini_popup_thumbnail;
    let tray_icon_changed = guard.show_tray_icon != settings.show_tray_icon;
    *guard = settings.clone();

    // 잠금 안에서 알려야 동시에 저장해도 워커들이 마지막 값을 갖습니다.
    if power_changed && let Some(scheduler) = app.try_state::<Scheduler>() {
        scheduler.set_options(power_options(&settings));
    }
    if ocr_enabled_changed && let Some(ocr) = app.try_state::<OcrHandle>() {
        ocr.set_enabled(settings.ocr_enabled);
    }
    if webp_changed && let Some(webp) = app.try_state::<WebpHandle>() {
        webp.set_enabled(settings.webp_opt_in);
    }
    if ocr_enabled_changed && let Some(webp) = app.try_state::<WebpHandle>() {
        webp.set_ocr_enabled(settings.ocr_enabled);
    }
    drop(guard);

    if pipeline_changed {
        let folders = storage::watch_folders(app, &settings)?;
        let implicit = storage::implicit_watch_folder(app, &settings)?;
        let config = watch_config(&settings);
        if let Some(organize) = app.try_state::<OrganizeHandle>() {
            organize.set_config(organize_config(&config, &folders, implicit.as_deref()));
        }
        app.state::<PipelineHandle>()
            .reconfigure(folders, implicit, config);
    }
    if clipboard_changed && let Some(clip) = app.try_state::<ClipboardCapture>() {
        clip.set_enabled(settings.clipboard_capture);
    }
    if popup_changed {
        crate::popup::close_if_open(app);
    }
    if tray_icon_changed {
        crate::tray::set_visible(app, settings.show_tray_icon);
    }
    Ok(settings)
}

/// 첫 실행 온보딩을 닫았거나 마쳤을 때 `onboarding_done = true`를 저장합니다.
pub fn mark_onboarding_done(app: &AppHandle) {
    let state = app.state::<SettingsState>();
    let storage = app.state::<Storage>();
    let mut guard = state.0.write().unwrap_or_else(PoisonError::into_inner);
    if guard.onboarding_done {
        return;
    }
    guard.onboarding_done = true;
    if let Err(err) = save(&storage.settings_path, &guard) {
        tracing::warn!("cannot persist onboarding_done: {err:#}");
    }
}

fn decode_settings_bytes(bytes: &[u8]) -> anyhow::Result<Settings> {
    let val: serde_json::Value = serde_json::from_slice(bytes)?;
    let mut settings: Settings = serde_json::from_value(val.clone())?;
    let is_legacy_battery = val.get("batterySaver") == Some(&serde_json::Value::Bool(false))
        && val.get("ocrThrottleOnBattery").is_none()
        && val.get("ocrPauseOnBatterySaver").is_none();
    if is_legacy_battery {
        settings.ocr_throttle_on_battery = false;
        settings.ocr_pause_on_battery_saver = false;
    }
    // 영역 캡처가 생기기 전에 저장한 설정이면, 사용자가 이미 다른 동작에 쓰는 조합을 기본값이 빼앗지 않게 비웁니다.
    if val.get("captureHotkey").is_none() && ensure_distinct_hotkeys(&settings).is_err() {
        settings.capture_hotkey.clear();
    }
    Ok(settings)
}

/// `settings.json`을 읽습니다.
///
/// 파일이 없으면 기본값을 씁니다. 읽을 수 없거나 내용이 깨졌으면 경고를 남기고 파일을
/// `settings.json.bad`로 옮겨 둔 뒤 기본값을 씁니다(다음 저장이 덮어쓰지 않게).
pub fn load(path: &Path) -> Settings {
    let parsed = match fs::read(path) {
        Ok(bytes) => decode_settings_bytes(&bytes),
        Err(err) if err.kind() == ErrorKind::NotFound => return Settings::default(),
        Err(err) => Err(err.into()),
    };
    match parsed {
        Ok(settings) => settings,
        Err(err) => {
            tracing::warn!("settings.json is unreadable, using defaults: {err:#}");
            let bad = sibling(path, ".bad");
            if let Err(err) = fs::rename(path, &bad) {
                tracing::warn!(%err, "cannot move the broken settings file aside");
            }
            Settings::default()
        }
    }
}

/// `settings.json`을 원자적으로 저장합니다: `.tmp`에 쓰고 fsync한 뒤 rename합니다.
pub fn save(path: &Path, settings: &Settings) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = sibling(path, ".tmp");
    let json = serde_json::to_vec_pretty(settings)?;
    let written = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()
    })();
    if let Err(err) = written.and_then(|()| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

/// `settings.json` → `settings.json{suffix}`.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// 설정 창에서 받은 감시 폴더를 정규화합니다.
///
/// 빈 항목은 버리고, 절대 경로가 아니면 에러, 정규화 후 대소문자를 무시하고 중복을 뺍니다(처음 것 유지).
/// 남는 폴더가 없으면 에러입니다.
pub fn normalize_folders(folders: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {
    for folder in folders {
        if !folder.as_os_str().is_empty() && !folder.is_absolute() {
            anyhow::bail!("폴더 경로가 올바르지 않아요: {}", folder.display());
        }
    }
    let cleaned = clean_folders(folders);
    anyhow::ensure!(!cleaned.is_empty(), "폴더가 하나는 있어야 해요");
    Ok(cleaned)
}

/// 감시 폴더 목록을 너그럽게 정리합니다: 빈 항목과 상대 경로는 버리고, 정규화하고, 중복을 뺍니다.
/// 손으로 고친 `settings.json`도 받아들이기 위해 에러를 내지 않습니다.
pub fn clean_folders(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    folders
        .iter()
        .filter(|f| f.is_absolute())
        // components로 다시 모으면 끝의 구분자와 `.`이 빠집니다(`C:\a\` → `C:\a`).
        .map(|f| normalize_path(&f.components().collect::<PathBuf>()))
        .filter(|f| seen.insert(path_key(f)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abs(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    #[test]
    fn missing_file_gives_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(load(&tmp.path().join("settings.json")), Settings::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nested").join("settings.json");
        let settings = Settings {
            watch_folders: vec![abs("shots")],
            mini_popup: false,
            webp_opt_in: true,
            battery_saver: false,
            ..Settings::default()
        };
        save(&path, &settings).unwrap();
        assert_eq!(load(&path), settings);
        assert!(!sibling(&path, ".tmp").exists());

        // 덮어쓰기도 됩니다.
        let again = Settings::default();
        save(&path, &again).unwrap();
        assert_eq!(load(&path), again);

        // 파일은 camelCase JSON입니다(types.ts와 같음).
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(json.get("miniPopup").is_some());
    }

    #[test]
    fn corrupt_file_is_moved_aside_and_defaults_are_used() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        fs::write(&path, b"{ not json").unwrap();

        assert_eq!(load(&path), Settings::default());
        assert!(!path.exists());
        assert_eq!(
            fs::read(sibling(&path, ".bad")).unwrap(),
            b"{ not json".to_vec()
        );

        // 다음 저장은 정상 파일을 만듭니다.
        save(&path, &Settings::default()).unwrap();
        assert_eq!(load(&path), Settings::default());
    }

    #[test]
    fn wrong_types_count_as_corrupt() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        fs::write(&path, br#"{"miniPopup": "yes"}"#).unwrap();
        assert_eq!(load(&path), Settings::default());
        assert!(sibling(&path, ".bad").exists());
    }

    #[test]
    fn folders_are_normalized_and_deduplicated_ignoring_case() {
        let a = abs("Shots");
        let a_upper = abs("SHOTS");
        let mut a_slash = a.clone().into_os_string();
        a_slash.push(std::path::MAIN_SEPARATOR_STR);
        let b = abs("other");
        let out = normalize_folders(&[
            a.clone(),
            PathBuf::new(),
            a_upper,
            PathBuf::from(a_slash),
            b.clone(),
        ])
        .unwrap();
        assert_eq!(out, vec![normalize_path(&a), normalize_path(&b)]);
    }

    #[test]
    fn at_least_one_folder_is_required() {
        let err = normalize_folders(&[]).unwrap_err();
        assert_eq!(err.to_string(), "폴더가 하나는 있어야 해요");
        let err = normalize_folders(&[PathBuf::new()]).unwrap_err();
        assert_eq!(err.to_string(), "폴더가 하나는 있어야 해요");
    }

    #[test]
    fn relative_folder_is_rejected() {
        let err = normalize_folders(&[PathBuf::from("shots")]).unwrap_err();
        assert!(err.to_string().contains("올바르지 않아요"));
        // 설정 파일을 읽을 때는 조용히 버립니다.
        assert!(clean_folders(&[PathBuf::from("shots")]).is_empty());
    }

    #[test]
    fn legacy_battery_saver_false_migrates_split_power_flags() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        fs::write(&path, br#"{"batterySaver": false}"#).unwrap();
        let loaded = load(&path);
        assert!(!loaded.battery_saver);
        assert!(!loaded.ocr_throttle_on_battery);
        assert!(!loaded.ocr_pause_on_battery_saver);
    }

    #[test]
    fn new_capture_hotkey_yields_to_an_existing_combo() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        fs::write(&path, br#"{"galleryHotkey": "alt+shift+s"}"#).unwrap();
        assert_eq!(load(&path).capture_hotkey, "");

        fs::write(&path, br#"{"galleryHotkey": "Alt+Shift+A"}"#).unwrap();
        assert_eq!(load(&path).capture_hotkey, "Alt+Shift+S");
    }

    #[test]
    fn duplicate_hotkeys_are_rejected_but_empty_ones_are_not() {
        let mut settings = Settings {
            paste_latest_hotkey: String::new(),
            capture_hotkey: String::new(),
            ..Settings::default()
        };
        assert!(ensure_distinct_hotkeys(&settings).is_ok());
        settings.capture_hotkey = "shift+alt+a".into();
        assert!(ensure_distinct_hotkeys(&settings).is_err());
    }
}
