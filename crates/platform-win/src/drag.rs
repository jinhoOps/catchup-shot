//! 파일 드래그 아웃. 탐색기에서 파일을 끄는 것과 같은 셸 데이터 객체(CF_HDROP 포함)를 써서
//! 카카오톡, 슬랙 같은 앱에 그대로 놓을 수 있게 합니다.

use std::path::Path;

use crate::{PlatformError, Result};

/// 드래그가 끝난 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragOutcome {
    /// 어딘가에 놓였습니다(복사).
    Dropped,
    /// 사용자가 취소했거나 놓을 수 없는 곳에서 놓았습니다.
    Cancelled,
}

/// `path` 파일 하나를 끌기 시작하고, 놓거나 취소할 때까지 기다립니다.
///
/// # 전제 조건
/// - **OLE가 초기화된 STA UI 스레드**(Tauri 메인 스레드, tao가 `OleInitialize`를 이미 불렀음)에서
///   불러야 합니다. 다른 스레드에서 부르면 `SHDoDragDrop`이 실패합니다.
/// - **마우스 왼쪽 버튼이 눌린 동안** 불러야 합니다. 버튼이 이미 떼어진 뒤에 부르면 셸 드롭 소스가
///   곧바로 그 자리에 놓은 것으로 처리합니다.
/// - 이 함수는 드래그가 끝날 때까지 돌아오지 않습니다(OLE가 자체 모달 메시지 루프를 돌립니다).
///
/// # 동작
/// - `hwnd`는 드래그를 시작한 창의 핸들입니다.
/// - `path`는 존재하는 파일의 절대 경로여야 합니다. 아니면 OLE를 건드리기 전에 `InvalidInput`을 돌려줍니다.
/// - 데이터 객체와 드롭 소스, 드래그 이미지(파일 썸네일)는 셸이 만듭니다. 탐색기에서 끄는 것과 같습니다.
/// - 원본 파일은 옮기지 않습니다. 허용하는 효과는 복사(`DROPEFFECT_COPY`)뿐입니다.
pub fn start_file_drag(hwnd: isize, path: &Path) -> Result<DragOutcome> {
    start_files_drag(hwnd, &[path])
}

