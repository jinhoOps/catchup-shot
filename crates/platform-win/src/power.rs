//! 전원 상태 읽기와 변경 알림(M4). 정책 판정은 `catchup_core::PowerPolicy`가 합니다.
//!
//! - [`status`]는 `GetSystemPowerStatus` 한 번으로 AC 여부, 배터리 %, 배터리 절약 모드를 읽습니다.
//! - [`watch`]는 전용 스레드에 메시지 전용 창(`HWND_MESSAGE`)을 만들고
//!   `RegisterPowerSettingNotification`으로 AC/DC 전환, 배터리 %, 배터리 절약, 에너지 절약
//!   (`GUID_ENERGY_SAVER_STATUS`, Windows 11 22H2+) 알림을 받습니다. 폴링하지 않습니다.
//!
//! ## 절전 모드(`energy_saver`)를 읽는 방법
//! - `SYSTEM_POWER_STATUS::SystemStatusFlag & 1`: Windows 10/11의 배터리 절약 모드. [`status`]는 이것만 봅니다.
//! - `GUID_POWER_SAVING_STATUS` 알림 값(DWORD, 1 = 켜짐).
//! - `GUID_ENERGY_SAVER_STATUS` 알림 값(DWORD, `ENERGY_SAVER_OFF` = 0 외에는 켜짐). Windows 11 22H2+에서
//!   AC 전원에 꽂힌 채로 켠 에너지 절약도 여기로 옵니다. 이 값은 동기적으로 읽는 Win32 API가 없어서,
//!   등록 직후 시스템이 보내 주는 현재 값 알림으로 받습니다. 그래서 [`watch`]의 값이 [`status`]보다 정확하며,
//!   첫 상태를 보낸 직후 에너지 절약 값이 도착해 `energy_saver`만 바뀐 두 번째 알림이 올 수 있습니다.
//!
//! [`watch`]는 위 세 값 중 하나라도 켜져 있으면 `energy_saver = true`로 봅니다.

use catchup_core::PowerStatus;

use crate::Result;

/// 지금의 전원 상태(AC 여부, 배터리 %, 절전 모드)를 읽습니다.
///
/// `energy_saver`는 `SystemStatusFlag`(배터리 절약)만 봅니다. Windows 11에서 AC 전원에 꽂힌 채로 켠
/// 에너지 절약까지 알아야 하면 [`watch`]를 쓰세요(모듈 문서 참고).
pub fn status() -> Result<PowerStatus> {
    imp::status()
}

/// 전원 상태가 바뀔 때마다 `on_change`를 부릅니다. 폴링하지 않고 OS 알림으로 동작합니다.
///
/// 등록이 끝나면 지금 상태를 한 번 보내고, 그 뒤로는 [`PowerStatus`] 값이 직전에 보낸 값과 다를 때만
/// 부릅니다. 돌려받은 [`PowerWatch`]를 드롭하면 알림이 멈춥니다. `on_change`는 알림 전용 스레드에서
/// 불리므로 오래 걸리는 일을 하면 안 됩니다(드롭이 그 호출이 끝날 때까지 기다립니다).
/// `on_change`가 패닉하면 그 호출만 버리고 알림은 계속됩니다.
///
/// 창 클래스 등록, 창 생성, 필수 알림 등록 중 하나라도 실패하면 에러를 돌려줍니다.
/// `GUID_ENERGY_SAVER_STATUS`와 절전/재개 알림은 오래된 Windows에서 없을 수 있어 실패해도 무시합니다.
pub fn watch(on_change: Box<dyn Fn(PowerStatus) + Send + 'static>) -> Result<PowerWatch> {
    imp::watch(on_change).map(|inner| PowerWatch { _inner: inner })
}

/// [`watch`]의 구독 핸들. 드롭하면 구독을 끊고 알림 스레드를 정리합니다.
#[derive(Debug)]
pub struct PowerWatch {
    /// 드롭될 때 알림 스레드를 멈추려고만 들고 있습니다.
    _inner: imp::Watch,
}

/// `GetSystemPowerStatus`가 준 원시 값을 [`PowerStatus`]로 바꿉니다.
///
/// - `ACLineStatus`: 0 = 배터리, 1 = AC, 255 = 알 수 없음(AC로 봄).
/// - `BatteryFlag`에 128(시스템 배터리 없음)이 있거나, `BatteryLifePercent`가 255(알 수 없음)이거나
///   100을 넘으면 배터리 %는 `None`.
/// - `SystemStatusFlag & 1`: 배터리 절약 모드.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode(
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
) -> PowerStatus {
    const NO_SYSTEM_BATTERY: u8 = 128;
    let no_battery = battery_flag & NO_SYSTEM_BATTERY != 0;
    PowerStatus {
        on_ac: ac_line_status != 0,
        battery_percent: (!no_battery && battery_life_percent <= 100)
            .then_some(battery_life_percent),
        energy_saver: system_status_flag & 1 != 0,
    }
}

