//! 앱 데이터 위치(`%LOCALAPPDATA%\Catchup`)와 색인 DB.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use catchup_core::{Settings, normalize_path};
use catchup_index::Index;
use tauri::{AppHandle, Manager};

/// 앱 전역에서 공유하는 저장소. `app.manage()`로 등록합니다.
pub struct Storage {
    pub index: Arc<Index>,
    pub thumbs_dir: PathBuf,
}

impl Storage {
    /// DB를 열고(마이그레이션 포함) 썸네일 폴더를 준비합니다.
    pub fn open(app: &AppHandle) -> anyhow::Result<Self> {
        let data_dir = app
            .path()
            .local_data_dir()
            .context("LOCALAPPDATA 폴더를 찾을 수 없습니다")?
            .join("Catchup");
        let thumbs_dir = data_dir.join("thumbs");
        std::fs::create_dir_all(&thumbs_dir).context("썸네일 폴더를 만들 수 없습니다")?;
        let index = Index::open(&data_dir.join("catchup.db")).context("DB를 열 수 없습니다")?;
        Ok(Self {
            index: Arc::new(index),
            thumbs_dir,
        })
    }
}

/// 감시할 폴더 목록. 설정이 비어 있으면 `사진\Screenshots`를 씁니다.
pub fn watch_folders(app: &AppHandle, settings: &Settings) -> anyhow::Result<Vec<PathBuf>> {
    let folders = if settings.watch_folders.is_empty() {
        // TODO(platform-win): Known Folder(FOLDERID_Screenshots)로 바꿉니다. 사진 폴더 위치 변경(OneDrive 등)은
        // picture_dir가 이미 반영하지만, Screenshots 폴더만 옮긴 경우는 아직 못 따라갑니다.
        vec![
            app.path()
                .picture_dir()
                .context("사진 폴더를 찾을 수 없습니다")?
                .join("Screenshots"),
        ]
    } else {
        settings.watch_folders.clone()
    };
    Ok(folders.iter().map(|f| normalize_path(f)).collect())
}
