//! 셸 연동: 탐색기에서 파일 보기([`reveal`]), 기본 브라우저로 웹 링크 열기([`open_url`]),
//! 관리자 권한으로 프로그램 실행([`run_elevated`]).

use std::path::Path;

use crate::{PlatformError, Result};

/// 탐색기에서 파일이 있는 폴더를 열고 그 파일을 선택합니다. 이미 열린 창이 있으면 재사용합니다.
///
/// 아무 스레드에서나 불러도 됩니다(Tauri async 커맨드, `spawn_blocking` 스레드 등). 호출 스레드에
/// COM이 초기화돼 있지 않으면 이 호출 동안만 STA로 초기화했다가 정리합니다.
/// 경로가 없거나 셸이 해석할 수 없으면 `PlatformError::Os`를 돌려줍니다.
pub fn reveal(path: &Path) -> Result<()> {
    imp::reveal(path)
}

/// `https://` 링크를 기본 브라우저로 엽니다(온보딩의 "GitHub에 별 주기" 버튼 등).
///
/// 셸에 임의 명령이나 파일을 넘기지 않도록 `https://`로 시작하고 호스트가 있으며 공백·제어 문자가 없는
/// 링크만 받습니다. 그 밖에는 [`PlatformError::InvalidInput`]입니다. 아무 스레드에서나 불러도 됩니다.
/// Windows가 아니면 [`PlatformError::Unsupported`].
pub fn open_url(url: &str) -> Result<()> {
    check_https_url(url)?;
    imp::open_url(url)
}

/// 이미 검증을 마친 셸 URI(`ms-settings:` 등)를 엽니다. 호출자가 허용 목록으로 걸러야 합니다.
pub(crate) fn open_checked_uri(uri: &str) -> Result<()> {
    imp::open_url(uri)
}

/// [`open_url`]이 받는 링크인지 확인합니다.
fn check_https_url(url: &str) -> Result<()> {
    const SCHEME: &str = "https://";
    let rest = url
        .get(..SCHEME.len())
        .filter(|scheme| scheme.eq_ignore_ascii_case(SCHEME))
        .map(|_| &url[SCHEME.len()..])
        .ok_or(PlatformError::InvalidInput(
            "https:// 링크만 열 수 있습니다",
        ))?;
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '"')
    {
        return Err(PlatformError::InvalidInput(
            "링크에 공백이나 제어 문자가 있습니다",
        ));
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || host.starts_with(['@', ':']) {
        return Err(PlatformError::InvalidInput("링크에 호스트가 없습니다"));
    }
    Ok(())
}

/// `program`을 관리자 권한으로 실행하고(UAC 확인 창 한 번), 끝날 때까지 기다려 종료 코드를 돌려줍니다.
///
/// 창은 숨깁니다(`SW_HIDE`).
///
/// **프로세스가 끝날 때까지 막히는 호출입니다.** UI 스레드가 아니라 작업 스레드(`spawn_blocking` 등)에서
/// 부르세요. 아무 스레드에서나 불러도 됩니다(COM은 이 호출 동안만 초기화).
///
/// - `program`은 절대 경로여야 합니다(검색 경로로 다른 실행 파일을 고르지 않게). 아니면
///   [`PlatformError::InvalidInput`]. `program`이나 `args`에 NUL 문자가 있어도 `InvalidInput`입니다.
/// - `args`는 명령줄 그대로 넘깁니다. 따옴표 처리는 호출자 몫입니다.
/// - 사용자가 UAC 창에서 "아니요"를 누르면 [`PlatformError::Cancelled`]. UI는 조용히 넘어가면 됩니다.
/// - Windows가 아니면 [`PlatformError::Unsupported`].
pub fn run_elevated(program: &Path, args: &str) -> Result<u32> {
    check_elevated_args(program, args)?;
    imp::run_elevated(program, args)
}

