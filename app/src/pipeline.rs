//! 신규 파일 처리: 감시 이벤트 → 색인 → 썸네일 → UI 이벤트.
//!
//! 전용 스레드 하나에서 순서대로 처리합니다. 시작할 때는 감시를 먼저 켜고 기존 파일을 백필하므로,
//! 백필 중에 찍은 스크린샷도 놓치지 않습니다(이미 색인된 파일은 건너뜁니다).

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use catchup_core::{IndexProgress, ShotDto, ShotRemoved, ShotSource, events, normalize_path};
use catchup_imaging::{self as imaging, THUMB_MAX_EDGE};
use catchup_index::{Index, NewShot, Shot};
use catchup_watcher::{ShotWatcher, WatchEvent, is_watched_image};
use tauri::{AppHandle, Emitter};

/// 백필 진행률 이벤트를 몇 장마다 보낼지.
const PROGRESS_EVERY: usize = 20;

/// 파이프라인 스레드를 띄웁니다. 스레드는 앱이 끝날 때까지 돕니다.
pub fn spawn(
    app: AppHandle,
    index: Arc<Index>,
    thumbs_dir: PathBuf,
    folders: Vec<PathBuf>,
) -> anyhow::Result<()> {
    thread::Builder::new()
        .name("catchup-pipeline".into())
        .spawn(move || {
            let pipeline = Pipeline {
                sink: Box::new(TauriSink(app)),
                index,
                thumbs_dir,
                folder_ids: HashMap::new(),
            };
            pipeline.run(folders);
        })
        .context("파이프라인 스레드를 시작할 수 없습니다")?;
    Ok(())
}

/// 파이프라인이 UI로 내보내는 이벤트. 테스트에서는 Tauri 없이 기록만 합니다.
pub trait EventSink: Send {
    fn emit_shot(&self, event: &str, shot: &ShotDto);
    fn emit_removed(&self, removed: ShotRemoved);
    fn emit_progress(&self, progress: IndexProgress);
    /// 감시 중에 새 스크린샷이 들어왔습니다(백필은 제외). 트레이 아이콘을 바꾸고 미니 팝업을 띄웁니다.
    fn notify_new(&self, shot: &ShotDto);
}

struct TauriSink(AppHandle);

impl EventSink for TauriSink {
    fn emit_shot(&self, event: &str, shot: &ShotDto) {
        if let Err(err) = self.0.emit(event, shot) {
            tracing::warn!(%err, event, "failed to emit");
        }
    }
    fn emit_removed(&self, removed: ShotRemoved) {
        let _ = self.0.emit(events::SHOT_REMOVED, removed);
    }
    fn emit_progress(&self, progress: IndexProgress) {
        let _ = self.0.emit(events::INDEX_PROGRESS, progress);
    }
    fn notify_new(&self, shot: &ShotDto) {
        crate::tray::notify_new(&self.0, 1);
        crate::popup::show(&self.0, shot);
    }
}

/// 파일이 어떻게 들어왔는지. 감시 중에 새로 생긴 파일만 트레이에 알립니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// 시작할 때 폴더에 이미 있던 파일.
    Backfill,
    /// 감시 중에 생긴 파일.
    Live,
}

pub struct Pipeline {
    pub sink: Box<dyn EventSink>,
    pub index: Arc<Index>,
    pub thumbs_dir: PathBuf,
    pub folder_ids: HashMap<PathBuf, i64>,
}

impl Pipeline {
    fn run(mut self, folders: Vec<PathBuf>) {
        for folder in &folders {
            if let Err(err) = fs::create_dir_all(folder) {
                tracing::warn!(%err, "cannot create watch folder");
            }
            match self.index.upsert_folder(folder) {
                Ok(id) => {
                    self.folder_ids.insert(folder.clone(), id);
                }
                Err(err) => tracing::warn!(%err, "cannot register watch folder"),
            }
        }

        let (tx, rx) = mpsc::channel();
        // 감시를 먼저 켜야 백필 중에 들어온 파일도 큐에 쌓입니다.
        let _watcher = match ShotWatcher::start(&folders, tx) {
            Ok(watcher) => Some(watcher),
            Err(err) => {
                tracing::error!(%err, "failed to start folder watcher");
                None
            }
        };
        tracing::info!(folders = folders.len(), "pipeline started");

        for folder in &folders {
            self.backfill(folder);
        }
        for event in rx {
            self.handle(event);
        }
        tracing::info!("pipeline stopped");
    }

    pub fn handle(&self, event: WatchEvent) {
        let result = match event {
            WatchEvent::Created(path) => self.ingest(&path, Origin::Live),
            WatchEvent::Removed(path) => self.remove(&path),
            WatchEvent::Renamed { from, to } => self.rename(&from, &to),
        };
        if let Err(err) = result {
            tracing::warn!("pipeline event failed: {err:#}");
        }
    }

