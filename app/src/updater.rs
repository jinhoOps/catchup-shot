//! 새 버전 확인·설치(`tauri-plugin-updater`). CLAUDE.md §8에서 허용한 유일한 네트워크 전송입니다.
//!
//! - 앱을 실행할 때마다 잠시 뒤 백그라운드 스레드에서 한 번 확인합니다. 계속 도는 타이머는 두지 않습니다.
//! - 실행할 때 새 버전을 찾으면 **내려받고 서명 확인까지만** 해 둡니다(릴리스 빌드만. 디버그 빌드는 알리기만
//!   합니다). 쓰는 도중에 앱이 갑자기 꺼지지 않도록 설치는 안전한 때에만 합니다.
//!   1. 사용자가 트레이 "종료"를 누를 때: 받아 둔 업데이트가 있으면 설치하고 끝냅니다.
//!   2. 사용자가 자리를 비웠을 때: 보이는 Catchup 창이 없고, 일괄 작업(WebP 변환·정리·OCR 언어 팩)이 없고,
//!      시스템 입력이 [`IDLE_REQUIRED`] 이상 없을 때([`safe_to_install`]).
//!      이 확인 스레드는 **받아 둔 업데이트가 있을 때만** [`IDLE_POLL`] 간격으로 돕니다. 업데이트가 없으면
//!      스레드가 없으므로 대기 시 CPU 0% 규칙(CLAUDE.md §4-2)을 지킵니다.
//! - 트레이 메뉴 "업데이트 설치 (v…)"와 설정의 설치 버튼(사용자가 직접 누름)은 바로 설치합니다.
//!   트레이 메뉴 "업데이트 확인"이나 설정에서 찾은 새 버전은 자동으로 내려받지 않고, 트레이 메뉴에
//!   "업데이트 설치 (v…)"를 넣고 `update:available`을 보냅니다.
//! - 설치: 서명을 확인한 설치 프로그램을 passive 모드로 실행하고 앱이 끝납니다. 설치 프로그램이 끝나면
//!   새 버전이 다시 실행됩니다.
//! - 오프라인, 첫 릴리스 전 404 같은 에러는 로그만 남기고 사용자에게 알리지 않습니다(자동 확인일 때).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Context;
use catchup_core::{UpdateInfoDto, events};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::tray;

/// 시작 직후 트레이·감시 준비와 겹치지 않도록 자동 확인을 조금 미룹니다.
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// `latest.json` 요청 제한 시간.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// 설치 프로그램 내려받기 제한 시간.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// 자리를 비운 것으로 보는 시스템 입력 없음 시간.
const IDLE_REQUIRED: Duration = Duration::from_secs(10 * 60);
/// 받아 둔 업데이트가 있을 때 설치해도 되는지 다시 보는 간격.
const IDLE_POLL: Duration = Duration::from_secs(3 * 60);

/// 돌고 있는 일괄 작업 수(WebP 일괄 변환, 폴더 정리, OCR 언어 팩 설치·삭제).
static RUNNING_JOBS: AtomicUsize = AtomicUsize::new(0);

/// 일괄 작업이 도는 동안 들고 있는 표시. 떨어지면 작업이 끝난 것으로 봅니다.
pub struct JobGuard(());

