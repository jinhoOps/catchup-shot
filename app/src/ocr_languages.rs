//! 설정 창 "고급"의 OCR 언어 팩 조회와 Windows 기능 추가·삭제(M6).
//!
//! PowerShell/DISM 명령줄은 UI 입력을 이어 붙이지 않고 고정 표([`capability_name`])에서만 만듭니다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::Context;
use catchup_core::OcrLanguageDto;
use catchup_platform_win::PlatformError;

/// DISM이 재부팅 필요를 알릴 때 돌려주는 성공 코드(`ERROR_SUCCESS_REBOOT_REQUIRED`).
const REBOOT_REQUIRED_EXIT_CODE: u32 = 3010;

static PIPE_SEQ: AtomicU64 = AtomicU64::new(1);

/// 설정 UI에 보여 줄 OCR 언어 목록과 순서.
pub const SUPPORTED_TAGS: [&str; 5] = ["ko", "en", "ja", "zh-Hans", "zh-Hant"];

/// 지금 PC에 설치된 OCR 언어 상태를 돌려줍니다.
pub fn list() -> anyhow::Result<Vec<OcrLanguageDto>> {
    let installed = installed_tags()?;
    let primary = primary_tag();
    Ok(SUPPORTED_TAGS
        .iter()
        .map(|&tag| OcrLanguageDto {
            tag: tag.to_owned(),
            installed: catchup_ocr::is_language_installed(&installed, tag),
            primary: primary == Some(tag),
        })
        .collect())
}

fn installed_tags() -> anyhow::Result<Vec<String>> {
    catchup_ocr::installed_languages().context("설치된 OCR 언어를 확인하지 못했어요")
}

/// 주 언어: Windows 표시 언어에 해당하는 OCR 언어. 표시 언어를 못 읽었거나 목록에 없으면 `None`.
fn primary_tag() -> Option<&'static str> {
    match catchup_ocr::user_language() {
        Ok(user) => primary_tag_for(user.as_deref()),
        Err(err) => {
            tracing::warn!(%err, "cannot read the Windows display language");
            None
        }
    }
}

/// `user`(Windows 표시 언어 태그)에 해당하는 [`SUPPORTED_TAGS`] 항목.
pub fn primary_tag_for(user: Option<&str>) -> Option<&'static str> {
    let user = user?;
    SUPPORTED_TAGS
        .into_iter()
        .find(|tag| catchup_ocr::language_matches(user, tag))
}

/// `tag` 언어 팩을 지워도 되는지 봅니다. 주 언어와 마지막 남은 언어는 지우지 않습니다.
pub fn check_removable(
    tag: &str,
    installed: &[String],
    primary: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(capability_name(tag).is_some(), "지울 수 없는 OCR 언어예요");
    anyhow::ensure!(
        primary != Some(tag),
        "Windows 표시 언어(주 언어)의 OCR 팩은 지울 수 없어요"
    );
    anyhow::ensure!(
        catchup_ocr::is_language_installed(installed, tag),
        "설치되지 않은 OCR 언어예요"
    );
    let remaining = SUPPORTED_TAGS
        .iter()
        .filter(|&&other| other != tag && catchup_ocr::is_language_installed(installed, other))
        .count();
    anyhow::ensure!(remaining > 0, "마지막 남은 OCR 언어는 지울 수 없어요");
    Ok(())
}

/// 지금 PC 상태로 [`check_removable`]을 봅니다.
pub fn ensure_removable(tag: &str) -> anyhow::Result<()> {
    check_removable(tag, &installed_tags()?, primary_tag())
}

/// 추가할 수 있는 OCR 언어(`ko`, `en`, `ja`, `zh-Hans`, `zh-Hant`)의 Windows Capability 이름.
pub fn capability_name(tag: &str) -> Option<&'static str> {
    match tag {
        "ko" => Some("Language.OCR~~~ko-KR~0.0.1.0"),
        "en" => Some("Language.OCR~~~en-US~0.0.1.0"),
        "ja" => Some("Language.OCR~~~ja-JP~0.0.1.0"),
        "zh-Hans" => Some("Language.OCR~~~zh-CN~0.0.1.0"),
        "zh-Hant" => Some("Language.OCR~~~zh-TW~0.0.1.0"),
        _ => None,
    }
}

