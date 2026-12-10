//! 새 버전 확인·설치(`tauri-plugin-updater`). CLAUDE.md §8에서 허용한 유일한 네트워크 전송입니다.
//!
//! - 시작할 때 한 번, 백그라운드 스레드에서 확인합니다. 마지막으로 서버와 통신한 시각을
//!   `update-check.json`에 남겨 24시간에 한 번까지만 확인합니다. 계속 도는 타이머는 두지 않습니다.
//! - 새 버전을 찾으면 팝업 없이 트레이 메뉴에 "업데이트 설치 (v…)"를 넣고 `update:available`을 보냅니다.
//! - 설치: 내려받고 서명을 확인(플러그인이 함)한 뒤 NSIS 설치 프로그램을 passive 모드로 실행하고 앱이 끝납니다.
//! - 오프라인, 첫 릴리스 전 404 같은 에러는 로그만 남기고 사용자에게 알리지 않습니다(자동 확인일 때).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Context;
use catchup_core::{UpdateInfoDto, events};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::pipeline::now_ms;
use crate::tray;

/// 자동 확인 간격. 이보다 최근에 서버와 통신했으면 시작할 때 확인하지 않습니다.
const CHECK_INTERVAL_MS: i64 = 24 * 60 * 60 * 1000;
/// 시작 직후 백필·썸네일과 겹치지 않도록 자동 확인을 조금 미룹니다.
const STARTUP_DELAY: Duration = Duration::from_secs(20);
/// `latest.json` 요청 제한 시간.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// 설치 프로그램 내려받기 제한 시간.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// `app.manage()`로 등록하는 업데이트 상태.
pub struct UpdaterState {
    /// 찾은 새 버전. 설치할 때 다시 확인하지 않고 이것을 씁니다.
    found: Mutex<Option<Update>>,
    /// 설치(내려받기) 중. 두 번 누르면 두 번째는 무시합니다.
    installing: AtomicBool,
    /// 마지막 확인 시각을 적는 파일(`update-check.json`).
    stamp_path: PathBuf,
}

impl UpdaterState {
    /// 확인 시각은 `settings.json` 옆의 `update-check.json`에 남깁니다.
    pub fn new(settings_path: &Path) -> Self {
        Self {
            found: Mutex::new(None),
            installing: AtomicBool::new(false),
            stamp_path: settings_path.with_file_name("update-check.json"),
        }
    }

    fn found(&self) -> MutexGuard<'_, Option<Update>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `update-check.json` 내용.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stamp {
    /// 마지막으로 서버에서 답을 받은 시각(unix ms).
    last_check_ms: i64,
}

fn read_stamp(path: &Path) -> Option<i64> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<Stamp>(&bytes)
        .ok()
        .map(|s| s.last_check_ms)
}

fn write_stamp(path: &Path, at_ms: i64) -> anyhow::Result<()> {
    let json = serde_json::to_vec(&Stamp {
        last_check_ms: at_ms,
    })?;
    fs::write(path, json)?;
    Ok(())
}

/// 자동 확인할 때가 됐는지. 기록이 없거나 24시간이 지났으면 `true`.
/// 시계가 뒤로 갔으면(기록이 미래) 다시 확인합니다.
fn check_due(last_check_ms: Option<i64>, now_ms: i64) -> bool {
    match last_check_ms {
        None => true,
        Some(last) => last > now_ms || now_ms.saturating_sub(last) >= CHECK_INTERVAL_MS,
    }
}

