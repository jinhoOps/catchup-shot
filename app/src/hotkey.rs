//! 전역 단축키 등록, 변경·충돌 처리, 녹화 중 일시 해제(M6).
//!
//! `platform-win`의 콜백은 전용 메시지 스레드에서 오므로, 여기서는 메인 스레드로 넘겨
//! [`crate::window::toggle_from_hotkey`]를 부릅니다. 등록과 롤백 로직은 [`HotkeyRegistrar`]로
//! 추상화해 가짜 구현으로도 단위 테스트합니다.

use std::sync::{Mutex, MutexGuard, PoisonError};

use catchup_platform_win::PlatformError;
use catchup_platform_win::hotkey::{self, Hotkey, HotkeyGuard};
use tauri::AppHandle;

/// 단축키를 OS에 등록하고 핸들을 돌려주는 추상화. 앱은 [`SystemRegistrar`], 테스트는 가짜 구현을 씁니다.
pub trait HotkeyRegistrar: Send + Sync {
    type Guard: Send;

    fn register(&self, hotkey: Hotkey) -> catchup_platform_win::Result<Self::Guard>;
}

/// 실제 Windows 전역 단축키 등록기. 누르면 Tauri 메인 스레드에서 갤러리를 열거나 닫습니다.
pub struct SystemRegistrar {
    app: AppHandle,
}

impl HotkeyRegistrar for SystemRegistrar {
    type Guard = HotkeyGuard;

    fn register(&self, hotkey: Hotkey) -> catchup_platform_win::Result<Self::Guard> {
        let app = self.app.clone();
        hotkey::register(
            hotkey,
            Box::new(move || {
                let handle = app.clone();
                if let Err(err) = app.run_on_main_thread(move || {
                    crate::window::toggle_from_hotkey(&handle);
                }) {
                    tracing::warn!(%err, "failed to dispatch hotkey toggle to main thread");
                }
            }),
        )
    }
}

struct State<G> {
    configured: Option<Hotkey>,
    guard: Option<G>,
    suspended: bool,
    error: Option<String>,
}

impl<G> Default for State<G> {
    fn default() -> Self {
        Self {
            configured: None,
            guard: None,
            suspended: false,
            error: None,
        }
    }
}

/// 전역 단축키 런타임 상태를 관리합니다. `app.manage()`에는 [`HotkeyManager`]로 등록합니다.
pub struct HotkeyController<R: HotkeyRegistrar> {
    registrar: R,
    state: Mutex<State<R::Guard>>,
}

/// 실제 앱이 쓰는 전역 단축키 관리자.
pub type HotkeyManager = HotkeyController<SystemRegistrar>;

/// 저장된 단축키로 전역 단축키를 시작합니다.
///
/// 시작 시 다른 앱이 이미 쓰고 있거나 잘못된 값이면 info 로그만 남기고 단축키 없이 계속 실행하며,
/// 설정 창에서 보여 줄 오류 문구를 기억합니다.
pub fn start(app: &AppHandle, raw: &str) -> HotkeyManager {
    let manager = HotkeyController::new(SystemRegistrar { app: app.clone() });
    manager.startup(raw);
    manager
}

impl<R: HotkeyRegistrar> HotkeyController<R> {
    pub fn new(registrar: R) -> Self {
        Self {
            registrar,
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<R::Guard>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 시작 시 저장된 단축키를 등록합니다. 실패해도 에러를 반환하지 않고 상태만 기록합니다.
    pub fn startup(&self, raw: &str) {
        let mut st = self.lock();
        self.apply_startup_locked(&mut st, raw);
    }

    fn apply_startup_locked(&self, st: &mut State<R::Guard>, raw: &str) {
        drop(st.guard.take());
        st.suspended = false;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            st.configured = None;
            st.error = None;
            return;
        }
        let hk = match Hotkey::parse(trimmed) {
            Ok(hk) => hk,
            Err(err) => {
                tracing::info!(%err, "saved global hotkey is invalid; running without a hotkey");
                st.configured = None;
                st.error = Some(err.to_string());
                return;
            }
        };
        st.configured = Some(hk);
        match self.registrar.register(hk) {
            Ok(guard) => {
                st.guard = Some(guard);
                st.error = None;
                tracing::info!(hotkey = %hk, "global hotkey registered");
            }
            Err(PlatformError::HotkeyInUse) => {
                let msg = PlatformError::HotkeyInUse.to_string();
                st.error = Some(msg);
                tracing::info!(hotkey = %hk, "global hotkey is already in use; running without a hotkey");
            }
            Err(err) => {
                st.error = Some(err.to_string());
                tracing::info!(%err, hotkey = %hk, "failed to register global hotkey; running without a hotkey");
            }
        }
    }

    /// 새 단축키 문자열(빈 문자열은 해제)을 적용하고 정규화된 문자열을 돌려줍니다.
    ///
    /// 새 조합이 잘못됐거나 이미 사용 중이면 기존 단축키 등록을 유지(녹화 중이었으면 다시 등록)하고
    /// 사람이 읽을 수 있는 오류 문자열을 돌려줍니다.
    pub fn apply(&self, raw: &str) -> Result<String, String> {
        let mut st = self.lock();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            drop(st.guard.take());
            st.configured = None;
            st.suspended = false;
            st.error = None;
            tracing::info!("global hotkey cleared");
            return Ok(String::new());
        }

        let hk = match Hotkey::parse(trimmed) {
            Ok(hk) => hk,
            Err(err) => {
                if st.suspended {
                    self.restore_locked(&mut st);
                }
                return Err(err.to_string());
            }
        };

        let canon = hk.to_string();
        if !st.suspended && st.configured == Some(hk) && st.guard.is_some() {
            st.error = None;
            return Ok(canon);
        }

        match self.registrar.register(hk) {
            Ok(new_guard) => {
                // 새 등록이 성공한 뒤에만 기존 등록을 내려 빈틈이나 실패 시 상실을 막습니다.
                st.guard = Some(new_guard);
                st.configured = Some(hk);
                st.suspended = false;
                st.error = None;
                tracing::info!(hotkey = %canon, "global hotkey updated");
                Ok(canon)
            }
            Err(err) => {
                if st.suspended {
                    self.restore_locked(&mut st);
                }
                Err(err.to_string())
            }
        }
    }