/// 설치에 쓸 고유 명명된 파이프 이름을 만듭니다.
pub fn next_pipe_name() -> String {
    let seq = PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("catchup-ocr-{}-{seq}", std::process::id())
}

/// 언어 팩에 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackAction {
    Install,
    Remove,
}

impl PackAction {
    fn dism_switch(self) -> &'static str {
        match self {
            Self::Install => "/Add-Capability",
            Self::Remove => "/Remove-Capability",
        }
    }

    fn failed(self) -> &'static str {
        match self {
            Self::Install => "설치 명령이 실패했어요",
            Self::Remove => "삭제 명령이 실패했어요",
        }
    }
}

/// `dism.exe`를 돌려 진행률(`%`)을 명명된 파이프로 보내는 PowerShell `-EncodedCommand` 인수를 만듭니다.
///
/// `capability_name` 허용 목록과 안전한 ASCII 파이프 이름만 삽입합니다.
pub fn dism_args(action: PackAction, tag: &str, pipe_name: &str) -> Option<String> {
    let capability = capability_name(tag)?;
    let switch = action.dism_switch();
    if pipe_name.is_empty()
        || pipe_name.len() > 64
        || !pipe_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let script = format!(
        r#"$p = New-Object System.Diagnostics.Process
$p.StartInfo.FileName = "$env:SystemRoot\System32\dism.exe"
$p.StartInfo.Arguments = '/Online {switch} /CapabilityName:{capability}'
$p.StartInfo.UseShellExecute = $false
$p.StartInfo.RedirectStandardOutput = $true
$p.StartInfo.CreateNoWindow = $true
[void]$p.Start()
$pipe = $null
$sw = $null
try {{
  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', '{pipe_name}', [System.IO.Pipes.PipeDirection]::Out)
  $pipe.Connect(3000)
  $sw = New-Object System.IO.StreamWriter($pipe)
  $sw.AutoFlush = $true
}} catch {{}}
$stream = $p.StandardOutput.BaseStream
$bytes = New-Object byte[] 256
$buf = ''
$last = -1
while (($n = $stream.Read($bytes, 0, $bytes.Length)) -gt 0) {{
  $buf += [System.Text.Encoding]::ASCII.GetString($bytes, 0, $n)
  while (($m = [regex]::Match($buf, '(\d+(?:\.\d+)?)%')).Success) {{
    $pct = [int][Math]::Floor([double]::Parse($m.Groups[1].Value, [System.Globalization.CultureInfo]::InvariantCulture))
    if ($pct -lt 0) {{ $pct = 0 }} elseif ($pct -gt 100) {{ $pct = 100 }}
    if ($pct -ne $last -and $sw -ne $null) {{
      try {{ $sw.WriteLine($pct) }} catch {{ $sw = $null }}
      $last = $pct
    }}
    $buf = $buf.Substring($m.Index + $m.Length)
  }}
  if ($buf.Length -gt 64) {{ $buf = $buf.Substring($buf.Length - 64) }}
}}
$p.WaitForExit()
if ($sw -ne $null) {{ try {{ $sw.Dispose() }} catch {{}} }}
if ($pipe -ne $null) {{ try {{ $pipe.Dispose() }} catch {{}} }}
exit $p.ExitCode"#
    );
    let encoded = encode_utf16le_base64(&script);
    Some(format!(
        "-NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand {encoded}"
    ))
}