/// 시작할 때 부릅니다. 자동 확인이 켜져 있고 24시간이 지났으면 잠시 뒤 백그라운드에서 한 번 확인합니다.
/// 확인이 끝나면 스레드도 끝납니다.
pub fn check_on_startup(app: &AppHandle, auto_update_check: bool) {
    if !auto_update_check {
        tracing::debug!("automatic update check is off");
        return;
    }
    let stamp_path = app.state::<UpdaterState>().stamp_path.clone();
    if !check_due(read_stamp(&stamp_path), now_ms()) {
        tracing::debug!("checked for updates within the last 24h; skipping");
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("catchup-update-check".into())
        .spawn(move || {
            std::thread::sleep(STARTUP_DELAY);
            // 그사이 설정에서 자동 확인을 껐으면 그만둡니다.
            if !crate::settings::current(&app).auto_update_check {
                return;
            }
            match tauri::async_runtime::block_on(check(&app)) {
                Ok(Some(info)) => tracing::info!(version = %info.version, "update available"),
                Ok(None) => tracing::info!("no update available"),
                // 오프라인이거나 첫 릴리스 전(404)일 수 있습니다. 알리지 않습니다.
                Err(err) => tracing::info!("update check failed: {err:#}"),
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "failed to start the update check thread");
    }
}

/// 서버에 새 버전이 있는지 확인합니다. 찾으면 기억하고 트레이 메뉴와 UI에 알립니다.
/// 서버에서 답을 받으면(새 버전이 없어도) 마지막 확인 시각을 남깁니다.
pub async fn check(app: &AppHandle) -> anyhow::Result<Option<UpdateInfoDto>> {
    // `updater_builder()`는 설치 프로그램을 띄우고 `process::exit(0)`하기 전에 `cleanup_before_exit()`를
    // 부르도록(트레이 아이콘을 치움) 이미 설정돼 있습니다.
    let updater = app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        .build()
        .context("업데이트를 확인할 수 없어요")?;
    let update = updater
        .check()
        .await
        .context("업데이트를 확인하지 못했어요")?;

    let state = app.state::<UpdaterState>();
    if let Err(err) = write_stamp(&state.stamp_path, now_ms()) {
        tracing::warn!("cannot record the update check time: {err:#}");
    }
    let info = update.as_ref().map(info_of);
    *state.found() = update;
    match &info {
        Some(info) => {
            tray::show_update(app, &info.version);
            let _ = app.emit(events::UPDATE_AVAILABLE, info.clone());
        }
        None => tray::hide_update(app),
    }
    Ok(info)
}

/// 이미 찾아 둔 새 버전. 네트워크를 쓰지 않습니다.
pub fn pending(app: &AppHandle) -> Option<UpdateInfoDto> {
    app.state::<UpdaterState>().found().as_ref().map(info_of)
}

/// 새 버전을 내려받아 설치합니다. 찾아 둔 것이 없으면 먼저 확인합니다.
///
/// Windows에서는 서명을 확인한 설치 프로그램을 passive 모드로 띄운 뒤 앱이 끝나므로 돌아오지 않습니다.
/// 설치 프로그램이 끝나면 새 버전을 다시 실행합니다.
pub async fn install(app: &AppHandle) -> anyhow::Result<()> {
    let state = app.state::<UpdaterState>();
    if state.installing.swap(true, Ordering::SeqCst) {
        tracing::debug!("update install already in progress");
        return Ok(());
    }
    let result = install_inner(app).await;
    // Windows에서 성공하면 여기까지 오지 않습니다.
    state.installing.store(false, Ordering::SeqCst);
    result
}

async fn install_inner(app: &AppHandle) -> anyhow::Result<()> {
    let found = app.state::<UpdaterState>().found().clone();
    let mut update = match found {
        Some(update) => update,
        None => {
            check(app).await?;
            app.state::<UpdaterState>()
                .found()
                .clone()
                .context("이미 최신 버전이에요")?
        }
    };
    update.timeout = Some(DOWNLOAD_TIMEOUT);
    tracing::info!(version = %update.version, "downloading update");
    update
        .download_and_install(
            |_, _| {},
            || tracing::info!("update downloaded and verified"),
        )
        .await
        .context("업데이트를 설치하지 못했어요")?;
    Ok(())
}

fn info_of(update: &Update) -> UpdateInfoDto {
    UpdateInfoDto {
        version: update.version.clone(),
        notes: update
            .body
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(str::to_owned),
    }
}

/// 트레이 메뉴의 "업데이트 설치"에서 부릅니다. 실패는 로그로만 남깁니다(팝업 없음).
pub fn install_from_tray(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = install(&app).await {
            tracing::warn!("update install failed: {err:#}");
        }
    });
}

/// 트레이 메뉴의 "업데이트 확인"에서 부릅니다. 결과는 메뉴 글자로만 보여 줍니다(팝업 없음).
/// 새 버전이 있으면 [`check`]가 "업데이트 설치 (v…)" 항목을 넣습니다.
pub fn check_from_tray(app: &AppHandle) {
    tray::set_check_state(app, tray::CheckState::Checking);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = match check(&app).await {
            Ok(Some(_)) => tray::CheckState::Idle,
            Ok(None) => tray::CheckState::UpToDate,
            Err(err) => {
                tracing::warn!("update check from tray failed: {err:#}");
                tray::CheckState::Failed
            }
        };
        tray::set_check_state(&app, state);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_is_due_once_a_day() {
        let now = 1_700_000_000_000;
        assert!(check_due(None, now));
        assert!(!check_due(Some(now), now));
        assert!(!check_due(Some(now - CHECK_INTERVAL_MS + 1), now));
        assert!(check_due(Some(now - CHECK_INTERVAL_MS), now));
        // 시계가 뒤로 갔으면 다시 확인합니다.
        assert!(check_due(Some(now + 60_000), now));
    }

    #[test]
    fn stamp_round_trips_and_tolerates_garbage() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("update-check.json");
        assert_eq!(read_stamp(&path), None);
        write_stamp(&path, 42).unwrap();
        assert_eq!(read_stamp(&path), Some(42));
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(json, serde_json::json!({ "lastCheckMs": 42 }));
        fs::write(&path, b"{ nope").unwrap();
        assert_eq!(read_stamp(&path), None);
    }
}
