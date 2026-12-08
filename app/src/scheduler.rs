//! 전원 정책 Scheduler(CLAUDE.md §4-3, M4).
//!
//! 지금의 [`PowerPolicy`]를 갖고 있다가 바뀔 때마다 구독자(OCR 대기열)에게 알립니다.
//! 정책은 `catchup_core::PowerPolicy::decide`가 정하고, 입력은 두 가지입니다.
//!
//! - 전원 상태: 시작할 때 `platform_win::power::status()`로 한 번 읽고, 그 뒤로는
//!   `power::watch`의 OS 알림으로만 바뀝니다(폴링 없음). 읽을 수 없으면 AC 전원
//!   ([`PowerStatus::default`])으로 보고 한 번만 로그를 남깁니다.
//! - 설정의 "배터리 절약"(`Settings::battery_saver`): 설정 창이 저장하면 [`Scheduler::set_battery_saver`].
//!
//! 디버그 빌드에서는 환경 변수 `CATCHUP_FORCE_POWER=ac|battery|low|saver`가 OS 상태를 대신합니다
//! (전원을 뽑지 않고 정책을 확인하려는 것). 이때는 OS 알림을 구독하지 않습니다.
//!
//! 트레이의 "쉬는 중"은 정책과 남은 OCR 일을 함께 봐야 해서 OCR 대기열이 정해 트레이에 알립니다.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use catchup_core::{PowerOptions, PowerPolicy, PowerStatus};
use catchup_platform_win::power::{self, PowerWatch};

/// 정책이 바뀔 때 부르는 구독자. 알림 스레드나 IPC 스레드에서 불리므로 오래 걸리면 안 됩니다.
pub type Listener = Box<dyn Fn(PowerPolicy) + Send + Sync + 'static>;

/// 전원 정책 Scheduler. 복제해도 같은 상태를 가리킵니다. `app.manage()`로 등록합니다.
#[derive(Clone)]
pub struct Scheduler {
    inner: Arc<Inner>,
}

struct Inner {
    state: Mutex<State>,
    /// OS 전원 알림 구독. 드롭하면 구독이 끊기므로 앱이 끝날 때까지 들고 있습니다.
    watch: Mutex<Option<PowerWatch>>,
}

struct State {
    status: PowerStatus,
    options: PowerOptions,
    policy: PowerPolicy,
    listeners: Vec<Listener>,
}

impl State {
    /// 정책을 다시 정하고, 바뀌었으면 로그를 남기고 구독자에게 알립니다.
    fn redecide(&mut self) {
        let policy = PowerPolicy::decide_with(&self.status, self.options);
        if policy == self.policy {
            return;
        }
        tracing::info!(
            from = ?self.policy,
            to = ?policy,
            on_ac = self.status.on_ac,
            battery = ?self.status.battery_percent,
            energy_saver = self.status.energy_saver,
            throttle_on_battery = self.options.throttle_on_battery,
            pause_on_battery_saver = self.options.pause_on_battery_saver,
            "power policy changed"
        );
        self.policy = policy;
        for listener in &self.listeners {
            listener(policy);
        }
    }
}

impl Scheduler {
    /// 주어진 전원 상태와 세부 옵션으로 시작합니다. OS를 읽지 않습니다(테스트용으로도 씁니다).
    pub fn new_with(status: PowerStatus, options: PowerOptions) -> Self {
        let policy = PowerPolicy::decide_with(&status, options);
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    status,
                    options,
                    policy,
                    listeners: Vec::new(),
                }),
                watch: Mutex::new(None),
            }),
        }
    }

    /// 주어진 전원 상태와 "배터리 절약" 설정으로 시작합니다. OS를 읽지 않습니다(테스트용으로도 씁니다).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(status: PowerStatus, battery_saver: bool) -> Self {
        Self::new_with(
            status,
            PowerOptions {
                throttle_on_battery: battery_saver,
                pause_on_battery_saver: battery_saver,
            },
        )
    }

    /// OS 전원 상태를 읽어 시작하고, 상태 변경 알림을 구독합니다.
    ///
    /// 디버그 빌드에서 `CATCHUP_FORCE_POWER`가 있으면 그 값을 쓰고 OS는 보지 않습니다.
    pub fn start_with(options: PowerOptions) -> Self {
        #[cfg(debug_assertions)]
        if let Some(status) = forced_status() {
            let scheduler = Self::new_with(status, options);
            tracing::info!(policy = ?scheduler.policy(), "power status forced by CATCHUP_FORCE_POWER");
            return scheduler;
        }

        let (status, read_err) = match power::status() {
            Ok(status) => (status, None),
            Err(err) => (PowerStatus::default(), Some(err)),
        };
        let scheduler = Self::new_with(status, options);
        let weak = Arc::downgrade(&scheduler.inner);
        let watched = power::watch(Box::new(move |status| {
            if let Some(inner) = weak.upgrade() {
                Scheduler { inner }.set_status(status);
            }
        }));
        let watch_err = match watched {
            Ok(watch) => {
                *scheduler.lock_watch() = Some(watch);
                None
            }
            Err(err) => Some(err),
        };
        // 한 번만 남깁니다. 스텁(`Unsupported`)이거나 OS가 거부한 경우입니다.
        if read_err.is_some() || watch_err.is_some() {
            tracing::info!(
                status_error = read_err.map(|e| e.to_string()),
                watch_error = watch_err.map(|e| e.to_string()),
                "power status is unavailable; assuming AC power when unknown"
            );
        }
        tracing::info!(policy = ?scheduler.policy(), "power scheduler started");
        scheduler
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_watch(&self) -> MutexGuard<'_, Option<PowerWatch>> {
        self.inner
            .watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// 지금 정책.
    pub fn policy(&self) -> PowerPolicy {
        self.lock().policy
    }

    /// 정책이 바뀔 때마다 `listener`를 부릅니다. 등록할 때 지금 정책으로 한 번 부릅니다.
    pub fn subscribe(&self, listener: Listener) {
        let mut state = self.lock();
        listener(state.policy);
        state.listeners.push(listener);
    }

    /// OS가 알려 준 새 전원 상태를 반영합니다.
    pub fn set_status(&self, status: PowerStatus) {
        let mut state = self.lock();
        state.status = status;
        state.redecide();
    }

    /// 세부 전원 옵션이 바뀌었습니다.
    pub fn set_options(&self, options: PowerOptions) {
        let mut state = self.lock();
        state.options = options;
        state.redecide();
    }

    /// 설정의 "배터리 절약"이 바뀌었습니다.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_battery_saver(&self, on: bool) {
        self.set_options(PowerOptions {
            throttle_on_battery: on,
            pause_on_battery_saver: on,
        });
    }
}

