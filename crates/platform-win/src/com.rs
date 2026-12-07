//! COM 초기화 가드.

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};

use crate::{PlatformError, Result, os_err};

/// 이 호출에서 `CoInitializeEx`가 성공했을 때만 Drop에서 `CoUninitialize`를 부릅니다.
pub(crate) struct ComGuard {
    owns: bool,
}

impl ComGuard {
    /// 호출 스레드를 STA로 초기화합니다. 이미 MTA로 초기화된 스레드면 그대로 씁니다.
    pub(crate) fn init() -> Result<Self> {
        Self::init_inner(false)
    }

    /// 호출 스레드를 STA로 초기화합니다. 이미 MTA인 스레드면 에러입니다(셸 대화 상자는 STA가 필요).
    pub(crate) fn init_sta() -> Result<Self> {
        Self::init_inner(true)
    }

    fn init_inner(require_sta: bool) -> Result<Self> {
        // SAFETY: 예약 인자는 None이고, 성공(S_OK/S_FALSE)하면 Drop에서 짝이 맞는 CoUninitialize를 부릅니다.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr.is_ok() {
            Ok(Self { owns: true })
        } else if hr == RPC_E_CHANGED_MODE {
            if require_sta {
                Err(PlatformError::Os(
                    "이미 MTA로 초기화된 스레드에서는 쓸 수 없습니다".into(),
                ))
            } else {
                // 이미 MTA로 초기화된 스레드입니다. 그대로 쓰고 정리하지 않습니다.
                Ok(Self { owns: false })
            }
        } else {
            Err(os_err(
                "CoInitializeEx",
                &windows::core::Error::from_hresult(hr),
            ))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.owns {
            // SAFETY: 같은 스레드에서 성공한 CoInitializeEx 한 번과 짝을 이룹니다.
            unsafe { CoUninitialize() };
        }
    }
}