impl Drop for JobGuard {
    fn drop(&mut self) {
        RUNNING_JOBS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 작업을 시작할 때 부르고, 끝날 때까지 돌려받은 값을 들고 있습니다. 자동 설치를 미루게 합니다.
pub fn job() -> JobGuard {
    RUNNING_JOBS.fetch_add(1, Ordering::SeqCst);
    JobGuard(())
}

/// 자동 설치 여부를 판단하는 데 쓰는 현재 활동 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    /// 보이는 Catchup 창(갤러리·편집·설정·온보딩·팝업) 수.
    pub open_windows: usize,
    /// 돌고 있는 일괄 작업 수.
    pub running_jobs: usize,
    /// 마지막 시스템 입력 이후 시간. 알 수 없으면 `None`.
    pub idle: Option<Duration>,
}

/// 앱이 스스로 꺼져도 되는 때인지. 창이 없고, 일괄 작업이 없고, 입력이 충분히 오래 없어야 합니다.
/// 입력 없음 시간을 모르면 안전하지 않다고 봅니다.
pub fn safe_to_install(activity: &Activity) -> bool {
    activity.open_windows == 0
        && activity.running_jobs == 0
        && activity.idle.is_some_and(|idle| idle >= IDLE_REQUIRED)
}

fn current_activity(app: &AppHandle) -> Activity {
    let open_windows = app
        .webview_windows()
        .values()
        // 숨겨 둔 갤러리 창은 사용 중이 아닙니다. 보이는지 알 수 없으면 사용 중으로 봅니다.
        .filter(|w| w.is_visible().unwrap_or(true))
        .count();
    Activity {
        open_windows,
        running_jobs: RUNNING_JOBS.load(Ordering::SeqCst),
        idle: catchup_platform_win::idle::since_last_input(),
    }
}

/// 내려받아 서명까지 확인한 새 버전.
struct Ready {
    update: Update,
    bytes: Vec<u8>,
}

/// `app.manage()`로 등록하는 업데이트 상태.
#[derive(Default)]
pub struct UpdaterState {
    /// 찾은 새 버전. 설치할 때 다시 확인하지 않고 이것을 씁니다.
    found: Mutex<Option<Update>>,
    /// 미리 내려받아 둔 설치 프로그램. 있을 때만 유휴 확인 스레드가 돕니다.
    ready: Mutex<Option<Ready>>,
    /// 유휴 확인 스레드가 돌고 있는지(하나만 둡니다).
    watching: AtomicBool,
    /// 설치(내려받기) 중. 두 번 누르면 두 번째는 무시합니다.
    installing: AtomicBool,
}

impl UpdaterState {
    fn found(&self) -> MutexGuard<'_, Option<Update>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ready(&self) -> MutexGuard<'_, Option<Ready>> {
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 실행할 때 새 버전을 찾았으면 미리 내려받아 둘지. 디버그 빌드(개발·격리 시험)는 설치된 앱을 덮어쓰지 않게
/// 알리기만 합니다.
const INSTALL_ON_STARTUP: bool = !cfg!(debug_assertions);

/// 시작할 때 부릅니다. 자동 확인이 켜져 있으면 잠시 뒤 백그라운드에서 한 번 확인하고, 새 버전이 있으면
/// 내려받아 서명까지 확인해 둡니다. 설치는 종료할 때나 자리를 비웠을 때 합니다. 확인이 끝나면 스레드도 끝납니다.
pub fn check_on_startup(app: &AppHandle, auto_update_check: bool) {
    if !auto_update_check {
        tracing::debug!("automatic update check is off");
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
            tauri::async_runtime::block_on(check_and_prepare(&app));
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "failed to start the update check thread");
    }
}

async fn check_and_prepare(app: &AppHandle) {
    match check(app).await {
        Ok(Some(info)) if INSTALL_ON_STARTUP => {
            tracing::info!(version = %info.version, "update available; downloading");
            match download_ready(app).await {
                Ok(()) => start_idle_watch(app),
                // 실패하면 트레이 메뉴에 남은 "업데이트 설치"로 다시 시도할 수 있습니다.
                Err(err) => tracing::warn!("update download failed: {err:#}"),
            }
        }
        Ok(Some(info)) => tracing::info!(version = %info.version, "update available"),
        Ok(None) => tracing::info!("no update available"),
        // 오프라인이거나 첫 릴리스 전(404)일 수 있습니다. 알리지 않습니다.
        Err(err) => tracing::info!("update check failed: {err:#}"),
    }
}

/// 찾아 둔 새 버전을 내려받아 서명을 확인하고 보관합니다. 설치는 하지 않습니다.
async fn download_ready(app: &AppHandle) -> anyhow::Result<()> {
    let state = app.state::<UpdaterState>();
    let mut update = state.found().clone().context("찾아 둔 업데이트가 없어요")?;
    update.timeout = Some(DOWNLOAD_TIMEOUT);
    let bytes = update
        .download(
            |_, _| {},
            || tracing::info!("update downloaded and verified"),
        )
        .await
        .context("업데이트를 내려받지 못했어요")?;
    *state.ready() = Some(Ready { update, bytes });
    Ok(())
}

/// 받아 둔 업데이트가 있을 때만 [`IDLE_POLL`] 간격으로 깨어 설치해도 되는지 봅니다. 업데이트가 없으면
/// 스레드를 만들지 않으므로 대기 중 CPU를 쓰지 않습니다. 설치하거나 받아 둔 것이 사라지면 끝납니다.
fn start_idle_watch(app: &AppHandle) {
    let state = app.state::<UpdaterState>();
    if state.watching.swap(true, Ordering::SeqCst) {
        return;
    }
    let worker_app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("catchup-update-idle".into())
        .spawn(move || {
            loop {
                std::thread::sleep(IDLE_POLL);
                let state = worker_app.state::<UpdaterState>();
                if state.ready().is_none() {
                    state.watching.store(false, Ordering::SeqCst);
                    return;
                }
                let activity = current_activity(&worker_app);
                if !safe_to_install(&activity) {
                    continue;
                }
                tracing::info!("user is away; installing the downloaded update");
                // 성공하면 설치 프로그램이 앱을 끝내므로 돌아오지 않습니다.
                if let Err(err) = tauri::async_runtime::block_on(install(&worker_app)) {
                    tracing::warn!("idle update install failed: {err:#}");
                }
                state.watching.store(false, Ordering::SeqCst);
                return;
            }
        });
    if let Err(err) = spawned {
        app.state::<UpdaterState>()
            .watching
            .store(false, Ordering::SeqCst);
        tracing::warn!(%err, "failed to start the update idle thread");
    }
}

/// 트레이 "종료"에서 부릅니다. 받아 둔 업데이트가 있으면 설치하고(앱이 끝남) 없으면 그냥 종료합니다.
pub fn quit(app: &AppHandle) {
    if app.state::<UpdaterState>().ready().is_none() {
        app.exit(0);
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tracing::info!("installing the downloaded update on quit");
        if let Err(err) = install(&app).await {
            tracing::warn!("update install on quit failed: {err:#}");
        }
        // 설치에 실패했거나 이미 설치 중이 아니면 평소처럼 종료합니다.
        app.exit(0);
    });
}

/// 서버에 새 버전이 있는지 확인합니다. 찾으면 기억하고 트레이 메뉴와 UI에 알립니다.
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
    let info = update.as_ref().map(info_of);
    // 받아 둔 것과 다른 버전을 찾았으면 받아 둔 것은 낡았습니다.
    if state.ready().as_ref().is_some_and(|r| {
        update
            .as_ref()
            .is_none_or(|u| u.version != r.update.version)
    }) {
        *state.ready() = None;
    }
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
    // 미리 내려받아 둔 것이 있으면 다시 받지 않고 바로 설치합니다.
    let ready = app.state::<UpdaterState>().ready().take();
    if let Some(ready) = ready {
        tracing::info!(version = %ready.update.version, "installing the downloaded update");
        let result = ready.update.install(&ready.bytes);
        // 여기까지 돌아왔다면 설치에 실패한 것입니다. 다시 시도할 수 있게 돌려놓습니다.
        let err = result.err().map(anyhow::Error::new);
        *app.state::<UpdaterState>().ready() = Some(ready);
        return match err {
            Some(err) => Err(err.context("업데이트를 설치하지 못했어요")),
            None => Ok(()),
        };
    }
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