/// `CATCHUP_FORCE_POWER` 값(디버그 빌드 전용).
#[cfg(debug_assertions)]
fn forced_status() -> Option<PowerStatus> {
    let value = std::env::var("CATCHUP_FORCE_POWER").ok()?;
    let status = parse_forced(&value);
    if status.is_none() {
        tracing::warn!(%value, "ignoring CATCHUP_FORCE_POWER (use ac|battery|low|saver)");
    }
    status
}

/// `ac` / `battery`(80%) / `low`(10%) / `saver`(배터리 60% + 절전 모드).
#[cfg(debug_assertions)]
fn parse_forced(value: &str) -> Option<PowerStatus> {
    let battery = |percent: u8, energy_saver: bool| PowerStatus {
        on_ac: false,
        battery_percent: Some(percent),
        energy_saver,
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "ac" => Some(PowerStatus::default()),
        "battery" => Some(battery(80, false)),
        "low" => Some(battery(10, false)),
        "saver" => Some(battery(60, true)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_battery(percent: u8) -> PowerStatus {
        PowerStatus {
            on_ac: false,
            battery_percent: Some(percent),
            energy_saver: false,
        }
    }

    fn recording(s: &Scheduler) -> Arc<Mutex<Vec<PowerPolicy>>> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        s.subscribe(Box::new(move |p| sink.lock().unwrap().push(p)));
        seen
    }

    #[test]
    fn subscribe_gets_the_current_policy_first() {
        let s = Scheduler::new(on_battery(60), true);
        let seen = recording(&s);
        assert_eq!(*seen.lock().unwrap(), vec![PowerPolicy::Throttle]);
    }

    #[test]
    fn status_changes_are_published_once_each() {
        let s = Scheduler::new(PowerStatus::default(), true);
        let seen = recording(&s);
        s.set_status(on_battery(60));
        s.set_status(on_battery(55)); // 같은 정책: 알리지 않음
        s.set_status(on_battery(10));
        s.set_status(PowerStatus::default());
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                PowerPolicy::Normal,
                PowerPolicy::Throttle,
                PowerPolicy::Paused,
                PowerPolicy::Normal
            ]
        );
        assert_eq!(s.policy(), PowerPolicy::Normal);
    }

    #[test]
    fn battery_saver_toggle_redecides_live() {
        let s = Scheduler::new(on_battery(10), true);
        let seen = recording(&s);
        s.set_battery_saver(false);
        assert_eq!(s.policy(), PowerPolicy::Normal);
        // 끈 동안에는 전원 상태가 바뀌어도 Normal
        s.set_status(on_battery(60));
        s.set_battery_saver(true);
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                PowerPolicy::Paused,
                PowerPolicy::Normal,
                PowerPolicy::Throttle
            ]
        );
    }

    // `parse_forced`는 디버그 빌드에만 있어 `cargo test --release`에서는 이 테스트도 빠집니다.
    #[cfg(debug_assertions)]
    #[test]
    fn forced_values_map_to_each_policy() {
        let policy = |v: &str| parse_forced(v).map(|s| PowerPolicy::decide(&s, true));
        assert_eq!(policy("ac"), Some(PowerPolicy::Normal));
        assert_eq!(policy(" Battery "), Some(PowerPolicy::Throttle));
        assert_eq!(policy("low"), Some(PowerPolicy::Paused));
        assert_eq!(policy("saver"), Some(PowerPolicy::Paused));
        assert_eq!(policy("nope"), None);
        // 배터리 절약을 끄면 강제 값도 Normal
        let low = parse_forced("low").unwrap();
        assert_eq!(PowerPolicy::decide(&low, false), PowerPolicy::Normal);
    }

    #[test]
    fn split_options_trigger_independent_policy_transitions() {
        let saver = PowerStatus {
            on_ac: false,
            battery_percent: Some(60),
            energy_saver: true,
        };
        let s = Scheduler::new_with(
            saver,
            PowerOptions {
                throttle_on_battery: false,
                pause_on_battery_saver: true,
            },
        );
        let seen = recording(&s);
        s.set_options(PowerOptions {
            throttle_on_battery: true,
            pause_on_battery_saver: false,
        });
        s.set_options(PowerOptions {
            throttle_on_battery: false,
            pause_on_battery_saver: false,
        });
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                PowerPolicy::Paused,
                PowerPolicy::Throttle,
                PowerPolicy::Normal
            ]
        );
    }
}
