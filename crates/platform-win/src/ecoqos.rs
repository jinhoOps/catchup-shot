//! 무거운 작업 스레드에 EcoQoS(전력 효율 모드)를 겁니다(CLAUDE.md §4-2, M4).
//!
//! `SetThreadInformation(ThreadPowerThrottling)`에 `THREAD_POWER_THROTTLING_EXECUTION_SPEED`를 켜면
//! Windows가 그 스레드를 효율 코어와 낮은 클럭 쪽으로 보냅니다. 스레드 우선순위는 바꾸지 않습니다.

use crate::Result;

/// 지금 스레드를 EcoQoS로 돌립니다(효율 코어 우선, 낮은 클럭). OCR 워커 스레드가 시작할 때 부릅니다.
///
/// 스레드 전원 조절을 모르는 Windows(1709 이전)는 `ERROR_INVALID_PARAMETER`나 `ERROR_NOT_SUPPORTED`를
/// 돌려주는데, 이 둘은 "지원 안 함"으로 보고 아무 일 없이 `Ok(())`를 돌려줍니다. 다른 OS에서는
/// [`crate::PlatformError::Unsupported`]입니다.
pub fn enable_for_current_thread() -> Result<()> {
    imp::enable_for_current_thread()
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED};
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION,
        THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
        ThreadPowerThrottling,
    };

    use crate::{Result, os_err};

    pub fn enable_for_current_thread() -> Result<()> {
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        // SAFETY: `GetCurrentThread`는 닫을 필요 없는 의사 핸들입니다. 입력 버퍼는 스택의
        // `THREAD_POWER_THROTTLING_STATE` 하나이고 크기를 정확히 넘깁니다.
        let result = unsafe {
            SetThreadInformation(
                GetCurrentThread(),
                ThreadPowerThrottling,
                (&raw const state).cast(),
                std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
            )
        };
        match result {
            Ok(()) => Ok(()),
            Err(err)
                if err.code() == ERROR_INVALID_PARAMETER.to_hresult()
                    || err.code() == ERROR_NOT_SUPPORTED.to_hresult() =>
            {
                Ok(())
            }
            Err(err) => Err(os_err("SetThreadInformation(ThreadPowerThrottling)", &err)),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::{PlatformError, Result};

    pub fn enable_for_current_thread() -> Result<()> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(windows))]
    #[test]
    fn stub_is_unsupported() {
        assert!(matches!(
            super::enable_for_current_thread(),
            Err(crate::PlatformError::Unsupported)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn enables_execution_speed_throttling_on_a_worker_thread() {
        use windows::Win32::System::Threading::{
            GetCurrentThread, GetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION,
            THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
            ThreadPowerThrottling,
        };

        fn read_back() -> windows::core::Result<THREAD_POWER_THROTTLING_STATE> {
            let mut state = THREAD_POWER_THROTTLING_STATE {
                Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
                ..Default::default()
            };
            // SAFETY: 의사 핸들과, 크기를 정확히 넘기는 스택의 출력 버퍼입니다.
            unsafe {
                GetThreadInformation(
                    GetCurrentThread(),
                    ThreadPowerThrottling,
                    (&raw mut state).cast(),
                    std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
                )
            }?;
            Ok(state)
        }

        std::thread::spawn(|| {
            super::enable_for_current_thread().expect("EcoQoS를 켤 수 있어야 합니다");
            match read_back() {
                Ok(state) => {
                    println!("ThreadPowerThrottling: {state:?}");
                    assert_ne!(
                        state.ControlMask & THREAD_POWER_THROTTLING_EXECUTION_SPEED,
                        0
                    );
                    assert_ne!(state.StateMask & THREAD_POWER_THROTTLING_EXECUTION_SPEED, 0);
                }
                // 오래된 빌드는 GetThreadInformation(ThreadPowerThrottling)을 모를 수 있습니다.
                Err(err) => println!("되읽기를 지원하지 않아 건너뜁니다: {err}"),
            }
        })
        .join()
        .expect("워커 스레드가 패닉하지 않아야 합니다");
    }
}