    /// 설정 파일 저장이 실패했을 때 직전 단축키 상태로 되돌립니다.
    pub fn rollback(&self, old_raw: &str) {
        if self.apply(old_raw).is_err() {
            let mut st = self.lock();
            self.apply_startup_locked(&mut st, old_raw);
        }
    }

    /// 설정 창에서 새 단축키를 입력받는 동안 현재 전역 단축키가 갤러리를 열지 않도록 잠시 풉니다.
    pub fn suspend(&self) {
        let mut st = self.lock();
        st.suspended = true;
        drop(st.guard.take());
    }

    /// 일시 해제를 풀고 설정된 단축키를 다시 등록합니다(이미 등록돼 있으면 그대로 둡니다).
    pub fn resume(&self) {
        let mut st = self.lock();
        if !st.suspended {
            return;
        }
        self.restore_locked(&mut st);
    }

    fn restore_locked(&self, st: &mut State<R::Guard>) {
        st.suspended = false;
        if st.guard.is_some() {
            return;
        }
        let Some(hk) = st.configured else {
            return;
        };
        match self.registrar.register(hk) {
            Ok(guard) => {
                st.guard = Some(guard);
                st.error = None;
            }
            Err(err) => {
                st.error = Some(err.to_string());
                tracing::info!(%err, hotkey = %hk, "could not restore global hotkey after recording");
            }
        }
    }

    pub fn is_suspended(&self) -> bool {
        self.lock().suspended
    }

    /// 시작 시(또는 재등록 시) 남은 단축키 오류 메시지. 설정 창이 열릴 때 표시합니다.
    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use super::*;

    #[derive(Clone, Default)]
    struct FakeRegistrar {
        inner: Arc<Mutex<FakeState>>,
    }

    #[derive(Default)]
    struct FakeState {
        live: HashSet<Hotkey>,
        taken: HashSet<Hotkey>,
        history: Vec<String>,
    }

    struct FakeGuard {
        hotkey: Hotkey,
        inner: Arc<Mutex<FakeState>>,
    }

    impl Drop for FakeGuard {
        fn drop(&mut self) {
            let mut st = self.inner.lock().unwrap();
            st.live.remove(&self.hotkey);
            st.history.push(format!("drop:{}", self.hotkey));
        }
    }

    impl HotkeyRegistrar for FakeRegistrar {
        type Guard = FakeGuard;

        fn register(&self, hotkey: Hotkey) -> catchup_platform_win::Result<Self::Guard> {
            hotkey.validate()?;
            let mut st = self.inner.lock().unwrap();
            if st.taken.contains(&hotkey) || st.live.contains(&hotkey) {
                st.history.push(format!("in_use:{hotkey}"));
                return Err(PlatformError::HotkeyInUse);
            }
            st.live.insert(hotkey);
            st.history.push(format!("reg:{hotkey}"));
            Ok(FakeGuard {
                hotkey,
                inner: self.inner.clone(),
            })
        }
    }

    impl FakeRegistrar {
        fn mark_taken(&self, raw: &str) {
            let hk = Hotkey::parse(raw).unwrap();
            self.inner.lock().unwrap().taken.insert(hk);
        }

        fn live(&self) -> Vec<String> {
            let mut out: Vec<String> = self
                .inner
                .lock()
                .unwrap()
                .live
                .iter()
                .map(ToString::to_string)
                .collect();
            out.sort();
            out
        }

        fn history(&self) -> Vec<String> {
            self.inner.lock().unwrap().history.clone()
        }
    }

