//! 앱 데이터 위치(`%LOCALAPPDATA%\Catchup`)와 색인 DB.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use catchup_core::{Settings, normalize_path, same_path};
use catchup_index::Index;
use tauri::{AppHandle, Manager};

/// 앱 전역에서 공유하는 저장소. `app.manage()`로 등록합니다.
pub struct Storage {
    pub index: Arc<Index>,
    pub thumbs_dir: PathBuf,
    /// WebP 스크린샷을 끌 때 쓰는 PNG 사본 폴더(`drag`). [`crate::drag_cache`].
    pub drag_dir: PathBuf,
    /// `settings.json` 경로. DB와 같은 폴더에 둡니다.
    pub settings_path: PathBuf,
}

impl Storage {
    /// DB를 열고(마이그레이션 포함) 썸네일 폴더를 준비합니다.
    pub fn open(app: &AppHandle) -> anyhow::Result<Self> {
        let data_dir = match data_dir_from_env() {
            Some(dir) => dir,
            None => app
                .path()
                .local_data_dir()
                .context("LOCALAPPDATA 폴더를 찾을 수 없습니다")?
                .join("Catchup"),
        };
        let thumbs_dir = data_dir.join("thumbs");
        std::fs::create_dir_all(&thumbs_dir).context("썸네일 폴더를 만들 수 없습니다")?;
        let index = Index::open(&data_dir.join("catchup.db")).context("DB를 열 수 없습니다")?;
        Ok(Self {
            index: Arc::new(index),
            thumbs_dir,
            drag_dir: data_dir.join("drag"),
            settings_path: data_dir.join("settings.json"),
        })
    }
}

/// 디버그 빌드 전용: 환경 변수 `CATCHUP_DATA_DIR`가 있으면 DB·설정·썸네일을 그 폴더에 둡니다.
///
/// 라이브 확인(특히 원본을 휴지통으로 보내는 WebP 변환)을 사용자의 진짜 DB·설정·스크린샷과 완전히
/// 떼어 놓고 하려는 것입니다. 릴리스 빌드에서는 항상 `None`입니다.
fn data_dir_from_env() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("CATCHUP_DATA_DIR").filter(|d| !d.is_empty()) {
        let dir = normalize_path(&PathBuf::from(dir));
        tracing::info!("CATCHUP_DATA_DIR overrides the app data folder");
        return Some(dir);
    }
    None
}

/// Windows 기본 스크린샷 폴더(`사진\Screenshots`). 설정의 감시 폴더가 비어 있으면 이 폴더를 씁니다.
pub fn default_watch_folder(app: &AppHandle) -> anyhow::Result<PathBuf> {
    // TODO(platform-win): Known Folder(FOLDERID_Screenshots)로 바꿉니다. 사진 폴더 위치 변경(OneDrive 등)은
    // picture_dir가 이미 반영하지만, Screenshots 폴더만 옮긴 경우는 아직 못 따라갑니다.
    let dir = app
        .path()
        .picture_dir()
        .context("사진 폴더를 찾을 수 없습니다")?
        .join("Screenshots");
    Ok(normalize_path(&dir))
}

/// 클립보드·편집 이미지를 PNG로 저장할 기본 폴더(`사진\Screenshots\Catchup`).
pub fn clipboard_folder(app: &AppHandle) -> anyhow::Result<PathBuf> {
    Ok(normalize_path(&default_watch_folder(app)?.join("Catchup")))
}

/// 편집한 스크린샷(또는 클립보드 캡처)을 저장할 `Catchup` 하위 폴더.
///
/// 연결된 폴더 중 Windows 기본 스크린샷 폴더가 있으면 그 아래 `Catchup`, 없으면 첫 번째 연결 폴더 아래 `Catchup`입니다.
pub fn edited_output_folder(app: &AppHandle, settings: &Settings) -> anyhow::Result<PathBuf> {
    let system = default_watch_folder(app)?;
    let folders = watch_folders(app, settings)?;
    let base = folders
        .iter()
        .find(|f| same_path(f, &system))
        .unwrap_or(&folders[0]);
    Ok(normalize_path(&base.join("Catchup")))
}

/// 파이프라인이 암시적으로 함께 감시할 `Catchup` 하위 폴더.
///
/// 클립보드 캡처가 켜져 있거나 이미 편집/저장 폴더(`Catchup`)가 존재하면 감시 목록에 넣어
/// 편집본도 자동으로 갤러리·OCR·WebP 대상에 포함되게 합니다.
pub fn implicit_watch_folder(
    app: &AppHandle,
    settings: &Settings,
) -> anyhow::Result<Option<PathBuf>> {
    let dir = edited_output_folder(app, settings)?;
    Ok((settings.clipboard_capture || dir.is_dir()).then_some(dir))
}

/// 실제로 감시할 폴더 목록. 설정이 비어 있으면(또는 쓸 수 있는 경로가 없으면) 기본 폴더를 씁니다.
pub fn watch_folders(app: &AppHandle, settings: &Settings) -> anyhow::Result<Vec<PathBuf>> {
    let folders = crate::settings::clean_folders(&settings.watch_folders);
    if folders.is_empty() {
        Ok(vec![default_watch_folder(app)?])
    } else {
        Ok(folders)
    }
}