/// 여러 파일을 한 번에 끌기 시작합니다. 탐색기에서 여러 파일을 골라 끄는 것과 같고, 파일들이 서로 다른
/// 폴더에 있어도 됩니다. 전제 조건과 동작은 [`start_file_drag`]와 같습니다. 빈 목록은 `InvalidInput`입니다.
pub fn start_files_drag(hwnd: isize, paths: &[&Path]) -> Result<DragOutcome> {
    if paths.is_empty() {
        return Err(PlatformError::InvalidInput("끌 파일이 없습니다"));
    }
    for path in paths {
        if !path.is_absolute() {
            return Err(PlatformError::InvalidInput("절대 경로가 아닙니다"));
        }
        if !path.is_file() {
            return Err(PlatformError::InvalidInput("파일이 없습니다"));
        }
    }
    imp::start_files_drag(hwnd, paths)
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, HWND};
    use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
    use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_DataObject, IShellItemArray, SHCreateShellItemArrayFromIDLists, SHParseDisplayName,
    };
    use windows::core::{HRESULT, HSTRING, Interface};

    use super::DragOutcome;
    use crate::{Result, os_err};

    // `windows`의 `SHDoDragDrop` 래퍼는 성공 HRESULT(DRAGDROP_S_DROP / DRAGDROP_S_CANCEL)를 지워 버리므로
    // 원래 시그니처로 직접 선언합니다.
    windows::core::link!("shell32.dll" "system" fn SHDoDragDrop(
        hwnd: HWND,
        pdata: *mut core::ffi::c_void,
        pdsrc: *mut core::ffi::c_void,
        dweffect: DROPEFFECT,
        pdweffect: *mut DROPEFFECT
    ) -> HRESULT);

    /// `SHParseDisplayName`이 돌려준 절대 PIDL. 놓을 때 `CoTaskMemFree`로 풉니다.
    struct Pidl(*mut ITEMIDLIST);

    impl Drop for Pidl {
        fn drop(&mut self) {
            // SAFETY: 셸이 CoTaskMemAlloc으로 할당해 우리에게 넘긴 PIDL이고, 한 번만 풉니다.
            unsafe { CoTaskMemFree(Some(self.0.cast_const().cast())) };
        }
    }

    fn parse(path: &Path) -> Result<Pidl> {
        let wide = HSTRING::from(path);
        let mut pidl: *mut ITEMIDLIST = core::ptr::null_mut();
        // SAFETY: `wide`는 호출 동안 살아 있는 NUL 종료 문자열이고 바인드 컨텍스트와 속성 출력은 쓰지 않습니다.
        unsafe { SHParseDisplayName(&wide, None, &raw mut pidl, 0, None) }
            .map_err(|e| os_err("SHParseDisplayName", &e))?;
        Ok(Pidl(pidl))
    }

    pub fn start_files_drag(hwnd: isize, paths: &[&Path]) -> Result<DragOutcome> {
        let pidls = paths.iter().map(|p| parse(p)).collect::<Result<Vec<_>>>()?;
        let raw: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| p.0.cast_const()).collect();
        // 절대 PIDL 배열이라 항목들의 부모 폴더가 서로 달라도 됩니다(공통 부모는 바탕 화면).
        // SAFETY: `raw`의 PIDL은 `pidls`가 이 함수 끝까지 쥐고 있는 유효한 절대 PIDL입니다.
        let items: IShellItemArray = unsafe { SHCreateShellItemArrayFromIDLists(&raw) }
            .map_err(|e| os_err("SHCreateShellItemArrayFromIDLists", &e))?;
        // SAFETY: `items`는 유효한 셸 항목 배열이고 BHID 상수는 정적 GUID입니다.
        let data: IDataObject = unsafe { items.BindToHandler(None, &BHID_DataObject) }
            .map_err(|e| os_err("IShellItemArray::BindToHandler(BHID_DataObject)", &e))?;

        let mut effect = DROPEFFECT_NONE;
        // SAFETY: `data`는 이 호출이 끝날 때까지 우리가 참조를 쥐고 있는 유효한 IDataObject이고,
        // 드롭 소스는 NULL(셸 기본값)입니다. `effect`는 이 스택 프레임의 유효한 출력 위치입니다.
        // 호출 스레드가 OLE STA라는 것은 공개 함수의 전제 조건입니다.
        let hr = unsafe {
            SHDoDragDrop(
                HWND(hwnd as *mut core::ffi::c_void),
                data.as_raw(),
                core::ptr::null_mut(),
                DROPEFFECT_COPY,
                &raw mut effect,
            )
        };

        if hr == DRAGDROP_S_DROP {
            Ok(DragOutcome::Dropped)
        } else if hr == DRAGDROP_S_CANCEL || hr.is_ok() {
            Ok(DragOutcome::Cancelled)
        } else {
            Err(os_err(
                "SHDoDragDrop",
                &windows::core::Error::from_hresult(hr),
            ))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    use super::DragOutcome;
    use crate::{PlatformError, Result};

    pub fn start_files_drag(_hwnd: isize, _paths: &[&Path]) -> Result<DragOutcome> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 실제 드래그는 마우스 입력과 드롭 대상 앱이 필요해 자동화할 수 없습니다.
    // 여기서는 OLE를 건드리기 전의 입력 검증만 확인합니다.

    #[test]
    fn missing_file_is_rejected_before_any_ole_call() {
        let missing = std::env::temp_dir().join("catchup-platform-win-test-missing-7f3a.png");
        assert!(!missing.exists());
        assert!(matches!(
            start_file_drag(0, &missing),
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[test]
    fn relative_path_is_rejected() {
        assert!(matches!(
            start_file_drag(0, Path::new("relative.png")),
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[test]
    fn empty_list_and_any_missing_file_are_rejected() {
        assert!(matches!(
            start_files_drag(0, &[]),
            Err(PlatformError::InvalidInput(_))
        ));
        let here = std::env::current_exe().unwrap();
        let missing = std::env::temp_dir().join("catchup-platform-win-test-missing-7f3a.png");
        assert!(matches!(
            start_files_drag(0, &[here.as_path(), missing.as_path()]),
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[test]
    fn directory_is_rejected() {
        assert!(matches!(
            start_file_drag(0, &std::env::temp_dir()),
            Err(PlatformError::InvalidInput(_))
        ));
    }
}
