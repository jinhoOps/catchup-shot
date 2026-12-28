//! 트레이 아이콘: 메뉴, 좌클릭, 상태 아이콘(DESIGN.md §9, §5 "익음").
//!
//! - 대기 "빈 접시": 흰 접시 + rim. 작업 표시줄이 밝으면 접시에 Soil 윤곽을 두른 `-light` 벌을 씁니다.
//! - 새 스크린샷 "접시에 올라옴": 접시에 토마토가 올라오고, 고리 한 줄이 600ms 동안 한 번 퍼집니다
//!   (100ms × 6프레임). 밝은 작업 표시줄용 벌이 따로 있습니다.
//!   30초 뒤 또는 [`acknowledge`]하면 대기(또는 읽는 중)로 돌아갑니다. 반복해서 깜빡이지 않습니다.
//! - 글자 읽는 중: 대기 모양 + 안쪽 고리에 Tomato 진행률 호(10% 단위로 미리 그린 11장). OCR 회차에 남은
//!   스크린샷이 [`READING_MIN`]장 이상일 때 나타나 회차가 끝날 때까지 유지합니다. 새 스크린샷 한 장마다
//!   깜빡이지 않게 하려는 것입니다. 새 스크린샷 상태가 우선이고, 그 상태가 끝나면 읽는 중으로 돌아옵니다.
//! - 쉬는 중: 대기 모양의 바깥 원을 점선으로, 전체를 50% 투명하게. 전원 정책이 Paused인데 읽을 스크린샷이
//!   남았을 때(OCR 대기열이 [`resting`]으로 알림) 보입니다. 새 스크린샷 상태가 우선입니다.
//!
//! 아이콘 PNG는 `tools/make_icons.py`가 만들고 `include_bytes!`로 넣습니다.
//! 아이콘을 바꾸는 일은 모두 메인 스레드에서, 세대(generation)가 그대로일 때만 합니다.
//! 그래서 늦게 도착한 프레임이 더 새로운 상태를 덮어쓰지 않습니다.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use catchup_core::IndexProgress;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::window;

// --- 트레이 문자열 (툴팁·메뉴는 여기에만 둡니다) -----------------------------------------
const TOOLTIP_IDLE: &str = "Catchup";
const MENU_OPEN: &str = "갤러리 열기";
const MENU_SETTINGS: &str = "설정…";
const MENU_CHECK: &str = "업데이트 확인";
const MENU_CHECKING: &str = "업데이트 확인 중…";
const MENU_CHECK_FAILED: &str = "업데이트 확인 실패 · 다시 시도";
const MENU_QUIT: &str = "종료";

const MENU_INSTALLING: &str = "업데이트 설치 중…";
const MENU_INSTALL_FAILED: &str = "업데이트 설치 실패 · 다시 시도";

const UPDATE_ID: &str = "update";
/// "최신 버전이에요"·"확인 실패" 글자와 "설치 실패" 툴팁을 보여 주는 시간.
const UPDATE_RESULT_HOLD: Duration = Duration::from_secs(60);

/// 새 버전을 찾았을 때의 글자.
fn menu_update(version: &str) -> String {
    format!("업데이트 설치 (v{version})")
}

/// 새 버전이 없을 때 잠시 보이는 글자.
fn menu_up_to_date(version: &str) -> String {
    format!("최신 버전이에요 (v{version})")
}

/// 내려받는 중 글자. 전체 크기를 모르면 퍼센트를 뺍니다.
fn menu_downloading(percent: Option<u8>) -> String {
    match percent {
        Some(percent) => format!("업데이트 내려받는 중 {percent}%"),
        None => "업데이트 내려받는 중…".to_owned(),
    }
}

/// 새 스크린샷 상태의 툴팁. `count`는 마지막 [`acknowledge`] 뒤로 쌓인 수입니다.
fn tooltip_new(count: u32) -> String {
    format!("{TOOLTIP_IDLE} — 새 스크린샷 {count}개")
}
/// 글자 읽는 중 툴팁.
fn tooltip_reading(progress: IndexProgress) -> String {
    format!(
        "{TOOLTIP_IDLE} — 글자 읽는 중 {}/{}",
        progress.done, progress.total
    )
}
/// 쉬는 중 툴팁(전원 정책 때문에 글자 읽기를 멈춤).
fn tooltip_resting() -> String {
    format!("{TOOLTIP_IDLE} — 쉬는 중")
}

pub const TRAY_ID: &str = "main";

/// 퍼짐 모션의 프레임 간격. 6프레임 × 100ms = 600ms.
const PULSE_FRAME: Duration = Duration::from_millis(100);
/// 새 스크린샷 상태를 유지하는 시간(알림 시점부터).
const NEW_HOLD: Duration = Duration::from_secs(30);
/// 읽는 중 아이콘을 띄우기 시작하는 남은 장 수. 이보다 적으면(예: 새 스크린샷 한 장) 띄우지 않습니다.
const READING_MIN: u32 = 5;

// --- 아이콘 PNG ------------------------------------------------------------------------
/// 준비된 픽셀 크기. 트레이는 어느 배율에서든 논리 16px로 보입니다.
const SIZES: [u32; 4] = [16, 20, 24, 32];