    /// 폴더의 기존 이미지를 최신순으로 색인합니다.
    pub fn backfill(&self, folder: &Path) {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!(%err, "cannot read watch folder");
                return;
            }
        };
        let mut files: Vec<(PathBuf, i64)> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && is_watched_image(p))
            .map(|p| {
                let t = modified_ms(&p).unwrap_or(0);
                (p, t)
            })
            .collect();
        files.sort_by_key(|(_, t)| Reverse(*t));

        let total = files.len();
        for (i, (path, _)) in files.iter().enumerate() {
            if let Err(err) = self.ingest(path, Origin::Backfill) {
                tracing::debug!(path = %path.display(), "backfill skipped: {err:#}");
            }
            let done = i + 1;
            if done % PROGRESS_EVERY == 0 || done == total {
                self.sink.emit_progress(IndexProgress {
                    done: done as u32,
                    total: total as u32,
                });
            }
        }
        tracing::info!(total, "backfill finished");
    }

    /// 새 파일을 색인하고 썸네일을 만듭니다. 이미 처리된 파일이면 아무것도 하지 않습니다.
    pub fn ingest(&self, path: &Path, origin: Origin) -> anyhow::Result<()> {
        let path = normalize_path(path);

        if let Some(shot) = self.index.find_by_path(&path)? {
            // 썸네일 캐시가 지워졌을 때만 다시 만듭니다.
            if shot.thumb_path.as_deref().is_some_and(Path::exists) {
                return Ok(());
            }
            let shot = self.make_thumb(shot)?;
            self.sink.emit_shot(events::SHOT_UPDATED, &to_dto(&shot));
            return Ok(());
        }

        let info = imaging::probe(&path).context("이미지 정보를 읽을 수 없습니다")?;
        let hash = imaging::hash_file(&path).context("해시를 계산할 수 없습니다")?;
        let mut new = NewShot::new(
            path.clone(),
            ShotSource::File,
            modified_ms(&path).unwrap_or_else(now_ms),
        );
        new.folder_id = path.parent().and_then(|p| self.folder_ids.get(p)).copied();
        new.width = Some(info.width);
        new.height = Some(info.height);
        new.bytes = Some(info.bytes);
        new.hash = Some(hash.to_vec());
        new.format = Some(info.kind.as_str().to_owned());

        let shot = self.index.insert_shot(&new)?;
        // 1초 목표(M1)를 위해 썸네일을 기다리지 않고 먼저 알립니다. 갤러리는 스켈레톤을 보여 주다가
        // `shot:updated`로 썸네일을 채웁니다. 썸네일이 실패해도 목록에는 남습니다.
        let dto = to_dto(&shot);
        self.sink.emit_shot(events::SHOT_NEW, &dto);
        if origin == Origin::Live {
            self.sink.notify_new(&dto);
        }
        tracing::debug!(id = shot.id, path = %path.display(), "indexed");
        match self.make_thumb(shot) {
            Ok(shot) => self.sink.emit_shot(events::SHOT_UPDATED, &to_dto(&shot)),
            Err(err) => tracing::warn!("thumbnail failed: {err:#}"),
        }
        Ok(())
    }

    fn make_thumb(&self, mut shot: Shot) -> anyhow::Result<Shot> {
        let dst = self.thumbs_dir.join(format!("{}.webp", shot.id));
        imaging::make_thumbnail(&shot.path, &dst, THUMB_MAX_EDGE)
            .context("썸네일을 만들 수 없습니다")?;
        self.index.set_thumb(shot.id, &dst)?;
        shot.thumb_path = Some(dst);
        Ok(shot)
    }

    fn remove(&self, path: &Path) -> anyhow::Result<()> {
        let path = normalize_path(path);
        let Some(shot) = self.index.find_by_path(&path)? else {
            return Ok(());
        };
        self.index.remove_by_path(&path)?;
        if let Some(thumb) = &shot.thumb_path {
            let _ = fs::remove_file(thumb); // 앱 캐시라 지워도 됩니다(원본 아님).
        }
        self.sink.emit_removed(ShotRemoved { id: shot.id });
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> anyhow::Result<()> {
        let (from, to) = (normalize_path(from), normalize_path(to));
        // `to` 자리에 있던 행은 rename_path가 지우므로, 그 썸네일 캐시와 UI 항목도 정리합니다.
        if let Some(replaced) = self.index.find_by_path(&to)?
            && self.index.find_by_path(&from)?.map(|s| s.id) != Some(replaced.id)
        {
            self.remove(&to)?;
        }
        if !self.index.rename_path(&from, &to)? {
            // 모르는 파일이 이미지 이름으로 바뀌었으면 새 파일로 봅니다.
            return self.ingest(&to, Origin::Live);
        }
        if let Some(shot) = self.index.find_by_path(&to)? {
            self.sink.emit_shot(events::SHOT_UPDATED, &to_dto(&shot));
        }
        Ok(())
    }
}

/// 색인 행을 UI DTO로 바꿉니다.
pub fn to_dto(shot: &Shot) -> ShotDto {
    ShotDto {
        is_new: catchup_core::is_new(shot.created_at, shot.used_at, now_ms()),
        id: shot.id,
        path: shot.path.to_string_lossy().into_owned(),
        file_name: shot
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        created_at: shot.created_at,
        width: shot.width,
        height: shot.height,
        format: shot.format.clone(),
        thumb_path: shot
            .thumb_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        used_at: shot.used_at,
    }
}

