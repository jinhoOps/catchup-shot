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
use catchup_core::{Settings, normalize_path, path_key};
use tauri::{AppHandle, Manager};

use crate::clipboard_capture::ClipboardCapture;
use crate::hotkey::HotkeyManager;
use crate::pipeline::PipelineHandle;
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

/// 설정을 검증·정규화해 저장하고, 상태를 바꾸고, 감시 폴더 변경을 파이프라인에 반영합니다.
/// 저장한 값을 돌려줍니다. 에러 메시지는 그대로 사용자에게 보여 줄 수 있는 한국어입니다.
pub fn update(app: &AppHandle, mut settings: Settings) -> anyhow::Result<Settings> {
    let state = app.state::<SettingsState>();
    let storage = app.state::<Storage>();
    // 동시에 두 번 저장해도 파일과 상태가 어긋나지 않도록 쓰기 잠금을 쥔 채 저장합니다.
    let mut guard = state.0.write().unwrap_or_else(PoisonError::into_inner);
    // 기본 폴더만 쓰던 상태에서 다른 설정을 바꿀 때는 빈 목록(기본 폴더 사용)을 그대로 둡니다.
    settings.watch_folders = if settings.watch_folders.is_empty() && guard.watch_folders.is_empty()
    {
        Vec::new()
    } else {
        normalize_folders(&settings.watch_folders)?
    };

    let old_hotkey = guard.gallery_hotkey.clone();
    let hotkey = app.try_state::<HotkeyManager>();
    let hotkey_changed = hotkey
        .as_ref()
        .is_some_and(|hk| guard.gallery_hotkey != settings.gallery_hotkey || hk.is_suspended());
    if let (Some(hk), true) = (&hotkey, hotkey_changed) {
        settings.gallery_hotkey = hk
            .apply(&settings.gallery_hotkey)
            .map_err(anyhow::Error::msg)?;
    }

    if let Err(err) = save(&storage.settings_path, &settings) {
        if let (Some(hk), true) = (&hotkey, hotkey_changed) {
            hk.rollback(&old_hotkey);
        }
        return Err(err).context("설정을 저장하지 못했어요");
    }

    let folders_changed = guard.watch_folders != settings.watch_folders;
    let saver_changed = guard.battery_saver != settings.battery_saver;
    let webp_changed = guard.webp_opt_in != settings.webp_opt_in;
    let clipboard_changed = guard.clipboard_capture != settings.clipboard_capture;
    *guard = settings.clone();
    // 잠금 안에서 알려야 동시에 저장해도 Scheduler가 마지막 값을 갖습니다.
    if saver_changed && let Some(scheduler) = app.try_state::<Scheduler>() {
        scheduler.set_battery_saver(settings.battery_saver);
    }
    if webp_changed && let Some(webp) = app.try_state::<WebpHandle>() {
        webp.set_enabled(settings.webp_opt_in);
    }
    drop(guard);

    if folders_changed || clipboard_changed {
        let folders = storage::watch_folders(app, &settings)?;
        let implicit = settings
            .clipboard_capture
            .then(|| storage::clipboard_folder(app))
            .transpose()?;
        app.state::<PipelineHandle>().reconfigure(folders, implicit);
    }
    if clipboard_changed && let Some(clip) = app.try_state::<ClipboardCapture>() {
        clip.set_enabled(settings.clipboard_capture);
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

/// `settings.json`을 읽습니다.
///
/// 파일이 없으면 기본값을 씁니다. 읽을 수 없거나 내용이 깨졌으면 경고를 남기고 파일을
/// `settings.json.bad`로 옮겨 둔 뒤 기본값을 씁니다(다음 저장이 덮어쓰지 않게).
pub fn load(path: &Path) -> Settings {
    let parsed = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Settings>(&bytes).map_err(anyhow::Error::from),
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
    anyhow::ensure!(!cleaned.is_empty(), "감시 폴더가 하나는 있어야 해요");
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
        assert_eq!(err.to_string(), "감시 폴더가 하나는 있어야 해요");
        let err = normalize_folders(&[PathBuf::new()]).unwrap_err();
        assert_eq!(err.to_string(), "감시 폴더가 하나는 있어야 해요");
    }

    #[test]
    fn relative_folder_is_rejected() {
        let err = normalize_folders(&[PathBuf::from("shots")]).unwrap_err();
        assert!(err.to_string().contains("올바르지 않아요"));
        // 설정 파일을 읽을 때는 조용히 버립니다.
        assert!(clean_folders(&[PathBuf::from("shots")]).is_empty());
    }
}
