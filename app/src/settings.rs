//! 사용자 설정의 런타임 상태. 앱 전역에서 [`current`]로 읽습니다.
//!
//! TODO(settings worker): `%LOCALAPPDATA%\Catchup\settings.json` 읽기/저장(원자적 쓰기),
//! `get_settings` / `set_settings` 커맨드, 감시 폴더 변경 시 파이프라인에 반영.

use std::sync::{PoisonError, RwLock};

use catchup_core::Settings;
use tauri::{AppHandle, Manager};

/// `app.manage()`로 등록하는 설정 상태.
#[derive(Default)]
pub struct SettingsState(pub RwLock<Settings>);

impl SettingsState {
    #[allow(dead_code, reason = "settings worker가 씁니다")]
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
