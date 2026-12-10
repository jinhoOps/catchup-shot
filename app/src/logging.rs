//! 로그를 콘솔과 파일(`%LOCALAPPDATA%\Catchup\logs\catchup.log`)에 함께 남깁니다.
//!
//! 릴리스 빌드는 콘솔이 없고 `panic = "abort"`라, 파일이 없으면 앱이 왜 꺼졌는지 알 길이 없습니다.
//! 파일 경로·OCR 텍스트는 원래대로 `debug` 이하에서만 남기므로 기본(`info`) 파일에는 들어가지 않습니다.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing_subscriber::{EnvFilter, fmt, prelude::*};

/// 시작할 때 이보다 크면 `catchup.old.log`로 넘기고 새로 씁니다(최대 두 파일).
const MAX_BYTES: u64 = 1024 * 1024;
const FILE_NAME: &str = "catchup.log";
const OLD_FILE_NAME: &str = "catchup.old.log";

/// 전역 구독자와 패닉 기록을 설치합니다. `main`에서 가장 먼저 한 번 부릅니다.
pub fn init() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    // 로그 파일을 못 열어도 앱은 그대로 띄웁니다(콘솔 로그만 남음).
    let file = log_dir().and_then(|dir| open(&dir).ok());
    let file_layer = file.map(|f| fmt::layer().with_ansi(false).with_writer(Mutex::new(f)));
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(file_layer)
        .init();
    install_panic_hook();
}

fn log_dir() -> Option<PathBuf> {
    // 디버그 빌드에서 데이터 폴더를 옮겼으면 로그도 그쪽에 둡니다(storage::data_dir_from_env와 같은 규칙).
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("CATCHUP_DATA_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("logs"));
    }
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Catchup").join("logs"))
}

fn open(dir: &Path) -> std::io::Result<File> {
    fs::create_dir_all(dir)?;
    let path = dir.join(FILE_NAME);
    rotate_if_large(&path, &dir.join(OLD_FILE_NAME));
    OpenOptions::new().create(true).append(true).open(path)
}

fn rotate_if_large(path: &Path, old: &Path) {
    if fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        // 우리 앱이 만든 로그 파일만 덮어씁니다.
        let _ = fs::rename(path, old);
    }
}

/// 패닉은 곧바로 프로세스를 끝내므로(`panic = "abort"`), 끝나기 전에 어느 스레드의 어디였는지 남깁니다.
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        tracing::error!(thread = name, "panic: {info}");
        default(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_log_moves_to_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let old = dir.path().join(OLD_FILE_NAME);
        fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        rotate_if_large(&path, &old);
        assert!(!path.exists());
        assert_eq!(fs::metadata(&old).unwrap().len(), MAX_BYTES + 1);
    }

    #[test]
    fn small_log_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let old = dir.path().join(OLD_FILE_NAME);
        fs::write(&path, b"line\n").unwrap();
        rotate_if_large(&path, &old);
        assert!(path.exists());
        assert!(!old.exists());
    }
}