type PngSet = [&'static [u8]; SIZES.len()];

macro_rules! tray_pngs {
    ($name:expr) => {
        [
            include_bytes!(concat!("../icons/tray/", $name, "-16.png")).as_slice(),
            include_bytes!(concat!("../icons/tray/", $name, "-20.png")).as_slice(),
            include_bytes!(concat!("../icons/tray/", $name, "-24.png")).as_slice(),
            include_bytes!(concat!("../icons/tray/", $name, "-32.png")).as_slice(),
        ]
    };
}

static IDLE_DARK: PngSet = tray_pngs!("idle-dark");
static IDLE_LIGHT: PngSet = tray_pngs!("idle-light");
static NEW_DARK: PngSet = tray_pngs!("new");
static NEW_LIGHT: PngSet = tray_pngs!("new-light");
static PULSE_DARK: [PngSet; 6] = [
    tray_pngs!("new-pulse-1"),
    tray_pngs!("new-pulse-2"),
    tray_pngs!("new-pulse-3"),
    tray_pngs!("new-pulse-4"),
    tray_pngs!("new-pulse-5"),
    tray_pngs!("new-pulse-6"),
];
static PULSE_LIGHT: [PngSet; 6] = [
    tray_pngs!("new-light-pulse-1"),
    tray_pngs!("new-light-pulse-2"),
    tray_pngs!("new-light-pulse-3"),
    tray_pngs!("new-light-pulse-4"),
    tray_pngs!("new-light-pulse-5"),
    tray_pngs!("new-light-pulse-6"),
];
const PULSE_LEN: usize = PULSE_DARK.len();

macro_rules! reading_pngs {
    ($theme:literal) => {
        [
            tray_pngs!(concat!("reading-", $theme, "-0")),
            tray_pngs!(concat!("reading-", $theme, "-10")),
            tray_pngs!(concat!("reading-", $theme, "-20")),
            tray_pngs!(concat!("reading-", $theme, "-30")),
            tray_pngs!(concat!("reading-", $theme, "-40")),
            tray_pngs!(concat!("reading-", $theme, "-50")),
            tray_pngs!(concat!("reading-", $theme, "-60")),
            tray_pngs!(concat!("reading-", $theme, "-70")),
            tray_pngs!(concat!("reading-", $theme, "-80")),
            tray_pngs!(concat!("reading-", $theme, "-90")),
            tray_pngs!(concat!("reading-", $theme, "-100")),
        ]
    };
}

/// 읽는 중 진행률 고리. 0%, 10%, …, 100% 11단계.
static READING_DARK: [PngSet; 11] = reading_pngs!("dark");
static READING_LIGHT: [PngSet; 11] = reading_pngs!("light");
const READING_STEPS: usize = READING_DARK.len();
static RESTING_DARK: PngSet = tray_pngs!("resting-dark");
static RESTING_LIGHT: PngSet = tray_pngs!("resting-light");

/// 트레이 아이콘 모양.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Idle,
    New,
    /// 퍼짐 모션의 프레임 번호(0부터).
    Pulse(usize),
    /// 글자 읽는 중. 진행률 단계(0 = 0%, 10 = 100%).
    Reading(usize),
    /// 쉬는 중(전원 정책 Paused + 남은 OCR).
    Resting,
}

/// 진행률을 10% 단위 단계로 내림합니다(0..=10).
fn reading_step(progress: IndexProgress) -> usize {
    if progress.total == 0 {
        return 0;
    }
    let step = u64::from(progress.done.min(progress.total)) * 10 / u64::from(progress.total);
    usize::try_from(step).unwrap_or(0).min(READING_STEPS - 1)
}

/// 화면 배율(1.0 = 100%)에 맞는 [`SIZES`] 위치. 16 @100%, 20 @125%, 24 @150%, 32 @175% 이상.
/// 중간 배율은 가까운 쪽을 고르고, 175%처럼 딱 중간이면 큰 쪽을 골라 줄여서 보이게 합니다.
fn size_index(scale: f64) -> usize {
    if !scale.is_finite() || scale < 1.125 {
        0
    } else if scale < 1.375 {
        1
    } else if scale < 1.75 {
        2
    } else {
        3
    }
}

fn png(look: Look, taskbar_light: bool, size: usize) -> &'static [u8] {
    let (idle, new, pulse, reading, resting) = if taskbar_light {
        (
            &IDLE_LIGHT,
            &NEW_LIGHT,
            &PULSE_LIGHT,
            &READING_LIGHT,
            &RESTING_LIGHT,
        )
    } else {
        (
            &IDLE_DARK,
            &NEW_DARK,
            &PULSE_DARK,
            &READING_DARK,
            &RESTING_DARK,
        )
    };
    let set = match look {
        Look::Idle => idle,
        Look::New => new,
        Look::Pulse(frame) => &pulse[frame.min(PULSE_LEN - 1)],
        Look::Reading(step) => &reading[step.min(READING_STEPS - 1)],
        Look::Resting => resting,
    };
    set[size.min(SIZES.len() - 1)]
}

/// 지금 화면 배율과 작업 표시줄 테마에 맞는 아이콘을 만듭니다. 테마는 부를 때마다 새로 읽습니다.
// TODO(M6): 배율·테마가 바뀌면 다음 상태 전환 때 반영됩니다. 즉시 반영하려면 WM_SETTINGCHANGE 구독이 필요합니다.
fn icon(app: &AppHandle, look: Look) -> tauri::Result<Image<'static>> {
    let scale = match app.primary_monitor() {
        Ok(Some(monitor)) => monitor.scale_factor(),
        _ => 1.0,
    };
    let light = catchup_platform_win::theme::taskbar_is_light();
    Image::from_bytes(png(look, light, size_index(scale)))
}

/// 알림 뒤에 바꿀 모양과, 그 직전에 기다릴 시간. 첫 프레임(`Pulse(0)`)은 [`notify_new`]가 바로 그립니다.
/// 마지막 `Idle`은 "새 스크린샷 상태 끝"을 뜻하고, 실제로는 [`Model::rest`] 모양(대기, 읽는 중 또는 쉬는 중)을
/// 그립니다.
fn new_timeline() -> Vec<(Duration, Look)> {
    let pulse = PULSE_FRAME * PULSE_LEN as u32;
    (1..PULSE_LEN)
        .map(|frame| (PULSE_FRAME, Look::Pulse(frame)))
        .chain([
            (PULSE_FRAME, Look::New),
            (NEW_HOLD.saturating_sub(pulse), Look::Idle),
        ])
        .collect()
}