#[cfg(windows)]
mod imp {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::mpsc;
    use std::thread::{self, JoinHandle};

    use catchup_core::PowerStatus;
    use windows::Win32::Foundation::{
        ERROR_CLASS_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Power::{
        GetSystemPowerStatus, HPOWERNOTIFY, POWERBROADCAST_SETTING,
        RegisterPowerSettingNotification, RegisterSuspendResumeNotification, SYSTEM_POWER_STATUS,
        UnregisterPowerSettingNotification, UnregisterSuspendResumeNotification,
    };
    use windows::Win32::System::SystemServices::{
        GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_POWER_SAVING_STATUS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow,
        DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, HWND_MESSAGE, MSG,
        PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC, PBT_POWERSETTINGCHANGE, PostMessageW,
        PostQuitMessage, RegisterClassExW, SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE,
        WM_APP, WM_POWERBROADCAST, WNDCLASSEXW,
    };
    use windows::core::{GUID, PCWSTR, w};

    use crate::{PlatformError, Result, os_err};

    /// `GUID_ENERGY_SAVER_STATUS` {550E8400-E29B-41D4-A716-446655440000} (winnt.h, SDK 10.0.22621+).
    /// `windows` 0.62에는 이 상수가 없어서 직접 적습니다. 값은 `ENERGY_SAVER_STATUS` DWORD입니다.
    const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);
    /// `ENERGY_SAVER_STATUS::ENERGY_SAVER_OFF`. 1(STANDARD), 2(HIGH_SAVINGS)는 켜짐입니다.
    const ENERGY_SAVER_OFF: u32 = 0;
    /// 드롭이 알림 스레드에 보내는 종료 요청.
    const WM_STOP_WATCH: u32 = WM_APP + 1;
    const CLASS_NAME: PCWSTR = w!("CatchupPowerWatch");

    pub fn status() -> Result<PowerStatus> {
        let mut raw = SYSTEM_POWER_STATUS::default();
        // SAFETY: `raw`는 이 스택 프레임이 가진 올바른 크기의 출력 버퍼입니다.
        unsafe { GetSystemPowerStatus(&mut raw) }
            .map_err(|e| os_err("GetSystemPowerStatus", &e))?;
        Ok(super::decode(
            raw.ACLineStatus,
            raw.BatteryFlag,
            raw.BatteryLifePercent,
            raw.SystemStatusFlag,
        ))
    }