/// `program`을 관리자 권한으로 실행하면서 이름이 `pipe_name`인 명명된 파이프(`\\.\pipe\{pipe_name}`)로
/// 줄 단위 출력(`on_line`)을 받아 종료 코드를 돌려줍니다.
///
/// OCR 언어 팩 설치(`dism.exe` 진행률)에 씁니다.
/// `pipe_name`은 비어 있지 않고 64자 이하이며 ASCII 영숫자·`-`·`_`만 허용합니다.
pub fn run_elevated_with_pipe(
    program: &Path,
    args: &str,
    pipe_name: &str,
    on_line: &mut dyn FnMut(&str),
) -> Result<u32> {
    check_elevated_args(program, args)?;
    check_pipe_name(pipe_name)?;
    imp::run_elevated_with_pipe(program, args, pipe_name, on_line)
}

/// [`run_elevated`]의 인자를 확인합니다.
fn check_elevated_args(program: &Path, args: &str) -> Result<()> {
    if !program.is_absolute() {
        return Err(PlatformError::InvalidInput(
            "실행할 프로그램은 절대 경로여야 합니다",
        ));
    }
    if program.as_os_str().as_encoded_bytes().contains(&0) || args.contains('\0') {
        return Err(PlatformError::InvalidInput("인자에 NUL 문자가 있습니다"));
    }
    Ok(())
}