/// 알림 대상 새 장 id를 기억하는 최대 개수.
const MAX_TRACKED_NEW: usize = 200;

// --- 상태 ------------------------------------------------------------------------------
/// 지금 그릴 변경: (세대, 바뀐 아이콘(그대로면 `None`), 툴팁).
type Change = (u64, Option<Look>, String);

/// 트레이 상태의 순수 부분. Tauri 없이 테스트합니다.
#[derive(Debug, Default)]
struct Model {
    /// 상태가 바뀔 때마다 올립니다. 예약된 프레임·되돌리기는 자기 세대가 그대로일 때만 그립니다.
    generation: u64,
    /// 마지막 acknowledge 뒤로 쌓인 새 스크린샷 수.
    pending: u32,
    /// 알림 대상인 새 장의 id(마지막 acknowledge 뒤). 이 장을 쓰면 알림에서 빠지고, 다 빠지면 확인으로 칩니다.
    new_ids: Vec<i64>,
    /// 새 스크린샷 상태(모션 + 30초 유지) 중인지. 이동안은 읽는 중 표시를 그리지 않습니다.
    new_active: bool,
    /// 트레이에 보여 줄 OCR 진행률. 회차가 충분히 클 때만 채웁니다.
    reading: Option<IndexProgress>,
    /// 마지막으로 받은 OCR 진행률(문턱과 상관없이). 새로 만든 갤러리 창이 바로 보여 줍니다.
    last_progress: Option<IndexProgress>,
    /// 전원 정책 때문에 멈췄고 읽을 스크린샷이 남았는지.
    resting: bool,
    /// 업데이트를 내려받거나 설치하는 동안(실패하면 잠시) 보여 줄 툴팁. 아이콘은 바꾸지 않습니다.
    update: Option<String>,
}

impl Model {
    /// 새 스크린샷 알림. 새 세대와 누적 수를 돌려줍니다.
    fn notify(&mut self, added: u32) -> (u64, u32) {
        self.pending = self.pending.saturating_add(added);
        self.new_active = true;
        self.generation += 1;
        (self.generation, self.pending)
    }

    /// 새 장 하나를 알립니다. [`Model::notify`]와 같되 알림 대상 id를 기억합니다.
    fn notify_shot(&mut self, id: i64) -> (u64, u32) {
        if self.new_ids.len() >= MAX_TRACKED_NEW {
            self.new_ids.remove(0);
        }
        self.new_ids.push(id);
        self.notify(1)
    }

    /// 장 `id`를 썼습니다. 알림 대상인 새 장을 다 쓴 경우에만 확인으로 치고 새 세대를 돌려줍니다.
    fn used(&mut self, id: i64) -> Option<u64> {
        let before = self.new_ids.len();
        self.new_ids.retain(|&n| n != id);
        if self.new_ids.len() == before || !self.new_ids.is_empty() {
            return None;
        }
        Some(self.acknowledge())
    }

    /// 사용자가 확인함. 수를 비우고 새 세대를 돌려줍니다.
    fn acknowledge(&mut self) -> u64 {
        self.pending = 0;
        self.new_ids.clear();
        self.new_active = false;
        self.generation += 1;
        self.generation
    }

    /// 새 스크린샷 상태가 30초를 다 채웠습니다. 아직 그 세대면 돌아갈 모양을 돌려줍니다.
    fn finish_new(&mut self, generation: u64) -> Option<(Look, String)> {
        if !self.is_current(generation) {
            return None;
        }
        self.new_active = false;
        Some(self.rest())
    }

    /// 새 스크린샷 상태가 아닐 때의 모양과 툴팁. 툴팁은 업데이트 진행이 먼저입니다.
    fn rest(&self) -> (Look, String) {
        let (look, tooltip) = self.rest_without_update();
        (look, self.update.clone().unwrap_or(tooltip))
    }

    /// 쉬는 중 > 읽는 중 > 대기 순입니다.
    fn rest_without_update(&self) -> (Look, String) {
        if self.resting {
            return (Look::Resting, tooltip_resting());
        }
        match self.reading {
            Some(p) => (Look::Reading(reading_step(p)), tooltip_reading(p)),
            None => (Look::Idle, TOOLTIP_IDLE.to_owned()),
        }
    }

    /// OCR 진행률을 반영합니다. 지금 그려야 하면 (세대, 바뀐 아이콘, 툴팁)을 돌려줍니다.
    /// 아이콘이 그대로면 `None`이라 툴팁만 바꿉니다.
    fn set_reading(&mut self, progress: IndexProgress) -> Option<Change> {
        self.last_progress = Some(progress).filter(|p| p.done < p.total);
        let before = self.rest();
        let remaining = progress.total.saturating_sub(progress.done);
        self.reading = if remaining == 0 {
            None
        } else if self.reading.is_some() || remaining >= READING_MIN {
            Some(progress)
        } else {
            None
        };
        self.change_from(before)
    }

    /// "쉬는 중"을 반영합니다. 반환값은 [`Model::set_reading`]과 같습니다.
    fn set_resting(&mut self, resting: bool) -> Option<Change> {
        let before = self.rest();
        self.resting = resting;
        self.change_from(before)
    }

    /// 업데이트 툴팁을 반영합니다. 반환값은 [`Model::set_reading`]과 같습니다.
    fn set_update(&mut self, tooltip: Option<String>) -> Option<Change> {
        let before = self.rest();
        self.update = tooltip;
        self.change_from(before)
    }