    /// 알림 스레드와 그 창. `hwnd`는 스레드 사이로 넘기려고 정수로 들고 있습니다.
    #[derive(Debug)]
    pub struct Watch {
        hwnd: isize,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // 스레드가 이미 끝났으면 창도 없어서 PostMessageW가 실패합니다. 그래도 join은 바로 끝납니다.
            // SAFETY: 창 핸들 값만 넘깁니다. 이미 파괴된 창이면 실패를 돌려줄 뿐입니다.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(self.hwnd as *mut _)),
                    WM_STOP_WATCH,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
            if let Some(thread) = self.thread.take() {
                // on_change 안에서 핸들을 드롭하면 자기 자신을 join하게 되므로 건너뜁니다.
                // 그 경우 스레드는 위 종료 메시지를 받고 스스로 정리합니다.
                if thread.thread().id() != thread::current().id() {
                    let _ = thread.join();
                }
            }
        }
    }

    pub fn watch(on_change: Box<dyn Fn(PowerStatus) + Send + 'static>) -> Result<Watch> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<isize>>();
        let thread = thread::Builder::new()
            .name("catchup-power-watch".into())
            .spawn(move || run(on_change, &ready_tx))
            .map_err(|e| PlatformError::Os(format!("전원 알림 스레드를 만들지 못했습니다: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(hwnd)) => Ok(Watch {
                hwnd,
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(PlatformError::Os(
                    "전원 알림 스레드가 준비 전에 끝났습니다".into(),
                ))
            }
        }
    }

    /// 창 프로시저가 `GWLP_USERDATA`로 찾아가는 알림 스레드의 상태. 그 스레드에서만 씁니다.
    struct WatchState {
        on_change: Box<dyn Fn(PowerStatus) + Send>,
        last: Cell<Option<PowerStatus>>,
        /// `GUID_POWER_SAVING_STATUS`의 마지막 값(켜짐 여부).
        power_saving: Cell<bool>,
        /// `GUID_ENERGY_SAVER_STATUS`의 마지막 값(켜짐 여부).
        energy_saver: Cell<bool>,
    }

    impl WatchState {
        /// 지금 상태를 다시 읽고, 직전에 보낸 값과 다르면 `on_change`를 부릅니다.
        fn refresh(&self) {
            let Ok(mut now) = status() else {
                return;
            };
            now.energy_saver |= self.power_saving.get() || self.energy_saver.get();
            if self.last.get() == Some(now) {
                return;
            }
            self.last.set(Some(now));
            // 창 프로시저(extern "system") 밖으로 패닉이 풀려 나가면 프로세스가 중단되므로 여기서 막습니다.
            let _ = catch_unwind(AssertUnwindSafe(|| (self.on_change)(now)));
        }

        /// `PBT_POWERSETTINGCHANGE`가 실어 온 값 중 절전 관련 값을 기억합니다.
        fn apply_setting(&self, setting: &GUID, value: u32) {
            if *setting == GUID_POWER_SAVING_STATUS {
                self.power_saving.set(value != 0);
            } else if *setting == GUID_ENERGY_SAVER_STATUS {
                self.energy_saver.set(value != ENERGY_SAVER_OFF);
            }
        }
    }

    /// 알림 스레드 본문. 준비 결과를 `ready`로 알리고, 종료 요청을 받을 때까지 메시지를 돌립니다.
    fn run(on_change: Box<dyn Fn(PowerStatus) + Send>, ready: &mpsc::Sender<Result<isize>>) {
        let state = Box::new(WatchState {
            on_change,
            last: Cell::new(None),
            power_saving: Cell::new(false),
            energy_saver: Cell::new(false),
        });

        let hwnd = match create_window() {
            Ok(hwnd) => hwnd,
            Err(err) => {
                let _ = ready.send(Err(err));
                return;
            }
        };
        // SAFETY: `hwnd`는 이 스레드가 방금 만든 창입니다. `state`는 아래에서 창을 파괴하고
        // 포인터를 지운 뒤에야 드롭되므로, 창 프로시저가 보는 동안 살아 있습니다.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, std::ptr::from_ref(&*state) as isize) };

        let mut notify = Notifications::default();
        if let Err(err) = notify.register(hwnd) {
            notify.unregister();
            destroy_window(hwnd);
            let _ = ready.send(Err(err));
            return;
        }
        let _ = ready.send(Ok(hwnd.0 as isize));
        state.refresh();

        let mut msg = MSG::default();
        loop {
            // SAFETY: `msg`는 올바른 출력 버퍼입니다. 이 스레드의 모든 메시지를 받습니다.
            let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            // 0 = WM_QUIT, -1 = 에러. 둘 다 정리하고 끝냅니다.
            if got.0 == 0 || got.0 == -1 {
                break;
            }
            // SAFETY: `GetMessageW`가 채운 메시지를 그대로 넘깁니다.
            unsafe { DispatchMessageW(&msg) };
        }

        notify.unregister();
        destroy_window(hwnd);
        drop(state);
    }

    /// 이 스레드가 등록한 전원 알림 핸들.
    #[derive(Default)]
    struct Notifications {
        settings: Vec<HPOWERNOTIFY>,
        suspend_resume: Option<HPOWERNOTIFY>,
    }

    impl Notifications {
        fn register(&mut self, hwnd: HWND) -> Result<()> {
            let recipient = HANDLE(hwnd.0);
            for (guid, required) in [
                (GUID_ACDC_POWER_SOURCE, true),
                (GUID_BATTERY_PERCENTAGE_REMAINING, true),
                (GUID_POWER_SAVING_STATUS, true),
                // Windows 11 22H2 이전에는 없는 설정이라 실패해도 넘어갑니다.
                (GUID_ENERGY_SAVER_STATUS, false),
            ] {
                // SAFETY: `recipient`는 이 스레드의 살아 있는 창이고, GUID는 스택의 값을 빌려 줍니다.
                match unsafe {
                    RegisterPowerSettingNotification(recipient, &guid, DEVICE_NOTIFY_WINDOW_HANDLE)
                } {
                    Ok(handle) => self.settings.push(handle),
                    Err(_) if !required => {}
                    Err(err) => return Err(os_err("RegisterPowerSettingNotification", &err)),
                }
            }
            // 메시지 전용 창은 브로드캐스트(PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC)를 받지
            // 못하므로 절전/재개 알림을 이 창으로 따로 등록합니다. 없어도 위 설정 알림으로 충분해서 무시합니다.
            // SAFETY: 위와 같습니다.
            self.suspend_resume = unsafe {
                RegisterSuspendResumeNotification(recipient, DEVICE_NOTIFY_WINDOW_HANDLE)
            }
            .ok();
            Ok(())
        }

        fn unregister(&mut self) {
            for handle in self.settings.drain(..) {
                // SAFETY: `RegisterPowerSettingNotification`이 준 핸들을 한 번만 해제합니다.
                let _ = unsafe { UnregisterPowerSettingNotification(handle) };
            }
            if let Some(handle) = self.suspend_resume.take() {
                // SAFETY: `RegisterSuspendResumeNotification`이 준 핸들을 한 번만 해제합니다.
                let _ = unsafe { UnregisterSuspendResumeNotification(handle) };
            }
        }
    }

    fn create_window() -> Result<HWND> {
        // SAFETY: NULL 이름은 이 프로세스의 실행 파일 모듈을 뜻합니다.
        let instance =
            unsafe { GetModuleHandleW(None) }.map_err(|e| os_err("GetModuleHandleW", &e))?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // SAFETY: `class`는 올바르게 채운 구조체이고 클래스 이름은 정적 상수입니다.
        if unsafe { RegisterClassExW(&class) } == 0 {
            let err = windows::core::Error::from_thread();
            // 다른 watch가 이미 등록했으면 그대로 씁니다. 클래스는 프로세스가 끝날 때까지 둡니다.
            if err.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                return Err(os_err("RegisterClassExW", &err));
            }
        }
        // SAFETY: 위에서 등록한 클래스로 보이지 않는 메시지 전용 창을 만듭니다.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS_NAME,
                w!("Catchup power watch"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
        }
        .map_err(|e| os_err("CreateWindowExW", &e))
    }

    fn destroy_window(hwnd: HWND) {
        // SAFETY: 이 스레드가 만든 창입니다. 파괴 전에 상태 포인터를 지워 창 프로시저가
        // 곧 드롭될 상태를 보지 않게 합니다.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
    }

    extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_POWERBROADCAST => {
                // SAFETY: `GWLP_USERDATA`에는 `run`이 넣은 `WatchState` 포인터나 0만 들어갑니다.
                // 상태는 포인터를 0으로 지운 뒤에만 드롭되고, 이 창 프로시저는 같은 스레드에서만 불립니다.
                let state = unsafe {
                    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WatchState).as_ref()
                };
                if let Some(state) = state {
                    match wparam.0 as u32 {
                        PBT_POWERSETTINGCHANGE => {
                            let setting = lparam.0 as *const POWERBROADCAST_SETTING;
                            if !setting.is_null() {
                                // SAFETY: `PBT_POWERSETTINGCHANGE`의 lParam은 이 메시지를 처리하는 동안
                                // 유효한 `POWERBROADCAST_SETTING`이고, `Data`에는 `DataLength` 바이트가
                                // 이어집니다. 4바이트 이상일 때만 DWORD를 정렬 없이 읽습니다.
                                let (guid, value) = unsafe {
                                    let guid = (*setting).PowerSetting;
                                    let value = ((*setting).DataLength as usize
                                        >= std::mem::size_of::<u32>())
                                    .then(|| {
                                        (&raw const (*setting).Data).cast::<u32>().read_unaligned()
                                    });
                                    (guid, value)
                                };
                                if let Some(value) = value {
                                    state.apply_setting(&guid, value);
                                }
                            }
                            state.refresh();
                        }
                        PBT_APMPOWERSTATUSCHANGE | PBT_APMRESUMEAUTOMATIC => state.refresh(),
                        _ => {}
                    }
                }
                LRESULT(1)
            }
            WM_STOP_WATCH => {
                // SAFETY: 이 스레드의 메시지 루프에 WM_QUIT를 넣을 뿐입니다.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            // SAFETY: 받은 인자를 그대로 기본 창 프로시저에 넘깁니다.
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use catchup_core::PowerStatus;

    use crate::{PlatformError, Result};

    #[derive(Debug)]
    pub struct Watch;

    pub fn status() -> Result<PowerStatus> {
        Err(PlatformError::Unsupported)
    }

    pub fn watch(on_change: Box<dyn Fn(PowerStatus) + Send + 'static>) -> Result<Watch> {
        let _ = on_change;
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_reads_ac_and_unknown_as_ac() {
        assert!(decode(1, 0, 80, 0).on_ac);
        assert!(decode(255, 0, 80, 0).on_ac);
        assert!(!decode(0, 0, 80, 0).on_ac);
    }

    #[test]
    fn decode_battery_percent() {
        assert_eq!(decode(0, 0, 57, 0).battery_percent, Some(57));
        assert_eq!(decode(0, 8, 100, 0).battery_percent, Some(100)); // 충전 중
        assert_eq!(decode(1, 128, 0, 0).battery_percent, None); // 시스템 배터리 없음
        assert_eq!(decode(1, 255, 255, 0).battery_percent, None); // 알 수 없음
        assert_eq!(decode(0, 0, 255, 0).battery_percent, None);
        assert_eq!(decode(0, 0, 101, 0).battery_percent, None);
    }

    #[test]
    fn decode_battery_saver_flag() {
        assert!(decode(0, 0, 50, 1).energy_saver);
        assert!(!decode(0, 0, 50, 0).energy_saver);
        // 다른 비트는 무시합니다.
        assert!(!decode(0, 0, 50, 2).energy_saver);
    }

    #[cfg(not(windows))]
    #[test]
    fn stubs_are_unsupported() {
        use crate::PlatformError;
        assert!(matches!(status(), Err(PlatformError::Unsupported)));
        assert!(matches!(
            watch(Box::new(|_| {})),
            Err(PlatformError::Unsupported)
        ));
    }

    #[cfg(windows)]
    mod windows {
        use std::sync::mpsc;
        use std::time::Duration;

        use super::super::*;

        const TIMEOUT: Duration = Duration::from_secs(5);

        fn start() -> (PowerWatch, mpsc::Receiver<PowerStatus>) {
            let (tx, rx) = mpsc::channel();
            let watch = watch(Box::new(move |s| {
                let _ = tx.send(s);
            }))
            .expect("watch가 시작돼야 합니다");
            (watch, rx)
        }

        #[test]
        fn status_reports_a_sane_value() {
            let s = status().expect("GetSystemPowerStatus는 실패하지 않아야 합니다");
            if let Some(p) = s.battery_percent {
                assert!(p <= 100, "battery_percent = {p}");
            }
            if s.battery_percent.is_none() {
                // 배터리가 없는 데스크톱(CI 포함)은 AC로 보여야 합니다.
                assert!(s.on_ac, "배터리가 없는데 AC가 아니라고 합니다: {s:?}");
            }
            println!("이 PC의 전원 상태: {s:?}");
        }

        #[test]
        fn watch_delivers_the_initial_status_and_drops_cleanly() {
            let (watch, rx) = start();
            let first = rx
                .recv_timeout(TIMEOUT)
                .expect("첫 상태가 제한 시간 안에 와야 합니다");
            let now = status().expect("status");
            assert_eq!(first.on_ac, now.on_ac);
            assert_eq!(
                first.battery_percent.is_some(),
                now.battery_percent.is_some()
            );
            // 에너지 절약 값이 늦게 도착해 한 번 더 올 수 있으니 잠깐 모았다가 보여 줍니다.
            let mut last = first;
            while let Ok(s) = rx.recv_timeout(Duration::from_millis(300)) {
                last = s;
            }
            println!("watch 첫 상태: {first:?}, 정착한 상태: {last:?}");
            drop(watch);
            // 드롭 뒤에는 콜백(과 그 안의 Sender)이 정리돼 채널이 끊겨야 합니다.
            assert!(matches!(
                rx.recv_timeout(TIMEOUT),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ));
        }

        #[test]
        fn two_watches_drop_back_to_back() {
            let (a, rx_a) = start();
            let (b, rx_b) = start();
            rx_a.recv_timeout(TIMEOUT).expect("a의 첫 상태");
            rx_b.recv_timeout(TIMEOUT).expect("b의 첫 상태");
            drop(a);
            drop(b);
            // 클래스가 이미 등록된 상태에서도 다시 시작할 수 있어야 합니다.
            let (c, rx_c) = start();
            rx_c.recv_timeout(TIMEOUT).expect("c의 첫 상태");
            drop(c);
        }

        #[test]
        fn watch_drops_from_another_thread() {
            let (watch, rx) = start();
            rx.recv_timeout(TIMEOUT).expect("첫 상태");
            std::thread::spawn(move || drop(watch))
                .join()
                .expect("다른 스레드에서 드롭해도 패닉하지 않아야 합니다");
        }

        #[test]
        fn watch_survives_a_panicking_callback() {
            let (tx, rx) = mpsc::channel();
            let watch = watch(Box::new(move |s| {
                let _ = tx.send(s);
                panic!("콜백 패닉");
            }))
            .expect("watch");
            rx.recv_timeout(TIMEOUT).expect("첫 상태");
            drop(watch);
        }
    }
}