/// 명명된 파이프 이름의 안전한 문자 집합(영숫자, `-`, `_`)을 확인합니다.
fn check_pipe_name(pipe_name: &str) -> Result<()> {
    if pipe_name.is_empty()
        || pipe_name.len() > 64
        || !pipe_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(PlatformError::InvalidInput(
            "파이프 이름이 올바르지 않습니다",
        ));
    }
    Ok(())
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_CANCELLED, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED,
        HANDLE, WAIT_EVENT, WAIT_OBJECT_0,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND, ReadFile,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, GetExitCodeProcess, INFINITE, ResetEvent, WaitForMultipleObjects,
        WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHOpenFolderAndSelectItems,
        SHParseDisplayName, ShellExecuteExW, ShellExecuteW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};
    use windows::core::{HSTRING, PCWSTR, w};

    use crate::com::ComGuard;
    use crate::{PlatformError, Result, os_err};

    const MAX_LINE_BYTES: usize = 4096;
    const PIPE_BUFFER_BYTES: u32 = 4096;
    const EXIT_DRAIN_WAIT_MS: u32 = 50;

    /// `SHParseDisplayName`이 돌려준 PIDL. Drop에서 `CoTaskMemFree`로 해제합니다.
    struct Pidl(*mut ITEMIDLIST);

    impl Drop for Pidl {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: 셸이 CoTaskMemAlloc으로 할당한 PIDL이고 한 번만 해제합니다.
                unsafe { CoTaskMemFree(Some(self.0.cast_const().cast())) };
            }
        }
    }

    pub fn reveal(path: &Path) -> Result<()> {
        let _com = ComGuard::init()?;
        let wide = HSTRING::from(path);

        let mut pidl = Pidl(std::ptr::null_mut());
        // SAFETY: `wide`는 NUL 종료 문자열이고 `pidl.0`은 유효한 출력 위치입니다. 성공하면 PIDL 소유권은
        // `pidl`로 넘어와 Drop에서 해제됩니다.
        unsafe { SHParseDisplayName(&wide, None, &raw mut pidl.0, 0, None) }
            .map_err(|e| os_err("SHParseDisplayName", &e))?;
        if pidl.0.is_null() {
            return Err(PlatformError::Os(
                "SHParseDisplayName이 빈 PIDL을 돌려줬습니다".into(),
            ));
        }

        // cidl이 0이면 pidlFolder는 선택할 항목 하나를 가리키는 완전한 PIDL이어야 합니다(공식 문서).
        // SAFETY: `pidl.0`은 위에서 얻은 유효한 절대 PIDL이고 이 호출 동안 살아 있습니다.
        unsafe { SHOpenFolderAndSelectItems(pidl.0, None, 0) }
            .map_err(|e| os_err("SHOpenFolderAndSelectItems", &e))
    }

    pub fn open_url(url: &str) -> Result<()> {
        // ShellExecute는 COM이 초기화된 스레드에서 부르라고 문서에 적혀 있습니다.
        let _com = ComGuard::init()?;
        let wide = HSTRING::from(url);
        // SAFETY: 모든 문자열은 이 호출 동안 살아 있는 NUL 종료 문자열입니다. 소유 창은 없습니다.
        let result = unsafe { ShellExecuteW(None, w!("open"), &wide, None, None, SW_SHOWNORMAL) };
        // 32 이하는 실패 코드입니다(Win16 호환 반환값).
        if result.0 as usize <= 32 {
            return Err(PlatformError::Os(format!(
                "ShellExecuteW 실패 (코드 {})",
                result.0 as usize
            )));
        }
        Ok(())
    }

    pub fn run_elevated(program: &Path, args: &str) -> Result<u32> {
        let _com = ComGuard::init()?;
        let process = spawn_elevated(program, args)?;
        wait_process_exit(&process)
    }

    pub fn run_elevated_with_pipe(
        program: &Path,
        args: &str,
        pipe_name: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<u32> {
        let _com = ComGuard::init()?;
        let pipe = create_inbound_pipe(pipe_name)?;
        let io_event = create_manual_event()?;
        let process = spawn_elevated(program, args)?;
        read_pipe_until_exit(&pipe, &io_event, process.0, on_line);
        wait_process_exit(&process)
    }

    fn spawn_elevated(program: &Path, args: &str) -> Result<OwnedHandle> {
        let file = HSTRING::from(program);
        let params = HSTRING::from(args);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        // SAFETY: `info`는 올바르게 채운 구조체이고, 문자열(`file`, `params`, 정적 동사)은 이 호출 동안
        // 살아 있습니다. 성공하면 `hProcess`의 소유권이 우리에게 넘어옵니다.
        if let Err(err) = unsafe { ShellExecuteExW(&mut info) } {
            return Err(if err.code() == ERROR_CANCELLED.to_hresult() {
                PlatformError::Cancelled
            } else {
                os_err("ShellExecuteExW", &err)
            });
        }
        if info.hProcess.is_invalid() {
            return Err(PlatformError::Os(
                "ShellExecuteExW가 프로세스 핸들을 주지 않았습니다".into(),
            ));
        }
        Ok(OwnedHandle(info.hProcess))
    }

    fn wait_process_exit(process: &OwnedHandle) -> Result<u32> {
        // SAFETY: 살아 있는 프로세스 핸들을 기다립니다.
        let waited = unsafe { WaitForSingleObject(process.0, INFINITE) };
        if waited != WAIT_OBJECT_0 {
            return Err(os_err(
                "WaitForSingleObject",
                &windows::core::Error::from_thread(),
            ));
        }
        let mut code = 0u32;
        // SAFETY: 끝난 프로세스의 핸들과 올바른 출력 위치를 넘깁니다.
        unsafe { GetExitCodeProcess(process.0, &mut code) }
            .map_err(|e| os_err("GetExitCodeProcess", &e))?;
        Ok(code)
    }

    pub(super) fn create_inbound_pipe(pipe_name: &str) -> Result<OwnedHandle> {
        let full_name = HSTRING::from(format!(r"\\.\pipe\{pipe_name}"));
        // SAFETY: `full_name`은 이 호출 동안 살아 있는 NUL 종료 문자열입니다. 성공하면 반환된
        // 파이프 핸들은 `OwnedHandle`이 Drop에서 닫습니다.
        let pipe = unsafe {
            CreateNamedPipeW(
                &full_name,
                PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                0,
                PIPE_BUFFER_BYTES,
                0,
                None,
            )
        };
        if pipe.is_invalid() {
            return Err(os_err(
                "CreateNamedPipeW",
                &windows::core::Error::from_thread(),
            ));
        }
        Ok(OwnedHandle(pipe))
    }

    pub(super) fn create_manual_event() -> Result<OwnedHandle> {
        // SAFETY: 수동 리셋·초기 비신호 이벤트 핸들을 만들고 `OwnedHandle`로 소유합니다.
        let handle = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|e| os_err("CreateEventW", &e))?;
        Ok(OwnedHandle(handle))
    }

    pub(super) fn read_pipe_until_exit(
        pipe: &OwnedHandle,
        io_event: &OwnedHandle,
        exit_signal: HANDLE,
        on_line: &mut dyn FnMut(&str),
    ) {
        if !connect_pipe_or_exit(pipe.0, io_event.0, exit_signal) {
            return;
        }
        let mut line_buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 256];
        loop {
            // SAFETY: `io_event.0`은 살아 있는 이벤트 핸들입니다.
            if unsafe { ResetEvent(io_event.0) }.is_err() {
                break;
            }
            let mut overlapped = OVERLAPPED {
                hEvent: io_event.0,
                ..Default::default()
            };
            let mut read = 0u32;
            // SAFETY: `pipe.0`은 유효한 overlapped 파이프 핸들이며 `chunk`와 `overlapped`는
            // 아래에서 `GetOverlappedResult`/`CancelIoEx`가 끝날 때까지 살아 있습니다.
            let res = unsafe {
                ReadFile(
                    pipe.0,
                    Some(&mut chunk),
                    Some(&raw mut read),
                    Some(&raw mut overlapped),
                )
            };
            let bytes = match res {
                Ok(()) => read as usize,
                Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
                    let handles = [io_event.0, exit_signal];
                    // SAFETY: 두 핸들은 모두 이 호출 동안 유효합니다.
                    let waited = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                    if waited == WAIT_OBJECT_0 {
                        // SAFETY: `overlapped`가 완료 신호를 보냈으므로 결과를 수거합니다.
                        if unsafe {
                            GetOverlappedResult(pipe.0, &raw const overlapped, &raw mut read, false)
                        }
                        .is_err()
                        {
                            break;
                        }
                        read as usize
                    } else if waited == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                        // 프로세스 종료 직후 남은 파이프 버퍼·EOF가 바로 도착할 수 있어 짧게 기다린 뒤 취소합니다.
                        // SAFETY: `io_event.0`은 유효한 이벤트 핸들입니다.
                        let _ = unsafe { WaitForSingleObject(io_event.0, EXIT_DRAIN_WAIT_MS) };
                        // SAFETY: 아직 대기 중이면 취소한 뒤 `bwait = true`로 수거해 stack `overlapped` 수명을 지킵니다.
                        let _ = unsafe { CancelIoEx(pipe.0, Some(&raw const overlapped)) };
                        let ok = unsafe {
                            GetOverlappedResult(pipe.0, &raw const overlapped, &raw mut read, true)
                        }
                        .is_ok();
                        if ok && read > 0 {
                            push_pipe_bytes(&mut line_buf, &chunk[..read as usize], on_line);
                        }
                        break;
                    } else {
                        // SAFETY: 대기 실패 시 진행 중인 I/O를 취소하고 완료될 때까지 기다립니다.
                        let _ = unsafe { CancelIoEx(pipe.0, Some(&raw const overlapped)) };
                        let _ = unsafe {
                            GetOverlappedResult(pipe.0, &raw const overlapped, &raw mut read, true)
                        };
                        break;
                    }
                }
                Err(err) if err.code() == ERROR_BROKEN_PIPE.to_hresult() => break,
                Err(_) => break,
            };
            if bytes == 0 {
                break;
            }
            push_pipe_bytes(&mut line_buf, &chunk[..bytes], on_line);
        }
        if !line_buf.is_empty() {
            emit_trimmed_line(&line_buf, on_line);
        }
    }

    fn connect_pipe_or_exit(pipe: HANDLE, io_event: HANDLE, exit_signal: HANDLE) -> bool {
        // SAFETY: `io_event`는 살아 있는 이벤트 핸들입니다.
        if unsafe { ResetEvent(io_event) }.is_err() {
            return false;
        }
        let mut overlapped = OVERLAPPED {
            hEvent: io_event,
            ..Default::default()
        };
        // SAFETY: `pipe`는 `FILE_FLAG_OVERLAPPED`로 만든 파이프이고 `overlapped`는 아래에서
        // 완료/취소 수거 전까지 살아 있습니다.
        match unsafe { ConnectNamedPipe(pipe, Some(&raw mut overlapped)) } {
            Ok(()) => true,
            Err(err) if err.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
            Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
                let handles = [io_event, exit_signal];
                // SAFETY: 두 핸들은 모두 유효합니다.
                let waited = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                if waited == WAIT_OBJECT_0 {
                    let mut dummy = 0u32;
                    // SAFETY: 연결 완료 결과를 확인합니다.
                    unsafe {
                        GetOverlappedResult(pipe, &raw const overlapped, &raw mut dummy, false)
                    }
                    .is_ok()
                } else {
                    let mut dummy = 0u32;
                    // SAFETY: 프로세스가 먼저 끝났거나 대기 실패 시 연결 대기를 취소하고 수거합니다.
                    let _ = unsafe { CancelIoEx(pipe, Some(&raw const overlapped)) };
                    let _ = unsafe {
                        GetOverlappedResult(pipe, &raw const overlapped, &raw mut dummy, true)
                    };
                    false
                }
            }
            Err(_) => false,
        }
    }

    fn push_pipe_bytes(line_buf: &mut Vec<u8>, chunk: &[u8], on_line: &mut dyn FnMut(&str)) {
        for &byte in chunk {
            if byte == b'\n' {
                emit_trimmed_line(line_buf, on_line);
                line_buf.clear();
            } else if line_buf.len() < MAX_LINE_BYTES {
                line_buf.push(byte);
            }
        }
    }

    fn emit_trimmed_line(raw: &[u8], on_line: &mut dyn FnMut(&str)) {
        let text = String::from_utf8_lossy(raw);
        let trimmed = text.trim_end_matches('\r');
        on_line(trimmed);
    }

    pub(super) struct OwnedHandle(pub(super) HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: 우리가 소유한 핸들을 한 번만 닫습니다.
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    use crate::{PlatformError, Result};

    pub fn reveal(_path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    pub fn open_url(_url: &str) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    pub fn run_elevated(_program: &Path, _args: &str) -> Result<u32> {
        Err(PlatformError::Unsupported)
    }

    pub fn run_elevated_with_pipe(
        _program: &Path,
        _args: &str,
        _pipe_name: &str,
        _on_line: &mut dyn FnMut(&str),
    ) -> Result<u32> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_path_returns_an_error() {
        let missing = std::env::temp_dir().join("catchup-platform-win-test-missing-dir-91c2/a.png");
        assert!(!missing.exists());
        assert!(reveal(&missing).is_err());
    }

    #[test]
    fn run_elevated_requires_an_absolute_program_path() {
        for program in ["powershell.exe", r"System32\powershell.exe", r".\a.exe", ""] {
            assert!(
                matches!(
                    run_elevated(Path::new(program), "-NoProfile"),
                    Err(PlatformError::InvalidInput(_))
                ),
                "{program:?}"
            );
        }
    }

    #[test]
    fn run_elevated_rejects_nul_in_arguments() {
        let program = std::env::temp_dir().join("catchup-never-run.exe");
        assert!(program.is_absolute());
        assert!(matches!(
            run_elevated(&program, "-Command \0 x"),
            Err(PlatformError::InvalidInput(_))
        ));
        // 확인만 하고 실행하지 않는 경로로 정상 인자가 통과하는지 봅니다.
        assert!(check_elevated_args(&program, "-NoProfile -Command \"a b\"").is_ok());
    }

    #[test]
    fn pipe_name_allows_only_safe_ascii_identifiers() {
        assert!(check_pipe_name("catchup-ocr-123_1").is_ok());
        for bad in ["", "a/b", r"a\b", "a b", "a\0b", &"a".repeat(65)] {
            assert!(
                matches!(check_pipe_name(bad), Err(PlatformError::InvalidInput(_))),
                "{bad:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn overlapped_pipe_reader_collects_lines_without_hanging() {
        use std::fs::OpenOptions;
        use std::io::Write;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let pipe_name = format!("catchup-test-pipe-{}-{nanos}", std::process::id());
        let pipe = imp::create_inbound_pipe(&pipe_name).unwrap();
        let io_event = imp::create_manual_event().unwrap();
        let exit_event = imp::create_manual_event().unwrap();

        let pipe_path = format!(r"\\.\pipe\{pipe_name}");
        let writer = std::thread::spawn(move || {
            let mut file = OpenOptions::new().write(true).open(&pipe_path).unwrap();
            file.write_all(b"12\r\n55\n100\n").unwrap();
            file.flush().unwrap();
        });

        let mut lines = Vec::new();
        imp::read_pipe_until_exit(&pipe, &io_event, exit_event.0, &mut |line| {
            lines.push(line.to_owned());
        });
        writer.join().unwrap();
        assert_eq!(lines, vec!["12", "55", "100"]);
    }

    #[test]
    fn https_urls_are_accepted() {
        for url in [
            "https://github.com/jinhoOps/catchup-shot",
            "HTTPS://example.com",
            "https://example.com:8443/a?b=c#d",
            "https://user@example.com/",
        ] {
            assert!(check_https_url(url).is_ok(), "{url}");
        }
    }

    #[test]
    fn open_url_rejects_anything_but_https() {
        for url in [
            "",
            "http://example.com",
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            "calc.exe",
            "javascript:alert(1)",
            "ms-settings:privacy",
            " https://example.com",
            "https://",
            "https:///path",
            "https://?q",
            "https://exa mple.com",
            "https://example.com/\nfoo",
            "https://example.com/\"x",
            "https:example.com",
            "https//example.com",
        ] {
            assert!(
                matches!(open_url(url), Err(PlatformError::InvalidInput(_))),
                "{url:?}"
            );
        }
    }
}

#[cfg(all(test, windows))]
mod manual_tests {
    /// 탐색기 창을 실제로 엽니다. 직접 돌리려면:
    /// `cargo test -p catchup-platform-win -- --ignored reveal`
    #[test]
    #[ignore = "탐색기 창을 엽니다"]
    fn reveal_existing_file_opens_explorer() {
        let path = std::env::temp_dir().join("catchup-platform-win-reveal-test.txt");
        std::fs::write(&path, b"catchup reveal test").unwrap();
        super::reveal(&path).unwrap();
    }

    /// 기본 브라우저를 실제로 엽니다. 직접 돌리려면:
    /// `cargo test -p catchup-platform-win -- --ignored open_url`
    #[test]
    #[ignore = "브라우저를 엽니다"]
    fn open_url_opens_the_browser() {
        super::open_url("https://github.com/jinhoOps/catchup-shot").unwrap();
    }

    /// UAC 확인 창을 실제로 띄웁니다. "예"면 종료 코드 7, "아니요"면 `Cancelled`여야 합니다. 직접 돌리려면:
    /// `cargo test -p catchup-platform-win -- --ignored run_elevated_shows`
    #[test]
    #[ignore = "UAC 확인 창을 띄웁니다"]
    fn run_elevated_shows_uac_and_returns_the_exit_code() {
        let system_root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let cmd = std::path::Path::new(&system_root).join(r"System32\cmd.exe");
        match super::run_elevated(&cmd, "/c exit 7") {
            Ok(code) => assert_eq!(code, 7),
            Err(crate::PlatformError::Cancelled) => println!("UAC에서 취소했습니다"),
            Err(err) => panic!("{err}"),
        }
    }
}