    /// 쉬는 모양이 `before`에서 바뀌었고 새 스크린샷 상태가 아니면 그릴 것을 돌려줍니다.
    fn change_from(&self, before: (Look, String)) -> Option<Change> {
        let (look, tooltip) = self.rest();
        if self.new_active || (look, &tooltip) == (before.0, &before.1) {
            return None;
        }
        Some((self.generation, (look != before.0).then_some(look), tooltip))
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

/// 트레이 상태. `main.rs`에서 `manage`합니다.
#[derive(Default)]
pub struct TrayState {
    model: Mutex<Model>,
    /// 세대가 바뀌면 깨워서, 밀려난 타이머 스레드가 바로 끝나게 합니다.
    changed: Condvar,
}

impl TrayState {
    fn lock(&self) -> MutexGuard<'_, Model> {
        self.model.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `generation`이 그대로인 동안 최대 `timeout`만큼 기다립니다. 다 기다렸으면 `true`,
    /// 그사이 새 알림이나 확인으로 밀려났으면 `false`.
    fn wait_while_current(&self, generation: u64, timeout: Duration) -> bool {
        let guard = self.lock();
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, timeout, |m| m.is_current(generation))
            .unwrap_or_else(PoisonError::into_inner);
        guard.is_current(generation)
    }
}

// --- 공개 API --------------------------------------------------------------------------
/// 새 스크린샷(`id`)을 알립니다. 아이콘을 "새 스크린샷"으로 바꾸고 고리 퍼짐을 한 번 보여 준 뒤,
/// 30초가 지나면 대기로 돌아갑니다. 그사이 또 알리면 모션과 30초를 처음부터 다시 셉니다.
pub fn notify_new(app: &AppHandle, id: i64) {
    let state = app.state::<TrayState>();
    let (generation, pending) = state.lock().notify_shot(id);
    state.changed.notify_all();

    paint(
        app,
        generation,
        Some(Look::Pulse(0)),
        Some(tooltip_new(pending)),
    );

    let handle = app.clone();
    let spawned = thread::Builder::new()
        .name("tray-pulse".into())
        .spawn(move || {
            let state = handle.state::<TrayState>();
            for (wait, look) in new_timeline() {
                if !state.wait_while_current(generation, wait) {
                    return; // 더 새로운 알림이나 확인이 이어받음
                }
                if look == Look::Idle {
                    // 새 스크린샷 상태 끝: 대기 또는 읽는 중으로 돌아갑니다.
                    if let Some((rest, tooltip)) = state.lock().finish_new(generation) {
                        paint(&handle, generation, Some(rest), Some(tooltip));
                    }
                } else {
                    paint(&handle, generation, Some(look), None);
                }
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "failed to start tray pulse timer");
        paint(app, generation, Some(Look::New), None);
    }
}

/// 사용자가 새 스크린샷을 봤습니다. 바로 대기(또는 읽는 중) 아이콘으로 돌리고 누적 수를 비웁니다.
pub fn acknowledge(app: &AppHandle) {
    let state = app.state::<TrayState>();
    let (generation, (look, tooltip)) = {
        let mut model = state.lock();
        (model.acknowledge(), model.rest())
    };
    state.changed.notify_all();
    paint(app, generation, Some(look), Some(tooltip));
}

/// 장 `id`를 썼습니다(끌기·복사 등). 알림 대상인 새 장을 모두 썼을 때만 알림을 확인으로 처리합니다.
/// 오래된 장을 써도 아직 안 본 새 장의 알림은 그대로 둡니다.
pub fn used(app: &AppHandle, id: i64) {
    let state = app.state::<TrayState>();
    let (generation, (look, tooltip)) = {
        let mut model = state.lock();
        let Some(generation) = model.used(id) else {
            return;
        };
        (generation, model.rest())
    };
    state.changed.notify_all();
    paint(app, generation, Some(look), Some(tooltip));
}

/// 마지막으로 알린 OCR 진행률. 읽는 중이 아니면 `None`.
pub fn last_progress(app: &AppHandle) -> Option<IndexProgress> {
    app.try_state::<TrayState>()?.lock().last_progress
}

/// OCR 진행률(`index:progress`)을 트레이에 반영합니다. 새 스크린샷 상태 중이면 기억만 해 두고,
/// 그 상태가 끝날 때 반영합니다. 아이콘은 10% 단계가 바뀔 때만 바꿉니다.
pub fn reading(app: &AppHandle, progress: IndexProgress) {
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };
    let change = state.lock().set_reading(progress);
    if let Some((generation, look, tooltip)) = change {
        paint(app, generation, look, Some(tooltip));
    }
}

/// 전원 정책 때문에 글자 읽기를 멈췄고 남은 스크린샷이 있는지 반영합니다("쉬는 중").
/// 새 스크린샷 상태 중이면 기억만 해 두고, 그 상태가 끝날 때 반영합니다.
pub fn resting(app: &AppHandle, resting: bool) {
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };
    let change = state.lock().set_resting(resting);
    if let Some((generation, look, tooltip)) = change {
        paint(app, generation, look, Some(tooltip));
    }
}

/// 메인 스레드에서, `generation`이 아직 현재일 때만 아이콘(과 툴팁)을 바꿉니다.
fn paint(app: &AppHandle, generation: u64, look: Option<Look>, tooltip: Option<String>) {
    let handle = app.clone();
    let queued = app.run_on_main_thread(move || {
        if !handle.state::<TrayState>().lock().is_current(generation) {
            return;
        }
        let Some(tray) = handle.tray_by_id(TRAY_ID) else {
            return;
        };
        if let Some(look) = look {
            match icon(&handle, look) {
                Ok(image) => {
                    if let Err(err) = tray.set_icon(Some(image)) {
                        tracing::warn!(%err, ?look, "failed to set tray icon");
                    }
                }
                Err(err) => tracing::warn!(%err, ?look, "failed to decode tray icon"),
            }
        }
        if let Some(text) = tooltip
            && let Err(err) = tray.set_tooltip(Some(text))
        {
            tracing::warn!(%err, "failed to set tray tooltip");
        }
    });
    if let Err(err) = queued {
        tracing::warn!(%err, "failed to queue tray icon change");
    }
}