    #[test]
    fn startup_registers_valid_combo_and_records_conflict_on_taken() {
        let reg = FakeRegistrar::default();
        let ctrl = HotkeyController::new(reg.clone());
        ctrl.startup("Ctrl+Alt+S");
        assert_eq!(reg.live(), vec!["Ctrl+Alt+S"]);
        assert_eq!(ctrl.error(), None);

        let reg2 = FakeRegistrar::default();
        reg2.mark_taken("Ctrl+Alt+S");
        let ctrl2 = HotkeyController::new(reg2.clone());
        ctrl2.startup("Ctrl+Alt+S");
        assert!(reg2.live().is_empty());
        assert_eq!(
            ctrl2.error().as_deref(),
            Some("다른 앱이 이미 쓰는 단축키입니다")
        );
    }

    #[test]
    fn change_replaces_hotkey_and_canonicalizes_string() {
        let reg = FakeRegistrar::default();
        let ctrl = HotkeyController::new(reg.clone());
        ctrl.startup("Ctrl+Alt+S");

        let saved = ctrl.apply("win + shift + f12").unwrap();
        assert_eq!(saved, "Shift+Win+F12");
        assert_eq!(reg.live(), vec!["Shift+Win+F12"]);
        assert_eq!(ctrl.error(), None);
        // 새 등록이 먼저 성공한 뒤 기존 등록을 해제합니다.
        assert_eq!(
            reg.history(),
            vec![
                "reg:Ctrl+Alt+S",
                "reg:Shift+Win+F12",
                "drop:Ctrl+Alt+S"
            ]
        );
    }

    #[test]
    fn change_to_taken_or_invalid_keeps_old_hotkey() {
        let reg = FakeRegistrar::default();
        reg.mark_taken("Ctrl+Alt+X");
        let ctrl = HotkeyController::new(reg.clone());
        ctrl.startup("Ctrl+Alt+S");

        let err = ctrl.apply("Ctrl+Alt+X").unwrap_err();
        assert_eq!(err, "다른 앱이 이미 쓰는 단축키입니다");
        assert_eq!(reg.live(), vec!["Ctrl+Alt+S"]);

        let err = ctrl.apply("Shift+S").unwrap_err();
        assert!(err.contains("Ctrl"), "{err}");
        assert_eq!(reg.live(), vec!["Ctrl+Alt+S"]);
    }

    #[test]
    fn clear_unregisters_hotkey_and_clears_startup_error() {
        let reg = FakeRegistrar::default();
        reg.mark_taken("Ctrl+Alt+S");
        let ctrl = HotkeyController::new(reg.clone());
        ctrl.startup("Ctrl+Alt+S");
        assert!(ctrl.error().is_some());

        assert_eq!(ctrl.apply("").unwrap(), "");
        assert!(reg.live().is_empty());
        assert_eq!(ctrl.error(), None);
    }

    #[test]
    fn suspend_drops_guard_and_resume_or_failed_apply_restores_old() {
        let reg = FakeRegistrar::default();
        reg.mark_taken("Ctrl+Alt+X");
        let ctrl = HotkeyController::new(reg.clone());
        ctrl.startup("Ctrl+Alt+S");

        ctrl.suspend();
        assert!(ctrl.is_suspended());
        assert!(reg.live().is_empty());

        // 취소 등으로 resume하면 기존 단축키가 돌아옵니다.
        ctrl.resume();
        assert!(!ctrl.is_suspended());
        assert_eq!(reg.live(), vec!["Ctrl+Alt+S"]);

        // 녹화 중 새 조합이 충돌하면 기존 단축키를 다시 등록합니다.
        ctrl.suspend();
        assert!(reg.live().is_empty());
        assert!(ctrl.apply("Ctrl+Alt+X").is_err());
        assert!(!ctrl.is_suspended());
        assert_eq!(reg.live(), vec!["Ctrl+Alt+S"]);
    }

    #[test]
    fn suspend_then_apply_same_combo_reregisters() {
        let reg = FakeRegistrar::default();
        let ctrl = HotkeyController::new(reg.clone());
        ctrl.startup("Ctrl+Alt+S");
        ctrl.suspend();
        assert!(reg.live().is_empty());

        assert_eq!(ctrl.apply("Ctrl+Alt+S").unwrap(), "Ctrl+Alt+S");
        assert!(!ctrl.is_suspended());
        assert_eq!(reg.live(), vec!["Ctrl+Alt+S"]);
    }

    #[test]
    fn rollback_restores_previous_hotkey_after_save_failure() {
        let reg = FakeRegistrar::default();
        let ctrl = HotkeyController::new(reg.clone());
        ctrl.startup("Ctrl+Alt+S");

        assert_eq!(ctrl.apply("Ctrl+Alt+G").unwrap(), "Ctrl+Alt+G");
        assert_eq!(reg.live(), vec!["Ctrl+Alt+G"]);

        ctrl.rollback("Ctrl+Alt+S");
        assert_eq!(reg.live(), vec!["Ctrl+Alt+S"]);
        assert_eq!(ctrl.error(), None);
    }
}