fn modified_ms(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let ms = modified.duration_since(UNIX_EPOCH).ok()?.as_millis();
    i64::try_from(ms).ok()
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default, Clone)]
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl EventSink for Recorder {
        fn emit_shot(&self, event: &str, shot: &ShotDto) {
            self.0
                .lock()
                .unwrap()
                .push(format!("{event} {}", shot.file_name));
        }
        fn emit_removed(&self, removed: ShotRemoved) {
            self.0
                .lock()
                .unwrap()
                .push(format!("shot:removed {}", removed.id));
        }
        fn emit_progress(&self, p: IndexProgress) {
            self.0
                .lock()
                .unwrap()
                .push(format!("index:progress {}/{}", p.done, p.total));
        }
        fn notify_new(&self, shot: &ShotDto) {
            self.0
                .lock()
                .unwrap()
                .push(format!("tray:new {}", shot.file_name));
        }
    }

    fn png(path: &Path, w: u32, h: u32) {
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 60, 40, 255]))
            .save(path)
            .unwrap();
    }

    fn pipeline(dir: &Path) -> (Pipeline, Recorder) {
        let rec = Recorder::default();
        let thumbs = dir.join("thumbs");
        fs::create_dir_all(&thumbs).unwrap();
        let p = Pipeline {
            sink: Box::new(rec.clone()),
            index: Arc::new(Index::open_in_memory().unwrap()),
            thumbs_dir: thumbs,
            folder_ids: HashMap::new(),
        };
        (p, rec)
    }

    fn log(rec: &Recorder) -> Vec<String> {
        rec.0.lock().unwrap().clone()
    }

    #[test]
    fn created_file_is_indexed_with_thumbnail_once() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, rec) = pipeline(dir);
        let shot = dir.join("a.png");
        png(&shot, 640, 400);

        p.handle(WatchEvent::Created(shot.clone()));
        p.handle(WatchEvent::Created(shot.clone())); // 중복 이벤트는 무시

        assert_eq!(
            log(&rec),
            vec!["shot:new a.png", "tray:new a.png", "shot:updated a.png"]
        );
        let row = p
            .index
            .find_by_path(&normalize_path(&shot))
            .unwrap()
            .unwrap();
        assert_eq!((row.width, row.height), (Some(640), Some(400)));
        assert!(row.thumb_path.unwrap().exists());
    }

    #[test]
    fn removed_file_drops_row_and_thumbnail() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, rec) = pipeline(dir);
        let shot = dir.join("b.png");
        png(&shot, 32, 32);
        p.handle(WatchEvent::Created(shot.clone()));
        let row = p
            .index
            .find_by_path(&normalize_path(&shot))
            .unwrap()
            .unwrap();
        let thumb = row.thumb_path.unwrap();

        p.handle(WatchEvent::Removed(shot.clone()));

        assert_eq!(
            log(&rec).last().unwrap(),
            &format!("shot:removed {}", row.id)
        );
        assert!(
            p.index
                .find_by_path(&normalize_path(&shot))
                .unwrap()
                .is_none()
        );
        assert!(!thumb.exists());
    }

    #[test]
    fn rename_updates_row_and_unknown_rename_ingests() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, rec) = pipeline(dir);
        let a = dir.join("c.png");
        let b = dir.join("d.png");
        png(&a, 16, 16);
        p.handle(WatchEvent::Created(a.clone()));
        fs::rename(&a, &b).unwrap();
        p.handle(WatchEvent::Renamed {
            from: a,
            to: b.clone(),
        });

        let unknown = dir.join("e.png");
        png(&unknown, 16, 16);
        p.handle(WatchEvent::Renamed {
            from: dir.join("e.tmp-unknown.png"),
            to: unknown,
        });

        assert_eq!(
            log(&rec),
            vec![
                "shot:new c.png",
                "tray:new c.png",
                "shot:updated c.png",
                "shot:updated d.png",
                "shot:new e.png",
                "tray:new e.png",
                "shot:updated e.png",
            ]
        );
    }

    #[test]
    fn backfill_indexes_newest_first_and_reports_progress() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, rec) = pipeline(dir);
        png(&dir.join("old.png"), 8, 8);
        std::thread::sleep(std::time::Duration::from_millis(20));
        png(&dir.join("new.png"), 8, 8);
        fs::write(dir.join("notes.txt"), "x").unwrap();

        p.backfill(dir);

        assert_eq!(
            log(&rec),
            vec![
                "shot:new new.png",
                "shot:updated new.png",
                "shot:new old.png",
                "shot:updated old.png",
                "index:progress 2/2",
            ]
        );
    }

    #[test]
    fn broken_image_is_an_error_not_a_panic() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, rec) = pipeline(dir);
        let bad = dir.join("bad.png");
        fs::write(&bad, b"\x89PNG not really").unwrap();
        assert!(p.ingest(&bad, Origin::Live).is_err());
        assert!(log(&rec).is_empty());
    }
}