/// 트레이 메뉴의 업데이트 항목. 하나의 항목이 확인 → 설치 → 내려받는 중으로 글자를 바꿉니다.
struct TrayMenu {
    update: MenuItem<Wry>,
    /// [`set_update`]를 부를 때마다 올라갑니다. 늦게 도착한 되돌리기가 새 상태를 덮지 않게 합니다.
    update_generation: AtomicU64,
}

/// 트레이 메뉴 업데이트 항목의 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateItem {
    /// 평소: "업데이트 확인".
    Idle,
    /// 서버에 묻는 중: 눌리지 않습니다.
    Checking,
    /// 새 버전 없음: 잠시 "최신 버전이에요 (v…)".
    UpToDate,
    /// 확인 실패: 잠시 "업데이트 확인 실패 · 다시 시도".
    CheckFailed,
    /// 새 버전 있음: "업데이트 설치 (v…)".
    Available(String),
    /// 내려받는 중(퍼센트): 눌리지 않습니다.
    Downloading(Option<u8>),
    /// 설치 프로그램을 띄우는 중: 눌리지 않습니다.
    Installing,
    /// 내려받기·설치 실패: 다시 누를 때까지 "업데이트 설치 실패 · 다시 시도".
    InstallFailed,
}

/// 상태별 항목 글자와 눌림 여부. `current`는 지금 실행 중인 버전입니다.
fn update_label(item: &UpdateItem, current: &str) -> (String, bool) {
    match item {
        UpdateItem::Idle => (MENU_CHECK.to_owned(), true),
        UpdateItem::Checking => (MENU_CHECKING.to_owned(), false),
        UpdateItem::UpToDate => (menu_up_to_date(current), true),
        UpdateItem::CheckFailed => (MENU_CHECK_FAILED.to_owned(), true),
        UpdateItem::Available(version) => (menu_update(version), true),
        UpdateItem::Downloading(percent) => (menu_downloading(*percent), false),
        UpdateItem::Installing => (MENU_INSTALLING.to_owned(), false),
        UpdateItem::InstallFailed => (MENU_INSTALL_FAILED.to_owned(), true),
    }
}

/// 상태별 트레이 툴팁. 내려받기·설치 진행과 실패만 보여 줍니다.
fn update_tooltip(item: &UpdateItem) -> Option<String> {
    match item {
        UpdateItem::Downloading(percent) => {
            Some(format!("{TOOLTIP_IDLE} — {}", menu_downloading(*percent)))
        }
        UpdateItem::Installing => Some(format!("{TOOLTIP_IDLE} — {MENU_INSTALLING}")),
        UpdateItem::InstallFailed => Some(format!("{TOOLTIP_IDLE} — 업데이트 설치 실패")),
        _ => None,
    }
}

/// 업데이트 항목과 툴팁을 `item`으로 바꿉니다. 확인 결과 글자와 실패 툴팁은 [`UPDATE_RESULT_HOLD`] 뒤
/// 사라지고, "설치 실패 · 다시 시도" 글자는 남습니다.
pub fn set_update(app: &AppHandle, item: UpdateItem) {
    let Some(tray_menu) = app.try_state::<TrayMenu>() else {
        return;
    };
    let generation = tray_menu.update_generation.fetch_add(1, Ordering::SeqCst) + 1;
    set_update_tooltip(app, update_tooltip(&item));

    let (text, enabled) = update_label(&item, &app.package_info().version.to_string());
    let handle = app.clone();
    // 내려받는 스레드가 메뉴를 기다리지 않게 메인 스레드에 맡기고 바로 돌아옵니다.
    let queued = app.run_on_main_thread(move || {
        let tray_menu = handle.state::<TrayMenu>();
        // 여러 스레드가 겹쳐 불러도 마지막 상태만 그립니다.
        if tray_menu.update_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Err(err) = tray_menu
            .update
            .set_text(&text)
            .and_then(|()| tray_menu.update.set_enabled(enabled))
        {
            tracing::warn!(%err, "failed to change the update tray item");
        }
    });
    if let Err(err) = queued {
        tracing::warn!(%err, "failed to queue the update tray item change");
    }

    let clears_item = matches!(item, UpdateItem::UpToDate | UpdateItem::CheckFailed);
    if !clears_item && item != UpdateItem::InstallFailed {
        return;
    }
    let handle = app.clone();
    let spawned = thread::Builder::new()
        .name("catchup-tray-update-reset".into())
        .spawn(move || {
            thread::sleep(UPDATE_RESULT_HOLD);
            let tray_menu = handle.state::<TrayMenu>();
            if tray_menu.update_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            if clears_item {
                set_update(&handle, UpdateItem::Idle);
            } else {
                set_update_tooltip(&handle, None);
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "failed to schedule the update label reset");
    }
}

fn set_update_tooltip(app: &AppHandle, tooltip: Option<String>) {
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };
    let change = state.lock().set_update(tooltip);
    if let Some((generation, look, tooltip)) = change {
        paint(app, generation, look, Some(tooltip));
    }
}

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", MENU_OPEN, true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", MENU_SETTINGS, true, None::<&str>)?;
    let update = MenuItem::with_id(app, UPDATE_ID, MENU_CHECK, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", MENU_QUIT, true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &settings,
            &update,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon(app, Look::Idle)?)
        .tooltip(TOOLTIP_IDLE)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => window::open(app),
            "settings" => crate::settings_window::open(app),
            UPDATE_ID => crate::updater::run_from_tray(app),
            "quit" => {
                tracing::info!("quit from tray menu");
                crate::updater::quit(app);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                window::toggle(tray.app_handle());
            }
        })
        .build(app)?;
    if !crate::settings::current(app).show_tray_icon {
        if let Err(err) = tray.set_visible(false) {
            tracing::warn!(%err, "failed to hide tray icon on startup");
        }
    } else {
        keep_on_taskbar();
    }
    app.manage(TrayMenu {
        update,
        update_generation: AtomicU64::new(0),
    });

    Ok(())
}