    const AWAY: Duration = IDLE_REQUIRED;

    fn quiet() -> Activity {
        Activity {
            open_windows: 0,
            running_jobs: 0,
            idle: Some(AWAY),
        }
    }

    #[test]
    fn installs_only_when_away_with_nothing_open_or_running() {
        assert!(safe_to_install(&quiet()));
    }

    #[test]
    fn an_open_window_blocks_the_install() {
        assert!(!safe_to_install(&Activity {
            open_windows: 1,
            ..quiet()
        }));
    }

    #[test]
    fn a_running_job_blocks_the_install() {
        assert!(!safe_to_install(&Activity {
            running_jobs: 1,
            ..quiet()
        }));
    }

    #[test]
    fn recent_input_or_unknown_idle_time_blocks_the_install() {
        assert!(!safe_to_install(&Activity {
            idle: Some(AWAY - Duration::from_secs(1)),
            ..quiet()
        }));
        assert!(!safe_to_install(&Activity {
            idle: None,
            ..quiet()
        }));
    }

    #[test]
    fn job_guard_counts_while_held() {
        let before = RUNNING_JOBS.load(Ordering::SeqCst);
        let guard = job();
        assert_eq!(RUNNING_JOBS.load(Ordering::SeqCst), before + 1);
        drop(guard);
        assert_eq!(RUNNING_JOBS.load(Ordering::SeqCst), before);
    }
}