fn encode_utf16le_base64(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    encode_base64(&bytes)
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// 파이프에서 받은 진행률 줄(`"0"`~`"100"`)을 읽습니다. 범위 밖이거나 숫자가 아니면 `None`.
pub fn parse_progress_line(line: &str) -> Option<u8> {
    let pct: u8 = line.trim().parse().ok()?;
    (pct <= 100).then_some(pct)
}

/// `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`의 절대 경로.
pub fn powershell_path() -> anyhow::Result<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let path = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    anyhow::ensure!(path.is_absolute(), "PowerShell 위치를 찾지 못했어요");
    Ok(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackOutcome {
    Done,
    Cancelled,
}

/// 고정 표에서 인수를 찾아 관리자 권한으로 실행하고, 진행률(`0..=100`)을 `on_progress`로 넘깁니다.
pub fn run_with_progress(
    action: PackAction,
    tag: &str,
    on_progress: &mut dyn FnMut(u8),
    runner: impl FnOnce(&Path, &str, &str, &mut dyn FnMut(&str)) -> catchup_platform_win::Result<u32>,
) -> anyhow::Result<PackOutcome> {
    let pipe_name = next_pipe_name();
    let args = dism_args(action, tag, &pipe_name).context("바꿀 수 없는 OCR 언어예요")?;
    let program = powershell_path()?;
    let mut last_sent: Option<u8> = None;
    let mut handle_line = |line: &str| {
        if let Some(pct) = parse_progress_line(line) {
            let monotonic = last_sent.map_or(pct, |prev| pct.max(prev));
            if last_sent != Some(monotonic) {
                last_sent = Some(monotonic);
                on_progress(monotonic);
            }
        }
    };
    match runner(&program, &args, &pipe_name, &mut handle_line) {
        Ok(0) | Ok(REBOOT_REQUIRED_EXIT_CODE) => Ok(PackOutcome::Done),
        Ok(code) => anyhow::bail!("{} (코드 {code})", action.failed()),
        Err(PlatformError::Cancelled) => Ok(PackOutcome::Cancelled),
        Err(err) => Err(anyhow::Error::new(err)),
    }
}

/// 동시에 여러 언어 팩 설치·삭제를 돌리지 않도록 막는 잠금.
#[derive(Default)]
pub struct OcrInstallLock(Arc<AtomicBool>);

pub struct OcrInstallGuard(Arc<AtomicBool>);

impl Drop for OcrInstallGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl OcrInstallLock {
    pub fn try_acquire(&self) -> anyhow::Result<OcrInstallGuard> {
        anyhow::ensure!(
            self.0
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok(),
            "이미 다른 OCR 언어 팩을 설치하거나 지우는 중이에요"
        );
        Ok(OcrInstallGuard(self.0.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_utf16le_base64(encoded: &str) -> String {
        fn val(b: u8) -> u32 {
            match b {
                b'A'..=b'Z' => u32::from(b - b'A'),
                b'a'..=b'z' => u32::from(b - b'a') + 26,
                b'0'..=b'9' => u32::from(b - b'0') + 52,
                b'+' => 62,
                b'/' => 63,
                _ => panic!("unexpected base64 byte {b}"),
            }
        }
        let mut bytes = Vec::new();
        for chunk in encoded.as_bytes().as_chunks::<4>().0 {
            let n = (val(chunk[0]) << 18)
                | (val(chunk[1]) << 12)
                | (if chunk[2] == b'=' { 0 } else { val(chunk[2]) } << 6)
                | (if chunk[3] == b'=' { 0 } else { val(chunk[3]) });
            bytes.push((n >> 16) as u8);
            if chunk[2] != b'=' {
                bytes.push((n >> 8) as u8);
            }
            if chunk[3] != b'=' {
                bytes.push(n as u8);
            }
        }
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    #[test]
    fn capability_and_dism_args_allowlist_all_five_languages() {
        for (tag, cap) in [
            ("ko", "Language.OCR~~~ko-KR~0.0.1.0"),
            ("en", "Language.OCR~~~en-US~0.0.1.0"),
            ("ja", "Language.OCR~~~ja-JP~0.0.1.0"),
            ("zh-Hans", "Language.OCR~~~zh-CN~0.0.1.0"),
            ("zh-Hant", "Language.OCR~~~zh-TW~0.0.1.0"),
        ] {
            assert_eq!(capability_name(tag), Some(cap));
            for (action, switch) in [
                (PackAction::Install, "/Add-Capability "),
                (PackAction::Remove, "/Remove-Capability "),
            ] {
                let args = dism_args(action, tag, "catchup-ocr-1-1").unwrap();
                let b64 = args.rsplit(' ').next().unwrap();
                let script = decode_utf16le_base64(b64);
                assert!(script.contains(cap), "{tag}: {script}");
                assert!(script.contains(switch), "{tag}: {script}");
                assert!(script.contains("catchup-ocr-1-1"));
            }
        }
        for bad in ["", "fr", "ja; calc.exe", "zh-Hans-CN", "../ja"] {
            assert!(capability_name(bad).is_none(), "{bad:?}");
            assert!(dism_args(PackAction::Remove, bad, "catchup-ocr-1-1").is_none());
        }
        for bad_pipe in ["", "a/b", "a b", "a;calc", &"x".repeat(65)] {
            assert!(
                dism_args(PackAction::Install, "ja", bad_pipe).is_none(),
                "{bad_pipe:?}"
            );
        }
    }

    #[test]
    fn parse_progress_line_accepts_only_zero_to_hundred() {
        assert_eq!(parse_progress_line("0"), Some(0));
        assert_eq!(parse_progress_line(" 42\r "), Some(42));
        assert_eq!(parse_progress_line("100"), Some(100));
        assert_eq!(parse_progress_line("101"), None);
        assert_eq!(parse_progress_line("-1"), None);
        assert_eq!(parse_progress_line("abc"), None);
    }

    #[test]
    fn run_with_progress_streams_monotonic_percent_and_maps_outcomes() {
        let mut seen = Vec::new();
        let out = run_with_progress(
            PackAction::Install,
            "ko",
            &mut |pct| seen.push(pct),
            |prog, args, pipe, on_line| {
                assert!(prog.is_absolute());
                assert!(args.contains("-EncodedCommand "));
                assert!(pipe.starts_with("catchup-ocr-"));
                on_line("15");
                on_line("bad");
                on_line("10");
                on_line("65");
                on_line("100");
                Ok(0)
            },
        )
        .unwrap();
        assert_eq!(out, PackOutcome::Done);
        assert_eq!(seen, vec![15, 65, 100]);

        let run = |action, tag, code: catchup_platform_win::Result<u32>| {
            run_with_progress(action, tag, &mut |_| {}, |_, _, _, _| code)
        };
        assert_eq!(
            run(PackAction::Install, "en", Ok(3010)).unwrap(),
            PackOutcome::Done
        );
        assert_eq!(
            run(PackAction::Remove, "ja", Ok(3010)).unwrap(),
            PackOutcome::Done
        );
        assert_eq!(
            run(PackAction::Remove, "zh-Hans", Err(PlatformError::Cancelled)).unwrap(),
            PackOutcome::Cancelled
        );
        let err = run(PackAction::Install, "zh-Hant", Ok(1)).unwrap_err();
        assert!(
            err.to_string().contains("설치 명령이 실패했어요 (코드 1)"),
            "{err}"
        );
        let err = run(PackAction::Remove, "ja", Ok(5)).unwrap_err();
        assert!(
            err.to_string().contains("삭제 명령이 실패했어요 (코드 5)"),
            "{err}"
        );
        assert!(run(PackAction::Remove, "fr", Ok(0)).is_err());
    }

    #[test]
    fn primary_tag_follows_the_windows_display_language() {
        assert_eq!(primary_tag_for(Some("ko")), Some("ko"));
        assert_eq!(primary_tag_for(Some("ko-KR")), Some("ko"));
        assert_eq!(primary_tag_for(Some("en-GB")), Some("en"));
        assert_eq!(primary_tag_for(Some("zh-Hant-TW")), Some("zh-Hant"));
        assert_eq!(primary_tag_for(Some("fr-FR")), None);
        assert_eq!(primary_tag_for(None), None);
    }

    #[test]
    fn removal_keeps_the_primary_and_the_last_language() {
        let installed = |tags: &[&str]| tags.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let all = installed(&["ko-KR", "ja-JP", "en-US"]);
        assert!(check_removable("ja", &all, Some("ko")).is_ok());
        assert!(check_removable("en", &all, Some("ko")).is_ok());

        let err = check_removable("ko", &all, Some("ko")).unwrap_err();
        assert!(err.to_string().contains("주 언어"), "{err}");
        let err = check_removable("zh-Hans", &all, Some("ko")).unwrap_err();
        assert!(err.to_string().contains("설치되지 않은"), "{err}");
        assert!(check_removable("fr", &all, Some("ko")).is_err());

        // 표시 언어가 목록에 없어도 마지막 하나는 남깁니다.
        let only = installed(&["ja-JP", "fr-FR"]);
        let err = check_removable("ja", &only, None).unwrap_err();
        assert!(err.to_string().contains("마지막"), "{err}");
        assert!(check_removable("ja", &installed(&["ja-JP", "en-US"]), None).is_ok());
    }

    #[test]
    fn install_lock_rejects_concurrent_install_until_dropped() {
        let lock = OcrInstallLock::default();
        let guard = lock.try_acquire().unwrap();
        assert!(lock.try_acquire().is_err());
        drop(guard);
        assert!(lock.try_acquire().is_ok());
    }
}