/// 실행 중 설정이 바뀌었을 때 시스템 트레이 아이콘을 표시하거나 숨깁니다. 표시할 때는 작업 표시줄 숨김 영역에서도 꺼냅니다.
pub fn set_visible(app: &AppHandle, visible: bool) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        tracing::warn!("tray icon is unavailable while applying visibility setting");
        return;
    };
    if let Err(err) = tray.set_visible(visible) {
        tracing::warn!(%err, visible, "failed to apply tray icon visibility setting");
    }
    if visible {
        keep_on_taskbar();
    }
}

/// 탐색기가 아이콘 항목을 만들기를 기다리는 간격. 처음 실행하면 아이콘을 띄운 직후에는 항목이 없을 수 있습니다.
const PROMOTE_RETRY: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(2),
    Duration::from_secs(10),
];

/// "항상 시스템 트레이에 표시": Windows 11 작업 표시줄 숨김 영역(`^`)에서도 아이콘을 꺼냅니다.
/// 레지스트리를 읽고 쓰므로 별도 스레드에서 하고, 항목을 찾을 때까지 정해진 횟수만 다시 봅니다.
/// 끌 때는 사용자가 Windows에서 고른 값을 되돌리지 않습니다.
fn keep_on_taskbar() {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(err) => {
            tracing::warn!(%err, "cannot find own executable to promote the tray icon");
            return;
        }
    };
    let spawned = thread::Builder::new()
        .name("catchup-tray-promote".into())
        .spawn(move || {
            for wait in PROMOTE_RETRY {
                thread::sleep(wait);
                match catchup_platform_win::tray_promote::promote(&exe) {
                    Ok(outcome) if outcome.found > 0 => {
                        tracing::debug!(?outcome, "tray icon kept on the taskbar");
                        return;
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!(%err, "cannot keep the tray icon on the taskbar");
                        return;
                    }
                }
            }
            tracing::debug!("no taskbar entry for the tray icon (Windows 10 or not created yet)");
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "cannot start tray promotion thread");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_follows_scale_factor() {
        let px = |scale: f64| SIZES[size_index(scale)];
        assert_eq!(px(1.0), 16);
        assert_eq!(px(1.25), 20);
        assert_eq!(px(1.5), 24);
        assert_eq!(px(1.75), 32);
        assert_eq!(px(2.0), 32);
        assert_eq!(px(3.0), 32);
        // 이상한 값은 가장 작은 크기로
        assert_eq!(px(0.5), 16);
        assert_eq!(px(f64::NAN), 16);
        assert_eq!(px(f64::INFINITY), 16);
        // 가까운 쪽
        assert_eq!(px(1.1), 16);
        assert_eq!(px(1.3), 20);
        assert_eq!(px(1.6), 24);
    }

    #[test]
    fn tooltip_texts() {
        assert_eq!(TOOLTIP_IDLE, "Catchup");
        assert_eq!(tooltip_new(1), "Catchup — 새 스크린샷 1개");
        assert_eq!(tooltip_new(3), "Catchup — 새 스크린샷 3개");
        assert_eq!(tooltip_resting(), "Catchup — 쉬는 중");
        assert_eq!(menu_update("0.2.0"), "업데이트 설치 (v0.2.0)");
    }

    #[test]
    fn update_item_labels() {
        let label = |item: UpdateItem| update_label(&item, "0.1.3");
        let on = |text: &str| (text.to_owned(), true);
        let off = |text: &str| (text.to_owned(), false);
        assert_eq!(label(UpdateItem::Idle), on("업데이트 확인"));
        assert_eq!(label(UpdateItem::Checking), off("업데이트 확인 중…"));
        assert_eq!(label(UpdateItem::UpToDate), on("최신 버전이에요 (v0.1.3)"));
        assert_eq!(
            label(UpdateItem::CheckFailed),
            on("업데이트 확인 실패 · 다시 시도")
        );
        assert_eq!(
            label(UpdateItem::Available("0.2.0".into())),
            on("업데이트 설치 (v0.2.0)")
        );
        assert_eq!(
            label(UpdateItem::Downloading(Some(42))),
            off("업데이트 내려받는 중 42%")
        );
        assert_eq!(
            label(UpdateItem::Downloading(None)),
            off("업데이트 내려받는 중…")
        );
        assert_eq!(label(UpdateItem::Installing), off("업데이트 설치 중…"));
        assert_eq!(
            label(UpdateItem::InstallFailed),
            on("업데이트 설치 실패 · 다시 시도")
        );
    }

    #[test]
    fn update_tooltip_wins_without_changing_the_icon() {
        let mut m = Model::default();
        m.set_resting(true);
        let text = update_tooltip(&UpdateItem::Downloading(Some(42)));
        assert_eq!(text.as_deref(), Some("Catchup — 업데이트 내려받는 중 42%"));
        let (_, look, shown) = m.set_update(text.clone()).unwrap();
        assert_eq!((look, Some(shown)), (None, text.clone()));
        assert_eq!(m.set_update(text), None, "같은 글자는 다시 그리지 않음");
        // 끝나면 원래 툴팁으로 돌아갑니다.
        assert_eq!(update_tooltip(&UpdateItem::Idle), None);
        assert_eq!(m.set_update(None).unwrap().2, tooltip_resting());
    }

    #[test]
    fn update_tooltip_waits_for_the_new_screenshot_state() {
        let mut m = Model::default();
        let (generation, _) = m.notify(1);
        let text = update_tooltip(&UpdateItem::InstallFailed);
        assert_eq!(m.set_update(text.clone()), None);
        assert_eq!(m.finish_new(generation).map(|(_, t)| t), text);
    }

    #[test]
    fn notify_accumulates_until_acknowledged() {
        let mut m = Model::default();
        let (g1, n1) = m.notify(1);
        let (g2, n2) = m.notify(2);
        assert_eq!((n1, n2), (1, 3));
        assert!(g2 > g1);
        let g3 = m.acknowledge();
        assert_eq!(m.pending, 0);
        assert!(g3 > g2);
        assert_eq!(m.notify(1).1, 1);
    }

    #[test]
    fn newer_notify_or_acknowledge_cancels_pending_revert() {
        let mut m = Model::default();
        let (first, _) = m.notify(1);
        assert!(m.is_current(first));
        // 새 알림이 오면 앞선 알림의 프레임·30초 되돌리기는 무효
        let (second, _) = m.notify(1);
        assert!(!m.is_current(first));
        assert!(m.is_current(second));
        // 확인하면 진행 중인 모션도 무효
        m.acknowledge();
        assert!(!m.is_current(second));
    }

    #[test]
    fn using_old_shot_keeps_new_alert_until_all_new_shots_used() {
        let mut m = Model::default();
        m.notify_shot(10);
        m.notify_shot(11);
        assert_eq!(m.used(3), None, "오래된 장은 알림을 건드리지 않음");
        assert_eq!(m.pending, 2);
        assert_eq!(m.used(10), None, "새 장이 아직 남음");
        assert!(m.used(11).is_some(), "마지막 새 장을 쓰면 확인");
        assert_eq!(m.pending, 0);
        assert!(!m.new_active);
    }

    #[test]
    fn last_progress_tracks_regardless_of_threshold_and_clears_when_done() {
        let mut m = Model::default();
        m.set_reading(IndexProgress { done: 1, total: 3 });
        assert_eq!(m.last_progress, Some(IndexProgress { done: 1, total: 3 }));
        m.set_reading(IndexProgress { done: 3, total: 3 });
        assert_eq!(m.last_progress, None);
    }

    fn p(done: u32, total: u32) -> IndexProgress {
        IndexProgress { done, total }
    }

    #[test]
    fn reading_tooltip_and_steps() {
        assert_eq!(
            tooltip_reading(p(120, 340)),
            "Catchup — 글자 읽는 중 120/340"
        );
        assert_eq!(reading_step(p(0, 340)), 0);
        assert_eq!(reading_step(p(33, 340)), 0);
        assert_eq!(reading_step(p(34, 340)), 1);
        assert_eq!(reading_step(p(120, 340)), 3);
        assert_eq!(reading_step(p(339, 340)), 9);
        assert_eq!(reading_step(p(340, 340)), 10);
        // 이상한 값도 범위 안
        assert_eq!(reading_step(p(5, 0)), 0);
        assert_eq!(reading_step(p(500, 340)), 10);
        assert_eq!(reading_step(p(u32::MAX, u32::MAX)), 10);
    }

    #[test]
    fn small_runs_do_not_show_reading() {
        let mut m = Model::default();
        // 새 스크린샷 한 장(알림이 끝난 뒤 OCR)
        assert_eq!(m.set_reading(p(0, 1)), None);
        assert_eq!(m.set_reading(p(1, 1)), None);
        assert_eq!(m.set_reading(p(0, 4)), None);
        assert_eq!(m.rest().0, Look::Idle);
    }

    #[test]
    fn big_run_shows_progress_until_done() {
        let mut m = Model::default();
        let g = m.generation;
        assert_eq!(
            m.set_reading(p(0, 340)),
            Some((
                g,
                Some(Look::Reading(0)),
                "Catchup — 글자 읽는 중 0/340".into()
            ))
        );
        // 같은 10% 단계면 툴팁만
        assert_eq!(
            m.set_reading(p(10, 340)),
            Some((g, None, "Catchup — 글자 읽는 중 10/340".into()))
        );
        assert_eq!(
            m.set_reading(p(120, 340)).unwrap().1,
            Some(Look::Reading(3))
        );
        // 끝에 가까워 남은 수가 적어도 회차가 끝날 때까지 유지
        assert_eq!(
            m.set_reading(p(338, 340)).unwrap().1,
            Some(Look::Reading(9))
        );
        assert_eq!(
            m.set_reading(p(340, 340)),
            Some((g, Some(Look::Idle), TOOLTIP_IDLE.into()))
        );
        assert_eq!(m.rest().0, Look::Idle);
        // 회차 중에 늘어난 total로 문턱을 넘으면 그때부터 보입니다.
        assert_eq!(m.set_reading(p(0, 2)), None);
        assert_eq!(m.set_reading(p(1, 7)).unwrap().1, Some(Look::Reading(1)));
    }

    #[test]
    fn new_screenshot_takes_precedence_over_reading() {
        let mut m = Model::default();
        m.set_reading(p(0, 100));
        let (g, _) = m.notify(1);
        // 새 스크린샷 상태 중에는 그리지 않고 기억만
        assert_eq!(m.set_reading(p(50, 100)), None);
        // 30초가 지나면 읽는 중으로 돌아감
        assert_eq!(
            m.finish_new(g),
            Some((Look::Reading(5), "Catchup — 글자 읽는 중 50/100".into()))
        );
        assert!(m.set_reading(p(60, 100)).is_some());

        // 확인해도 읽는 중으로
        m.notify(1);
        m.acknowledge();
        assert_eq!(m.rest().0, Look::Reading(6));

        // 밀려난 세대의 되돌리기는 무시
        let (old, _) = m.notify(1);
        m.notify(1);
        assert_eq!(m.finish_new(old), None);
        assert!(m.new_active);
        // 읽기가 끝난 뒤 새 스크린샷 상태가 끝나면 대기로
        m.set_reading(p(100, 100));
        assert_eq!(m.finish_new(m.generation).unwrap().0, Look::Idle);
    }

    #[test]
    fn resting_shows_over_reading_and_yields_to_new_screenshots() {
        let mut m = Model::default();
        let g = m.generation;
        assert_eq!(
            m.set_resting(true),
            Some((g, Some(Look::Resting), "Catchup — 쉬는 중".into()))
        );
        // 같은 값이면 다시 그리지 않음
        assert_eq!(m.set_resting(true), None);
        // 쉬는 동안 진행률이 와도 쉬는 중 유지
        assert_eq!(m.set_reading(p(0, 100)), None);
        assert_eq!(m.rest().0, Look::Resting);

        // 새 스크린샷이 우선하고, 끝나면 쉬는 중으로 돌아옴
        let (g, _) = m.notify(1);
        assert_eq!(m.set_resting(true), None);
        assert_eq!(
            m.finish_new(g),
            Some((Look::Resting, "Catchup — 쉬는 중".into()))
        );

        // 풀리면 읽는 중(남은 진행률) 또는 대기로
        assert_eq!(
            m.set_resting(false).map(|c| c.1),
            Some(Some(Look::Reading(0)))
        );
        m.set_reading(p(100, 100));
        assert_eq!(m.rest().0, Look::Idle);
        m.set_resting(true);
        assert_eq!(
            m.set_resting(false),
            Some((m.generation, Some(Look::Idle), TOOLTIP_IDLE.into()))
        );
    }

    #[test]
    fn notify_count_saturates() {
        let mut m = Model::default();
        m.notify(u32::MAX);
        assert_eq!(m.notify(5).1, u32::MAX);
    }

    #[test]
    fn timeline_pulses_once_for_600ms_then_reverts_at_30s() {
        let steps = new_timeline();
        let looks: Vec<Look> = steps.iter().map(|&(_, look)| look).collect();
        let mut expected: Vec<Look> = (1..6).map(Look::Pulse).collect();
        expected.extend([Look::New, Look::Idle]);
        assert_eq!(looks, expected);

        // Pulse(0)는 바로, 이후 100ms 간격으로 5프레임 + New = 600ms
        let pulse: Duration = steps[..6].iter().map(|&(wait, _)| wait).sum();
        assert_eq!(pulse, Duration::from_millis(600));
        assert!(steps[..6].iter().all(|&(wait, _)| wait == PULSE_FRAME));
        let total: Duration = steps.iter().map(|&(wait, _)| wait).sum();
        assert_eq!(total, NEW_HOLD);
    }

    #[test]
    fn wait_returns_early_when_superseded() {
        let state = std::sync::Arc::new(TrayState::default());
        let (generation, _) = state.lock().notify(1);
        // 그대로면 끝까지 기다리고 true
        assert!(state.wait_while_current(generation, Duration::from_millis(10)));

        let waiter = {
            let state = state.clone();
            thread::spawn(move || state.wait_while_current(generation, Duration::from_secs(30)))
        };
        thread::sleep(Duration::from_millis(50));
        state.lock().acknowledge();
        state.changed.notify_all();
        let started = std::time::Instant::now();
        assert!(!waiter.join().expect("waiter thread"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn embedded_pngs_decode_at_their_size() {
        let mut sets: Vec<&PngSet> = vec![&IDLE_DARK, &IDLE_LIGHT, &NEW_DARK, &NEW_LIGHT];
        sets.extend(PULSE_DARK.iter().chain(PULSE_LIGHT.iter()));
        sets.extend(READING_DARK.iter().chain(READING_LIGHT.iter()));
        sets.extend([&RESTING_DARK, &RESTING_LIGHT]);
        for set in sets {
            for (bytes, &size) in set.iter().zip(SIZES.iter()) {
                let image = Image::from_bytes(bytes).expect("embedded PNG decodes");
                assert_eq!((image.width(), image.height()), (size, size));
            }
        }
    }

    #[test]
    fn png_choice() {
        assert!(std::ptr::eq(png(Look::Idle, false, 0), IDLE_DARK[0]));
        assert!(std::ptr::eq(png(Look::Idle, true, 3), IDLE_LIGHT[3]));
        assert!(std::ptr::eq(png(Look::New, false, 1), NEW_DARK[1]));
        assert!(std::ptr::eq(png(Look::New, true, 1), NEW_LIGHT[1]));
        assert!(std::ptr::eq(
            png(Look::Pulse(2), false, 2),
            PULSE_DARK[2][2]
        ));
        assert!(std::ptr::eq(
            png(Look::Pulse(2), true, 2),
            PULSE_LIGHT[2][2]
        ));
        assert!(std::ptr::eq(
            png(Look::Reading(3), false, 0),
            READING_DARK[3][0]
        ));
        assert!(std::ptr::eq(
            png(Look::Reading(10), true, 3),
            READING_LIGHT[10][3]
        ));
        assert!(std::ptr::eq(
            png(Look::Reading(42), true, 1),
            READING_LIGHT[10][1]
        ));
        assert!(std::ptr::eq(png(Look::Resting, false, 2), RESTING_DARK[2]));
        assert!(std::ptr::eq(png(Look::Resting, true, 0), RESTING_LIGHT[0]));
        // 범위를 넘으면 끝 값으로
        assert!(std::ptr::eq(
            png(Look::Pulse(99), false, 99),
            PULSE_DARK[5][3]
        ));
    }
}
