//! 네이티브 대화 상자.

use std::path::PathBuf;

use crate::Result;

/// 폴더 선택 대화 상자(`IFileOpenDialog`, `FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM`)를 띄웁니다.
///
/// - `owner_hwnd`는 대화 상자를 소유할 창의 핸들입니다. 대화 상자가 열려 있는 동안 그 창은 비활성화됩니다.
///   0이면 소유 창 없이 띄웁니다.
/// - 대화 상자를 닫을 때까지 돌아오지 않습니다. 호출 스레드를 COM STA로 초기화하므로, UI 메인 스레드가
///   아닌 전용 스레드에서 부르세요. 이미 MTA로 초기화된 스레드에서는 에러를 냅니다.
/// - 사용자가 취소하면 `Ok(None)`, 고르면 파일 시스템 경로를 돌려줍니다.
pub fn pick_folder(owner_hwnd: isize) -> Result<Option<PathBuf>> {
    imp::pick_folder(owner_hwnd)
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;

    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::HRESULT;

    use crate::com::ComGuard;
    use crate::{PlatformError, Result, os_err};

    pub fn pick_folder(owner_hwnd: isize) -> Result<Option<PathBuf>> {
        let _com = ComGuard::init_sta()?;

        // SAFETY: STA로 초기화된 스레드에서 표준 CLSID로 in-proc 객체를 만듭니다.
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| os_err("CoCreateInstance(FileOpenDialog)", &e))?;

        // SAFETY: `dialog`는 위에서 만든 유효한 COM 객체입니다.
        let options = unsafe { dialog.GetOptions() }.map_err(|e| os_err("GetOptions", &e))?;
        // SAFETY: 위와 같습니다. 플래그는 공식 상수의 조합입니다.
        unsafe { dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM) }
            .map_err(|e| os_err("SetOptions", &e))?;

        let owner = (owner_hwnd != 0).then_some(HWND(owner_hwnd as *mut core::ffi::c_void));
        // SAFETY: 소유 창 핸들은 호출자가 넘긴 값이며, 잘못된 핸들이어도 Show는 에러를 낼 뿐입니다.
        // 대화 상자가 닫힐 때까지 이 스레드에서 모달 메시지 루프를 돕니다.
        match unsafe { dialog.Show(owner) } {
            Ok(()) => {}
            Err(err) if err.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(None),
            Err(err) => return Err(os_err("IFileDialog::Show", &err)),
        }

        // SAFETY: Show가 성공했으므로 결과 항목이 있습니다.
        let item = unsafe { dialog.GetResult() }.map_err(|e| os_err("GetResult", &e))?;
        // SAFETY: `item`은 유효한 IShellItem입니다. 돌려받은 문자열은 아래에서 CoTaskMemFree로 한 번만 해제합니다.
        let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
            .map_err(|e| os_err("GetDisplayName", &e))?;
        if name.is_null() {
            return Err(PlatformError::Os(
                "GetDisplayName이 빈 문자열을 돌려줬습니다".into(),
            ));
        }
        // SAFETY: `name`은 셸이 할당한 NUL 종료 UTF-16 문자열입니다.
        let path = unsafe { name.to_string() };
        // SAFETY: 셸이 CoTaskMemAlloc으로 할당한 문자열이고 더는 쓰지 않습니다.
        unsafe { CoTaskMemFree(Some(name.0.cast_const().cast())) };
        let path = path.map_err(|_| PlatformError::Os("폴더 경로를 읽을 수 없습니다".into()))?;
        Ok(Some(PathBuf::from(path)))
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    use crate::{PlatformError, Result};

    pub fn pick_folder(_owner_hwnd: isize) -> Result<Option<PathBuf>> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(all(test, windows))]
mod manual_tests {
    /// 실제 대화 상자를 띄웁니다. 직접 돌리려면:
    /// `cargo test -p catchup-platform-win -- --ignored pick_folder --nocapture`
    /// 폴더를 고르면 경로를, 취소하면 `None`을 출력합니다.
    #[test]
    #[ignore = "폴더 선택 대화 상자를 띄웁니다"]
    fn pick_folder_shows_dialog() {
        let picked = std::thread::spawn(|| super::pick_folder(0))
            .join()
            .unwrap()
            .unwrap();
        println!("picked: {picked:?}");
    }
}
