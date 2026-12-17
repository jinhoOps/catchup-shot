//! 신규 파일 처리: 감시 이벤트 → 색인 → 썸네일 → UI 이벤트 → OCR 워커 깨움.
//!
//! 전용 스레드 하나에서 순서대로 처리합니다. 시작할 때는 감시를 먼저 켜고 기존 파일을 백필하므로,
//! 백필 중에 찍은 스크린샷도 놓치지 않습니다(이미 색인된 파일은 건너뜁니다).
//!
//! 설정에서 감시 폴더가 바뀌면 [`PipelineHandle::reconfigure`]로 같은 스레드에 알립니다. 스레드는 새 목록으로
//! 감시자를 다시 만들고, 새 폴더를 (알림 없이) 백필하고, 뺀 폴더의 색인 행과 썸네일 캐시를 지웁니다.
//! 원본 파일은 건드리지 않습니다.
//!
//! WebP 변환(M5) 중에는 변환기가 원본·대상 경로를 [`ConversionGate`]로 잡아 두고, 파이프라인은 그 경로의
//! 감시 이벤트를 보관했다가 변환이 끝난 뒤 처리합니다. 그래서 변환이 만든 `.webp`가 새 스크린샷이 되거나
//! 휴지통으로 간 원본 때문에 행이 지워지지 않습니다.
//!
//! `index:progress`는 OCR 진행률만 뜻합니다(CLAUDE.md §5). 백필은 진행률을 보내지 않고, 새로 색인한
//! 스크린샷마다 OCR 워커를 깨웁니다([`crate::ocr_queue`]).

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use catchup_core::{
    DEFAULT_DATE_FOLDER_FORMAT, ShotDto, ShotRemoved, ShotSource, events, normalize_path, path_key,
    same_path,
};
use catchup_imaging::{self as imaging, THUMB_MAX_EDGE};
use catchup_index::{Cursor, Index, NewShot, Shot};
use catchup_watcher::{ShotWatcher, WatchEvent, WatchOptions, is_watched_image};
use tauri::{AppHandle, Emitter, Manager};

use crate::ocr_queue::OcrHandle;
use crate::organizer;
use crate::webp_gate::ConversionGate;

/// 뺀 폴더의 행을 찾을 때 한 번에 읽는 개수.
const SCAN_PAGE: u32 = 500;

/// 최근 실시간으로 색인된 스크린샷의 요약 정보. 클립보드 캡처가 Win+Shift+S와 중복 저장하지 않으려고 씁니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentShot {
    pub ingested_at: Instant,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

/// 최근 몇 초 안에 감시 폴더에서 들어온 스크린샷 기록.
#[derive(Default)]
pub struct RecentIngests {
    inner: Mutex<RecentState>,
    cv: Condvar,
}

#[derive(Default)]
struct RecentState {
    seq: u64,
    shots: Vec<RecentShot>,
}

/// [`RecentIngests`]에 보관하는 최대 시간.
const RECENT_KEEP: Duration = Duration::from_secs(15);

impl RecentIngests {
    /// 새 실시간 스크린샷을 기록하고 기다리는 클립보드 워커를 깨웁니다.
    pub fn record(&self, path: PathBuf, width: u32, height: u32) {
        let now = Instant::now();
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.shots
            .retain(|s| now.saturating_duration_since(s.ingested_at) <= RECENT_KEEP);
        st.shots.push(RecentShot {
            ingested_at: now,
            path,
            width,
            height,
        });
        st.seq = st.seq.wrapping_add(1);
        self.cv.notify_all();
    }

    /// 지금 기록과 순서 번호를 함께 가져옵니다.
    pub fn snapshot_with_seq(&self) -> (u64, Vec<RecentShot>) {
        let st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        (st.seq, st.shots.clone())
    }

    /// 새 스크린샷이 들어오거나 `stop`이 켜지거나 `timeout`이 지날 때까지 기다립니다.
    /// 멈춤 신호가 없었으면 `true`를 돌려줍니다.
    pub fn wait_for_change(&self, seen_seq: u64, timeout: Duration, stop: &AtomicBool) -> bool {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let (_guard, _) = self
            .cv
            .wait_timeout_while(guard, timeout, |st| {
                st.seq == seen_seq && !stop.load(Ordering::Acquire)
            })
            .unwrap_or_else(PoisonError::into_inner);
        !stop.load(Ordering::Acquire)
    }

    /// 기다리는 워커를 즉시 깨웁니다(중지 시 사용).
    pub fn notify_all(&self) {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.seq = st.seq.wrapping_add(1);
        self.cv.notify_all();
    }
}

/// 감시 깊이 및 날짜별 폴더 정리 옵션.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchConfig {
    pub watch_subfolders: bool,
    pub organize_by_date: bool,
    pub date_folder_format: String,
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            watch_subfolders: false,
            organize_by_date: false,
            date_folder_format: DEFAULT_DATE_FOLDER_FORMAT.to_owned(),
        }
    }
}

impl WatchConfig {
    /// 하위 폴더 감시를 켰거나 날짜 정리가 켜져 있으면 재귀 감시를 씁니다.
    pub fn effective_recursive(&self) -> bool {
        self.watch_subfolders || self.organize_by_date
    }
}

/// 파이프라인 스레드가 받는 메시지. 감시 이벤트와 제어 명령이 한 채널로 들어와 순서대로 처리됩니다.
enum Msg {
    Watch(WatchEvent),
    /// 감시 폴더 목록과 감시·정리 옵션을 바꿉니다.
    Reconfigure {
        user: Vec<PathBuf>,
        implicit: Option<PathBuf>,
        config: WatchConfig,
    },
    /// WebP 변환이 끝나 [`ConversionGate`]가 보관했던 이벤트를 풀었습니다.
    Flush,
}

/// 파이프라인 스레드에 명령을 보내는 핸들. `app.manage()`로 등록합니다.
#[derive(Clone)]
pub struct PipelineHandle {
    tx: Sender<Msg>,
}

impl PipelineHandle {
    /// 감시 폴더와 재귀·정리 옵션을 바꿉니다.
    pub fn reconfigure(&self, user: Vec<PathBuf>, implicit: Option<PathBuf>, config: WatchConfig) {
        if self
            .tx
            .send(Msg::Reconfigure {
                user,
                implicit,
                config,
            })
            .is_err()
        {
            tracing::error!("pipeline thread is gone; folder change ignored");
        }
    }

    /// [`ConversionGate`]가 풀어 준 이벤트를 처리하게 합니다. 블로킹하지 않습니다.
    pub fn flush_parked(&self) {
        let _ = self.tx.send(Msg::Flush);
    }
}

/// 파이프라인 스레드를 띄웁니다. 스레드는 앱이 끝날 때까지 돕니다.
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    app: AppHandle,
    ocr: OcrHandle,
    index: Arc<Index>,
    gate: Arc<ConversionGate>,
    thumbs_dir: PathBuf,
    recent: Arc<RecentIngests>,
    user_folders: Vec<PathBuf>,
    implicit_folder: Option<PathBuf>,
    config: WatchConfig,
) -> anyhow::Result<PipelineHandle> {
    let (tx, rx) = mpsc::channel();
    let handle = PipelineHandle { tx: tx.clone() };
    thread::Builder::new()
        .name("catchup-pipeline".into())
        .spawn(move || {
            let pipeline = Pipeline {
                sink: Box::new(TauriSink { app, ocr }),
                index,
                gate,
                thumbs_dir,
                recent,
                folder_ids: HashMap::new(),
                user_folders: Vec::new(),
                implicit_folder: None,
                config: WatchConfig::default(),
            };
            pipeline.run(user_folders, implicit_folder, config, tx, rx);
        })
        .context("파이프라인 스레드를 시작할 수 없습니다")?;
    Ok(handle)
}

/// 파이프라인이 UI로 내보내는 이벤트. 테스트에서는 Tauri 없이 기록만 합니다.
pub trait EventSink: Send {
    fn emit_shot(&self, event: &str, shot: &ShotDto);
    fn emit_removed(&self, removed: ShotRemoved);
    /// 새 스크린샷을 색인했습니다(백필 포함, 썸네일 뒤). OCR 워커를 깨웁니다.
    fn shot_indexed(&self);
    /// 감시 중에 새 스크린샷이 들어왔습니다(백필은 제외). 트레이 아이콘을 바꾸고 미니 팝업을 띄웁니다.
    fn notify_new(&self, shot: &ShotDto);
    /// 감시 폴더가 정해졌거나 바뀌었습니다. WebP 변환기를 깨웁니다.
    fn folders_changed(&self) {}
}

struct TauriSink {
    app: AppHandle,
    ocr: OcrHandle,
}

impl EventSink for TauriSink {
    fn emit_shot(&self, event: &str, shot: &ShotDto) {
        if let Err(err) = self.app.emit(event, shot) {
            tracing::warn!(%err, event, "failed to emit");
        }
    }
    fn emit_removed(&self, removed: ShotRemoved) {
        let _ = self.app.emit(events::SHOT_REMOVED, removed);
    }
    fn shot_indexed(&self) {
        self.ocr.wake();
        if let Some(organize) = self
            .app
            .try_state::<crate::organize_queue::OrganizeHandle>()
        {
            organize.wake();
        }
    }
    fn notify_new(&self, shot: &ShotDto) {
        // 편집 창에서 저장한 파일은 사용자가 방금 만든 것이라 다시 알리지 않습니다(갤러리에는 들어감).
        if self
            .app
            .try_state::<crate::edited_saves::EditedSaves>()
            .is_some_and(|saves| saves.take(Path::new(&shot.path)))
        {
            tracing::debug!(id = shot.id, "edited image saved; not notifying");
            return;
        }
        crate::tray::notify_new(&self.app, shot.id);
        crate::popup::show_in_background(&self.app, shot);
    }
    fn folders_changed(&self) {
        if let Some(webp) = self.app.try_state::<crate::webp_queue::WebpHandle>() {
            webp.wake();
        }
        if let Some(organize) = self
            .app
            .try_state::<crate::organize_queue::OrganizeHandle>()
        {
            organize.wake();
        }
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
    /// WebP 변환 중인 경로의 이벤트를 보관합니다.
    pub gate: Arc<ConversionGate>,
    pub thumbs_dir: PathBuf,
    pub recent: Arc<RecentIngests>,
    pub folder_ids: HashMap<PathBuf, i64>,
    pub user_folders: Vec<PathBuf>,
    pub implicit_folder: Option<PathBuf>,
    pub config: WatchConfig,
}

impl Pipeline {
    fn run(
        mut self,
        user_folders: Vec<PathBuf>,
        implicit_folder: Option<PathBuf>,
        config: WatchConfig,
        tx: Sender<Msg>,
        rx: mpsc::Receiver<Msg>,
    ) {
        self.config = config;
        let added = self.set_folders_split(&user_folders, implicit_folder.as_deref());
        let effective = self.effective_folders();
        let recursive = self.config.effective_recursive();
        // 감시를 먼저 켜야 백필 중에 들어온 파일도 큐에 쌓입니다.
        let mut watcher = start_watcher(&effective, &tx, recursive);
        tracing::info!(folders = effective.len(), recursive, "pipeline started");
        for folder in &added {
            self.backfill(folder);
        }

        for msg in rx {
            match msg {
                Msg::Watch(event) => {
                    if let Some(event) = self.screen(event) {
                        self.handle(event);
                    }
                }
                Msg::Flush => self.flush_parked(),
                Msg::Reconfigure {
                    user,
                    implicit,
                    config,
                } => {
                    if self.same_config(&user, implicit.as_deref(), &config) {
                        continue;
                    }
                    let prev_keys = self.effective_keys();
                    let prev_recursive = self.config.effective_recursive();
                    self.config = config;
                    let added = self.set_folders_split(&user, implicit.as_deref());
                    let next_keys = self.effective_keys();
                    let next_recursive = self.config.effective_recursive();

                    if prev_recursive
                        && !next_recursive
                        && let Err(err) = self.forget_non_root_shots()
                    {
                        tracing::warn!("cannot forget subfolder shots: {err:#}");
                    }

                    if prev_keys != next_keys || prev_recursive != next_recursive {
                        let effective = self.effective_folders();
                        // 새 감시자를 먼저 켜고 옛 감시자를 끕니다.
                        let next = start_watcher(&effective, &tx, next_recursive);
                        drop(watcher);
                        watcher = next;
                        tracing::info!(
                            folders = effective.len(),
                            added = added.len(),
                            recursive = next_recursive,
                            "watch folders changed"
                        );
                        let to_backfill = if !prev_recursive && next_recursive {
                            effective
                        } else {
                            added
                        };
                        for folder in &to_backfill {
                            self.backfill(folder);
                        }
                    }
                }
            }
        }
        drop(watcher);
        tracing::info!("pipeline stopped");
    }

    fn effective_folders(&self) -> Vec<PathBuf> {
        self.folder_ids.keys().cloned().collect()
    }

    fn effective_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.folder_ids.keys().map(|f| path_key(f)).collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    fn same_config(&self, user: &[PathBuf], implicit: Option<&Path>, config: &WatchConfig) -> bool {
        same_folder_set(&self.user_folders, user)
            && self.config == *config
            && match (self.implicit_folder.as_deref(), implicit) {
                (None, None) => true,
                (Some(a), Some(b)) => same_path(a, b),
                _ => false,
            }
    }

    /// 지금 감시 중인 폴더 목록이 `folders`와 같은지(순서·대소문자 무시).
    #[cfg_attr(not(test), allow(dead_code))]
    fn same_folders(&self, folders: &[PathBuf]) -> bool {
        let mut next: Vec<String> = folders.iter().map(|f| path_key(f)).collect();
        next.sort_unstable();
        next.dedup();
        self.effective_keys() == next
    }

    /// 감시 폴더 목록을 `folders`로 바꿉니다. 암시 폴더 없이 사용자 폴더만 둘 때 씁니다.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_folders(&mut self, folders: &[PathBuf]) -> Vec<PathBuf> {
        self.set_folders_split(folders, None)
    }

    /// 감시 폴더 목록을 `user`(사용자 설정)와 `implicit`(클립보드 캡처 폴더 등)으로 바꿉니다.
    ///
    /// - 새 폴더는 만들고(없으면) DB에 등록합니다.
    /// - 사용자가 직접 뺀 폴더(`user`에 있다가 빠진 폴더)는 색인 행과 썸네일 캐시를 지웁니다(원본 아님).
    /// - 암시 폴더가 빠질 때(클립보드 캡처 끔)는 감시만 멈추고 기존 갤러리 항목은 그대로 둡니다.
    /// - 새로 추가된 폴더 목록을 돌려줍니다. 백필은 호출자가 감시를 켠 뒤에 합니다.
    pub fn set_folders_split(&mut self, user: &[PathBuf], implicit: Option<&Path>) -> Vec<PathBuf> {
        let mut combined: Vec<PathBuf> =
            Vec::with_capacity(user.len() + usize::from(implicit.is_some()));
        let mut wanted_keys: Vec<String> = Vec::new();
        for folder in user.iter().map(PathBuf::as_path).chain(implicit) {
            let key = path_key(folder);
            if !wanted_keys.contains(&key) {
                wanted_keys.push(key);
                combined.push(folder.to_path_buf());
            }
        }

        let prev_user_keys: Vec<String> = self.user_folders.iter().map(|f| path_key(f)).collect();
        let removed_effective: Vec<PathBuf> = self
            .folder_ids
            .keys()
            .filter(|f| !wanted_keys.contains(&path_key(f)))
            .cloned()
            .collect();
        let removed_user: Vec<PathBuf> = removed_effective
            .iter()
            .filter(|f| prev_user_keys.contains(&path_key(f)))
            .cloned()
            .collect();
        for folder in &removed_effective {
            self.folder_ids.remove(folder);
        }
        if !removed_user.is_empty()
            && let Err(err) = self.forget_folders(&removed_user)
        {
            tracing::warn!("cannot clean up removed folders: {err:#}");
        }

        let known: Vec<String> = self.folder_ids.keys().map(|f| path_key(f)).collect();
        let mut added = Vec::new();
        for folder in &combined {
            let key = path_key(folder);
            if known.contains(&key) || added.iter().any(|a: &PathBuf| path_key(a) == key) {
                continue;
            }
            if let Err(err) = fs::create_dir_all(folder) {
                tracing::warn!(%err, "cannot create watch folder");
            }
            match self.index.upsert_folder(folder) {
                Ok(id) => {
                    self.folder_ids.insert(folder.clone(), id);
                }
                Err(err) => tracing::warn!(%err, "cannot register watch folder"),
            }
            added.push(folder.clone());
        }

        self.user_folders = user.to_vec();
        self.implicit_folder = implicit.map(Path::to_path_buf);
        self.gate
            .set_watched_folders(self.folder_ids.values().copied().collect());
        self.sink.folders_changed();
        added
    }

    /// `path`를 소유한 감시 폴더와 그 DB id. 재귀 감시 시 가장 깊은 일치 폴더(예: `Catchup`)를 고릅니다.
    fn owner_folder(&self, path: &Path) -> Option<(PathBuf, i64)> {
        if !self.config.effective_recursive() {
            let parent = path.parent()?;
            return self
                .folder_ids
                .iter()
                .find(|(root, _)| same_path(root, parent))
                .map(|(root, &id)| (root.clone(), id));
        }
        let best = self
            .folder_ids
            .iter()
            .filter(|(root, _)| organizer::is_under_dir(path, root))
            .max_by_key(|(root, _)| path_key(root).len())
            .map(|(root, &id)| (root.clone(), id))?;
        if has_hidden_relative_dir(path, &best.0) {
            return None;
        }
        Some(best)
    }

    /// 뺀 폴더 아래 파일의 색인 행과 썸네일 캐시를 지웁니다(원본 아님).
    fn forget_folders(&self, folders: &[PathBuf]) -> anyhow::Result<()> {
        let count = self.forget_where(|shot| {
            folders
                .iter()
                .any(|rem| organizer::is_under_dir(&shot.path, rem))
                && self.owner_folder(&shot.path).is_none()
        })?;
        tracing::info!(count, "forgot shots of removed folders");
        Ok(())
    }

    /// 하위 폴더 감시를 껐을 때, 사용자 폴더 하위 폴더에 있던 색인 행을 정리합니다(원본과 `Catchup` 제외).
    fn forget_non_root_shots(&self) -> anyhow::Result<()> {
        let count = self.forget_where(|shot| self.owner_folder(&shot.path).is_none())?;
        if count > 0 {
            tracing::info!(count, "forgot subfolder shots");
        }
        Ok(())
    }

    /// 파일에서 온 행 중 `doomed`가 고른 행의 색인과 썸네일 캐시를 지웁니다(원본은 건드리지 않음).
    /// 목록을 다 읽은 뒤에 지워서 페이지 커서가 흔들리지 않게 합니다. 지운 행 수를 돌려줍니다.
    fn forget_where(&self, doomed: impl Fn(&Shot) -> bool) -> anyhow::Result<usize> {
        let mut found = Vec::new();
        let mut cursor: Option<Cursor> = None;
        loop {
            let page = self.index.list_shots(cursor, SCAN_PAGE)?;
            found.extend(
                page.items
                    .into_iter()
                    .filter(|shot| shot.source == ShotSource::File && doomed(shot)),
            );
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        for shot in &found {
            self.forget(shot)?;
        }
        Ok(found.len())
    }

    /// 감시 폴더 밖의 이벤트를 거릅니다. 감시자를 바꾸는 동안 옛 감시자가 보낸 이벤트가 뺀 폴더의 파일을
    /// 다시 색인하지 않도록 합니다. 폴더 밖으로 이름이 바뀐 파일은 지워진 것으로 봅니다.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn screen(&self, event: WatchEvent) -> Option<WatchEvent> {
        match event {
            WatchEvent::Created(path) => self
                .owner_folder(&path)
                .is_some()
                .then_some(WatchEvent::Created(path)),
            WatchEvent::Removed(path) => Some(WatchEvent::Removed(path)),
            WatchEvent::Renamed { from, to } => {
                if self.owner_folder(&to).is_some() {
                    Some(WatchEvent::Renamed { from, to })
                } else {
                    Some(WatchEvent::Removed(from))
                }
            }
        }
    }

    /// 감시 이벤트 하나를 처리합니다. 먼저 [`ConversionGate`]가 풀어 준 이벤트를 도착 순서대로 처리하고,
    /// 이 이벤트가 변환 중인 경로에 닿으면 처리하지 않고 관문에 맡깁니다.
    pub fn handle(&self, event: WatchEvent) {
        self.flush_parked();
        if let Some(event) = self.gate.park(event) {
            self.apply(event);
        }
    }

    /// 변환이 끝나 풀려난 이벤트를 처리합니다.
    pub fn flush_parked(&self) {
        for event in self.gate.take_released() {
            self.apply(event);
        }
    }

    fn apply(&self, event: WatchEvent) {
        let result = match event {
            // 늦게 도착한 이벤트일 수 있습니다(예: 변환이 실패해 지운 `.webp`). 없는 파일은 조용히 넘깁니다.
            WatchEvent::Created(path) if !path.is_file() => {
                tracing::debug!(path = %path.display(), "created file is already gone");
                Ok(())
            }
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
        let mut files = Vec::new();
        self.collect_images(
            folder,
            folder,
            self.config.effective_recursive(),
            &mut files,
        );
        files.sort_by_key(|(_, t)| Reverse(*t));

        let total = files.len();
        for (path, _) in &files {
            if let Err(err) = self.ingest(path, Origin::Backfill) {
                tracing::debug!(path = %path.display(), "backfill skipped: {err:#}");
            }
        }
        if let Err(err) = self.forget_missing(folder) {
            tracing::warn!("cannot drop rows of missing files: {err:#}");
        }
        tracing::info!(total, "backfill finished");
    }

    /// 앱이 꺼져 있는 동안 지워지거나 옮겨진 파일의 색인 행과 썸네일 캐시를 지웁니다(원본은 이미 없음).
    /// 폴더 자체를 읽을 수 없으면(빠진 외장 드라이브 등) OCR 결과를 잃지 않도록 아무것도 지우지 않습니다.
    fn forget_missing(&self, folder: &Path) -> anyhow::Result<()> {
        if fs::read_dir(folder).is_err() {
            return Ok(());
        }
        let count = self.forget_where(|shot| {
            self.owner_folder(&shot.path)
                .is_some_and(|(root, _)| same_path(&root, folder))
                && !self.gate.is_held(&shot.path)
                && matches!(
                    fs::symlink_metadata(&shot.path),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound
                )
        })?;
        if count > 0 {
            tracing::info!(count, "forgot shots whose files are gone");
        }
        Ok(())
    }

    fn collect_images(
        &self,
        dir: &Path,
        root: &Path,
        recursive: bool,
        out: &mut Vec<(PathBuf, i64)>,
    ) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!(%err, "cannot read watch folder");
                return;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            if entry.file_type().is_ok_and(|t| t.is_symlink()) {
                continue;
            }
            let p = entry.path();
            if p.is_dir() {
                if !recursive {
                    continue;
                }
                let hidden = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|s| s.starts_with('.') || s.starts_with('~'));
                if hidden {
                    continue;
                }
                // Catchup 등 따로 등록된 루트는 그 루트의 backfill이 맡으므로 여기서 훑지 않습니다.
                let other_root = !same_path(&p, root)
                    && self.folder_ids.keys().any(|other| same_path(other, &p));
                if !other_root {
                    self.collect_images(&p, root, recursive, out);
                }
            } else if p.is_file() && is_watched_image(&p) && !self.gate.is_held(&p) {
                let t = modified_ms(&p).unwrap_or(0);
                out.push((p, t));
            }
        }
    }

    /// 새 파일을 색인하고 썸네일을 만듭니다. 이미 처리된 파일이면 아무것도 하지 않습니다.
    pub fn ingest(&self, path: &Path, origin: Origin) -> anyhow::Result<()> {
        let started = Instant::now();
        let path = normalize_path(path);
        let is_implicit = self.implicit_folder.as_deref().is_some_and(|implicit| {
            organizer::is_direct_child_of(&path, implicit)
                || organizer::is_under_dir(&path, implicit)
        });

        // 날짜 폴더 정리는 여기서 하지 않습니다. `organize_queue`가 만든 지 1시간이 지난 장만 옮깁니다.
        if let Some(mut shot) = self.index.find_by_path(&path)? {
            if shot.hidden {
                return Ok(());
            }
            // 실시간 이벤트로 같은 경로가 다시 들어오면 덮어쓴 것인지 해시로 확인합니다(시작 백필은 건너뜀).
            // 앱 자신의 쓰기(WebP 변환, 날짜 폴더 이동)는 변환기·정리기가 행의 해시를 이미 맞춰 두므로
            // 같은 내용으로 보고 여기서 아무것도 하지 않습니다.
            if origin == Origin::Live && self.refresh_if_overwritten(&shot, &path)? {
                return Ok(());
            }
            // 이전 버전이 색인한 행은 색 프로필을 아직 모릅니다. 청크 머리만 읽으므로 가볍습니다.
            if shot.color_profile.is_none()
                && let Ok(has_profile) = imaging::has_color_profile(&path)
            {
                self.index.set_color_profile(shot.id, has_profile)?;
                shot.color_profile = Some(has_profile);
                if has_profile {
                    self.sink.emit_shot(events::SHOT_UPDATED, &to_dto(&shot));
                }
            }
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
        // 실시간으로 들어온 파일은 파일 시각이 옛날이어도(복사·이동) 방금 들어온 것으로 정렬합니다.
        // 시작 백필은 파일 시각을 그대로 씁니다. 날짜 폴더 정리와 "만든 날짜" 검색도 이 값을 따릅니다.
        let mtime = modified_ms(&path);
        let created_at = match origin {
            Origin::Live => mtime.map_or_else(now_ms, |m| m.max(now_ms())),
            Origin::Backfill => mtime.unwrap_or_else(now_ms),
        };
        let mut new = NewShot::new(path.clone(), ShotSource::File, created_at);
        new.folder_id = self
            .owner_folder(&path)
            .map(|(_, id)| id)
            .or_else(|| path.parent().and_then(|p| self.folder_ids.get(p)).copied());
        new.width = Some(info.width);
        new.height = Some(info.height);
        new.bytes = Some(info.bytes);
        new.hash = Some(hash.to_vec());
        new.format = Some(info.kind.as_str().to_owned());
        new.color_profile = imaging::has_color_profile(&path).ok();

        let shot = self.index.insert_shot(&new)?;
        // Snipping Tool 자동 저장과 클립보드 캡처가 겹치지 않도록 실시간 감시로 들어온 파일을 기록합니다.
        if origin == Origin::Live && !is_implicit {
            self.recent.record(path.clone(), info.width, info.height);
        }
        // 1초 목표(M1)를 위해 썸네일을 기다리지 않고 먼저 알립니다. 갤러리는 스켈레톤을 보여 주다가
        // `shot:updated`로 썸네일을 채웁니다. 썸네일이 실패해도 목록에는 남습니다.
        let dto = to_dto(&shot);
        self.sink.emit_shot(events::SHOT_NEW, &dto);
        if origin == Origin::Live {
            self.sink.notify_new(&dto);
        }
        tracing::debug!(
            id = shot.id,
            path = %path.display(),
            elapsed_ms = elapsed_ms(started),
            "indexed"
        );
        match self.make_thumb(shot) {
            Ok(shot) => {
                self.sink.emit_shot(events::SHOT_UPDATED, &to_dto(&shot));
                tracing::debug!(elapsed_ms = elapsed_ms(started), "thumbnail ready");
            }
            Err(err) => tracing::warn!("thumbnail failed: {err:#}"),
        }
        // OCR은 알림·썸네일 뒤에 돌아 1초 예산에 끼어들지 않습니다.
        self.sink.shot_indexed();
        Ok(())
    }

    /// 색인된 경로의 파일 내용이 바뀌었으면(해시가 다름) 이미지 정보·해시를 갱신하고 썸네일을 다시 만들고
    /// OCR을 다시 대기로 돌린 뒤 `shot:updated`를 보냅니다. 갱신했으면 `true`.
    /// 같은 내용이거나 해시를 알 수 없으면(옛 행, 읽기 실패) 아무것도 하지 않고 `false`.
    fn refresh_if_overwritten(&self, shot: &Shot, path: &Path) -> anyhow::Result<bool> {
        let (Some(old), Ok(hash)) = (shot.hash.as_deref(), imaging::hash_file(path)) else {
            return Ok(false);
        };
        if old == hash.as_slice() {
            return Ok(false);
        }
        let info = imaging::probe(path).context("이미지 정보를 읽을 수 없습니다")?;
        let mut new = NewShot::new(path.to_path_buf(), ShotSource::File, shot.created_at);
        new.width = Some(info.width);
        new.height = Some(info.height);
        new.bytes = Some(info.bytes);
        new.hash = Some(hash.to_vec());
        new.format = Some(info.kind.as_str().to_owned());
        new.color_profile = imaging::has_color_profile(path).ok();
        self.index.replace_content(shot.id, &new)?;
        let mut fresh = shot.clone();
        fresh.width = new.width;
        fresh.height = new.height;
        fresh.bytes = new.bytes;
        fresh.hash = new.hash;
        fresh.format = new.format;
        fresh.color_profile = new.color_profile;
        fresh.ocr_status = catchup_index::OcrStatus::Pending;
        fresh.ocr_text = None;
        let fresh = match self.make_thumb(fresh.clone()) {
            Ok(shot) => shot,
            Err(err) => {
                tracing::warn!("thumbnail failed: {err:#}");
                fresh
            }
        };
        tracing::debug!(id = fresh.id, "overwritten file refreshed");
        self.sink.emit_shot(events::SHOT_UPDATED, &to_dto(&fresh));
        self.sink.shot_indexed();
        Ok(true)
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
        self.forget(&shot)
    }

    /// 색인 행과 썸네일 캐시를 지우고 UI에 알립니다. 원본 파일은 건드리지 않습니다.
    fn forget(&self, shot: &Shot) -> anyhow::Result<()> {
        self.index.remove_by_path(&shot.path)?;
        if let Some(thumb) = &shot.thumb_path {
            let _ = fs::remove_file(thumb); // 앱 캐시라 지워도 됩니다(원본 아님).
        }
        self.sink.emit_removed(ShotRemoved { id: shot.id });
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> anyhow::Result<()> {
        let (from, to) = (normalize_path(from), normalize_path(to));
        let source = self.index.find_by_path(&from)?;
        if let Some(existing) = self.index.find_by_path(&to)? {
            match source {
                // `from`을 모르는데 `to`는 이미 같은 내용으로 색인돼 있으면 앱이 직접 옮기고(날짜 폴더
                // 정리) 먼저 색인한 파일입니다. 지웠다 다시 넣으면 알림이 두 번 뜨므로 그대로 둡니다.
                None if existing.hash.as_deref()
                    == imaging::hash_file(&to).ok().as_ref().map(|h| h.as_slice()) =>
                {
                    return Ok(());
                }
                // 모르는 파일이 색인된 파일을 덮어썼습니다. 옛 행을 지우고 아래에서 새 파일로 넣습니다.
                None => self.remove(&to)?,
                // `to` 자리에 있던 다른 행은 rename_path가 지우므로, 그 썸네일 캐시와 UI 항목도 정리합니다.
                Some(source) if source.id != existing.id => self.remove(&to)?,
                Some(_) => {}
            }
        }
        if !self.index.rename_path(&from, &to)? {
            // 모르는 파일이 이미지 이름으로 바뀌었으면 새 파일로 봅니다.
            return self.ingest(&to, Origin::Live);
        }
        if let Some(shot) = self.index.find_by_path(&to)?
            && !shot.hidden
        {
            self.sink.emit_shot(events::SHOT_UPDATED, &to_dto(&shot));
        }
        Ok(())
    }
}

fn has_hidden_relative_dir(path: &Path, root: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let root_count = root.components().count();
    for comp in parent.components().skip(root_count) {
        if let std::path::Component::Normal(name) = comp
            && name
                .to_str()
                .is_some_and(|s| s.starts_with('.') || s.starts_with('~'))
        {
            return true;
        }
    }
    false
}

fn same_folder_set(a: &[PathBuf], b: &[PathBuf]) -> bool {
    let normalize_keys = |list: &[PathBuf]| {
        let mut keys: Vec<String> = list.iter().map(|f| path_key(f)).collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    };
    normalize_keys(a) == normalize_keys(b)
}

/// `folders`를 감시하는 감시자를 켭니다. 감시자 이벤트는 전용 스레드가 파이프라인 채널로 옮기고,
/// 감시자를 드롭하면 그 스레드도 끝납니다. 접근할 수 없는 폴더는 빼고 감시합니다.
fn start_watcher(folders: &[PathBuf], tx: &Sender<Msg>, recursive: bool) -> Option<ShotWatcher> {
    let reachable: Vec<PathBuf> = folders.iter().filter(|f| f.is_dir()).cloned().collect();
    if reachable.len() < folders.len() {
        tracing::warn!(
            skipped = folders.len() - reachable.len(),
            "some watch folders are not reachable"
        );
    }
    let (watch_tx, watch_rx) = mpsc::channel();
    let opts = WatchOptions {
        recursive,
        ..WatchOptions::default()
    };
    let watcher = match ShotWatcher::start_with(&reachable, watch_tx, opts) {
        Ok(watcher) => watcher,
        Err(err) => {
            tracing::error!(%err, "failed to start folder watcher");
            return None;
        }
    };
    let tx = tx.clone();
    let forwarded = thread::Builder::new()
        .name("catchup-watch-forward".into())
        .spawn(move || {
            for event in watch_rx {
                if tx.send(Msg::Watch(event)).is_err() {
                    break;
                }
            }
        });
    if let Err(err) = forwarded {
        tracing::error!(%err, "failed to start watch forwarder");
        return None;
    }
    Some(watcher)
}

/// 단계별 시간 로그용: `since`부터 지난 밀리초.
fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// 색인 행을 UI DTO로 바꿉니다.
pub fn to_dto(shot: &Shot) -> ShotDto {
    ShotDto {
        is_new: catchup_core::is_new(shot.created_at, shot.used_at, now_ms()),
        snippet: None,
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
        color_profile: shot.color_profile == Some(true),
        content_rev: content_rev(shot.hash.as_deref()),
    }
}

/// 파일 해시 앞 8바이트로 만든 내용 판 값. 해시가 없으면 0.
fn content_rev(hash: Option<&[u8]>) -> i64 {
    hash.and_then(|h| h.first_chunk::<8>())
        .map_or(0, |b| i64::from_le_bytes(*b))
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
        fn shot_indexed(&self) {
            self.0.lock().unwrap().push("ocr:wake".to_owned());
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
            gate: Arc::new(ConversionGate::default()),
            thumbs_dir: thumbs,
            recent: Arc::new(RecentIngests::default()),
            folder_ids: HashMap::new(),
            user_folders: Vec::new(),
            implicit_folder: None,
            config: WatchConfig::default(),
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
            vec![
                "shot:new a.png",
                "tray:new a.png",
                "shot:updated a.png",
                "ocr:wake"
            ]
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
    fn overwriting_an_indexed_file_refreshes_thumbnail_hash_and_ocr() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, rec) = pipeline(dir);
        let shot = dir.join("o.png");
        png(&shot, 64, 40);
        p.handle(WatchEvent::Created(shot.clone()));
        let key = normalize_path(&shot);
        let before = p.index.find_by_path(&key).unwrap().unwrap();
        p.index
            .set_ocr(before.id, catchup_index::OcrStatus::Done, Some("옛 글자"))
            .unwrap();
        rec.0.lock().unwrap().clear();

        // 같은 내용으로 다시 알려도 아무 일도 없습니다.
        p.handle(WatchEvent::Created(shot.clone()));
        assert!(log(&rec).is_empty(), "{:?}", log(&rec));
        assert_eq!(
            p.index.find_by_path(&key).unwrap().unwrap().ocr_text,
            Some("옛 글자".to_owned())
        );

        // 같은 경로에 다른 이미지를 덮어씁니다.
        png(&shot, 100, 80);
        p.handle(WatchEvent::Created(shot.clone()));

        let after = p.index.find_by_path(&key).unwrap().unwrap();
        assert_eq!(after.id, before.id);
        assert_eq!((after.width, after.height), (Some(100), Some(80)));
        assert_ne!(after.hash, before.hash);
        assert_ne!(to_dto(&after).content_rev, to_dto(&before).content_rev);
        assert_eq!(after.created_at, before.created_at);
        assert_eq!(after.ocr_status, catchup_index::OcrStatus::Pending);
        assert_eq!(after.ocr_text, None);
        let thumb = after.thumb_path.unwrap();
        assert_eq!(imaging::probe(&thumb).unwrap().width, 100);
        // 새 스크린샷 알림은 없고 갱신 이벤트와 OCR 깨우기만 나갑니다.
        assert_eq!(log(&rec), vec!["shot:updated o.png", "ocr:wake"]);
    }

    #[test]
    fn live_ingest_sorts_old_mtime_files_to_the_top_but_backfill_keeps_file_time() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, _rec) = pipeline(dir);
        let old_time = SystemTime::now() - Duration::from_secs(30 * 24 * 3600);
        let set_old = |path: &Path| {
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old_time)
                .unwrap();
        };
        let live = dir.join("live.png");
        let boot = dir.join("boot.png");
        png(&live, 8, 8);
        png(&boot, 8, 8);
        set_old(&live);
        set_old(&boot);
        let old_ms = modified_ms(&live).unwrap();

        let before = now_ms();
        p.handle(WatchEvent::Created(live.clone()));
        p.ingest(&boot, Origin::Backfill).unwrap();

        let live_row = p
            .index
            .find_by_path(&normalize_path(&live))
            .unwrap()
            .unwrap();
        let boot_row = p
            .index
            .find_by_path(&normalize_path(&boot))
            .unwrap()
            .unwrap();
        assert!(live_row.created_at >= before, "live uses detection time");
        assert!(boot_row.created_at <= old_ms + 1000, "backfill keeps mtime");
        let top = p.index.list_shots(None, 10).unwrap().items;
        assert_eq!(top[0].id, live_row.id);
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
                "ocr:wake",
                "shot:updated d.png",
                "shot:new e.png",
                "tray:new e.png",
                "shot:updated e.png",
                "ocr:wake",
            ]
        );
    }

    #[test]
    fn color_profile_is_recorded_on_ingest_and_filled_in_for_old_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (p, _rec) = pipeline(dir);
        let plain = dir.join("plain.png");
        png(&plain, 8, 8);
        p.ingest(&plain, Origin::Backfill).unwrap();
        let row = p
            .index
            .find_by_path(&normalize_path(&plain))
            .unwrap()
            .unwrap();
        assert_eq!(row.color_profile, Some(false));

        // 이전 버전이 색인한 행(색 프로필 모름)은 다음 백필에서 채웁니다.
        let old = dir.join("old.png");
        png(&old, 8, 8);
        p.index
            .insert_shot(&NewShot::new(normalize_path(&old), ShotSource::File, 1))
            .unwrap();
        p.ingest(&old, Origin::Backfill).unwrap();
        let row = p
            .index
            .find_by_path(&normalize_path(&old))
            .unwrap()
            .unwrap();
        assert_eq!(row.color_profile, Some(false));
    }

    #[test]
    fn backfill_drops_rows_of_files_deleted_while_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut p, rec) = pipeline(root);
        let shots = normalize_path(&root.join("Screenshots"));
        fs::create_dir_all(&shots).unwrap();
        p.set_folders_split(std::slice::from_ref(&shots), None);
        let kept = shots.join("kept.png");
        let gone = shots.join("gone.png");
        png(&kept, 8, 8);
        png(&gone, 8, 8);
        p.backfill(&shots);
        assert_eq!(p.index.list_shots(None, 10).unwrap().items.len(), 2);

        // 앱이 꺼져 있는 동안 지워짐.
        fs::remove_file(&gone).unwrap();
        rec.0.lock().unwrap().clear();
        p.backfill(&shots);

        let rows = p.index.list_shots(None, 10).unwrap().items;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, normalize_path(&kept));
        assert!(log(&rec).iter().any(|l| l.starts_with("shot:removed")));

        // 폴더째 읽을 수 없으면(빠진 드라이브) 아무것도 지우지 않습니다.
        fs::remove_dir_all(&shots).unwrap();
        p.backfill(&shots);
        assert_eq!(p.index.list_shots(None, 10).unwrap().items.len(), 1);
    }

    #[test]
    fn backfill_indexes_newest_first_and_wakes_ocr_without_progress() {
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
                "ocr:wake",
                "shot:new old.png",
                "shot:updated old.png",
                "ocr:wake",
            ]
        );
    }

    #[test]
    fn reconfigure_backfills_new_folders_and_forgets_removed_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut p, rec) = pipeline(root);
        let a = root.join("A");
        let b = root.join("B");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let a1 = a.join("a1.png");
        let b1 = b.join("b1.png");
        png(&a1, 8, 8);
        png(&b1, 8, 8);

        let added = p.set_folders(&[normalize_path(&a)]);
        assert_eq!(added, vec![normalize_path(&a)]);
        p.backfill(&a);
        let row = p.index.find_by_path(&normalize_path(&a1)).unwrap().unwrap();
        let thumb = row.thumb_path.clone().unwrap();
        assert!(thumb.exists());
        rec.0.lock().unwrap().clear();

        // A를 빼고 B를 더합니다.
        let added = p.set_folders(&[normalize_path(&b)]);
        assert_eq!(added, vec![normalize_path(&b)]);
        // 썸네일 캐시는 바로 지워집니다(재사용된 id로 다시 생길 수 있어 백필 전에 봅니다).
        assert!(!thumb.exists());
        for folder in &added {
            p.backfill(folder);
        }

        assert_eq!(
            log(&rec),
            vec![
                format!("shot:removed {}", row.id),
                "shot:new b1.png".to_owned(),
                "shot:updated b1.png".to_owned(),
                "ocr:wake".to_owned(),
            ]
        );
        // 행은 지워지고, 원본은 그대로입니다.
        assert!(
            p.index
                .find_by_path(&normalize_path(&a1))
                .unwrap()
                .is_none()
        );
        assert!(a1.exists());
        assert!(
            p.index
                .find_by_path(&normalize_path(&b1))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn keeping_a_folder_keeps_its_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut p, rec) = pipeline(root);
        let a = normalize_path(&root.join("A"));
        let b = normalize_path(&root.join("B"));
        fs::create_dir_all(&a).unwrap();
        png(&a.join("keep.png"), 8, 8);
        p.set_folders(std::slice::from_ref(&a));
        p.backfill(&a);
        rec.0.lock().unwrap().clear();

        // 대소문자만 다른 같은 폴더 + 새 폴더: A는 그대로, B만 추가됩니다.
        let a_upper = PathBuf::from(a.to_string_lossy().to_uppercase());
        let added = p.set_folders(&[a_upper.clone(), b.clone()]);
        assert_eq!(added, vec![b.clone()]);
        assert!(log(&rec).is_empty());
        assert!(p.same_folders(&[b, a_upper]));
        assert!(
            p.index
                .find_by_path(&normalize_path(&a.join("keep.png")))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn events_outside_watched_folders_are_screened() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut p, _rec) = pipeline(root);
        let a = normalize_path(&root.join("A"));
        let gone = normalize_path(&root.join("Gone"));
        p.set_folders(std::slice::from_ref(&a));

        let inside = a.join("x.png");
        let outside = gone.join("y.png");
        assert_eq!(
            p.screen(WatchEvent::Created(inside.clone())),
            Some(WatchEvent::Created(inside.clone()))
        );
        assert_eq!(p.screen(WatchEvent::Created(outside.clone())), None);
        assert_eq!(
            p.screen(WatchEvent::Removed(outside.clone())),
            Some(WatchEvent::Removed(outside.clone()))
        );
        // 감시 폴더 밖으로 옮겨진 파일은 지워진 것으로 봅니다.
        assert_eq!(
            p.screen(WatchEvent::Renamed {
                from: inside.clone(),
                to: outside,
            }),
            Some(WatchEvent::Removed(inside))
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

    #[test]
    fn recursive_backfill_and_deepest_owner_keep_catchup_and_hidden_dirs_clean() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut p, _rec) = pipeline(root);
        let shots = normalize_path(&root.join("Screenshots"));
        let catchup = normalize_path(&shots.join("Catchup"));
        let sub = normalize_path(&shots.join("2026-12-08"));
        let hidden = normalize_path(&shots.join(".hidden"));
        fs::create_dir_all(&catchup).unwrap();
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&hidden).unwrap();
        png(&sub.join("sub.png"), 16, 16);
        png(&catchup.join("edit.png"), 16, 16);
        png(&hidden.join("skip.png"), 16, 16);

        p.config.watch_subfolders = true;
        let added = p.set_folders_split(std::slice::from_ref(&shots), Some(&catchup));
        for folder in &added {
            p.backfill(folder);
        }

        let sub_row = p
            .index
            .find_by_path(&normalize_path(&sub.join("sub.png")))
            .unwrap()
            .unwrap();
        let edit_row = p
            .index
            .find_by_path(&normalize_path(&catchup.join("edit.png")))
            .unwrap()
            .unwrap();
        assert_eq!(sub_row.folder_id, Some(p.folder_ids[&shots]));
        assert_eq!(edit_row.folder_id, Some(p.folder_ids[&catchup]));
        assert!(
            p.index
                .find_by_path(&normalize_path(&hidden.join("skip.png")))
                .unwrap()
                .is_none()
        );
        assert!(
            p.screen(WatchEvent::Created(hidden.join("live.png")))
                .is_none()
        );

        // 하위 폴더 감시를 끄면 sub.png 행은 사라지고(파일은 유지), Catchup의 edit.png는 남습니다.
        p.config.watch_subfolders = false;
        p.forget_non_root_shots().unwrap();
        assert!(
            p.index
                .find_by_path(&normalize_path(&sub.join("sub.png")))
                .unwrap()
                .is_none()
        );
        assert!(sub.join("sub.png").is_file());
        assert!(
            p.index
                .find_by_path(&normalize_path(&catchup.join("edit.png")))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn live_ingest_keeps_root_screenshots_in_place_until_the_delay_passes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut p, _rec) = pipeline(root);
        let shots = normalize_path(&root.join("Screenshots"));
        let catchup = normalize_path(&shots.join("Catchup"));
        fs::create_dir_all(&shots).unwrap();
        fs::create_dir_all(&catchup).unwrap();
        p.config = WatchConfig {
            watch_subfolders: true,
            organize_by_date: true,
            date_folder_format: "yyyy-MM".into(),
        };
        p.set_folders_split(std::slice::from_ref(&shots), Some(&catchup));

        let live = shots.join("shot.png");
        png(&live, 32, 32);
        p.handle(WatchEvent::Created(live.clone()));

        // (a) 수집 직후에는 원래 경로에 그대로 있고 그 경로로 색인됩니다.
        assert!(live.is_file(), "live shot must stay in place");
        let row = p
            .index
            .find_by_path(&normalize_path(&live))
            .unwrap()
            .unwrap();
        p.index
            .set_ocr(row.id, catchup_index::OcrStatus::Done, Some("남는 글자"))
            .unwrap();

        // 지연이 지나기 전에는 옮기지 않고, 마감 시각만 알려 줍니다.
        let now = now_ms();
        let day = 60 * 60 * 1000;
        let early = organizer::organize_due(
            &p.index,
            &p.gate,
            std::slice::from_ref(&shots),
            Some(&catchup),
            "yyyy-MM",
            day,
            now,
            |_| {},
            &|| {},
        )
        .unwrap();
        assert_eq!(early.moved, 0);
        assert!(early.next_at.is_some_and(|at| at > now));
        assert!(live.is_file());

        // (c) WebP 변환 등으로 gate가 잡은 장은 건너뛰고 나중에 다시 봅니다.
        let release = || {};
        let hold = p.gate.hold(&[&live], &release);
        let held = organizer::organize_due(
            &p.index,
            &p.gate,
            std::slice::from_ref(&shots),
            Some(&catchup),
            "yyyy-MM",
            0,
            now_ms(),
            |_| {},
            &|| {},
        )
        .unwrap();
        assert_eq!(held.moved, 0);
        assert!(held.next_at.is_some());
        assert!(live.is_file());
        drop(hold);

        // (b) 지연이 지난 뒤에는 날짜 폴더로 옮기고 행(id, OCR 텍스트)이 유지됩니다.
        let mut updated = Vec::new();
        let due = organizer::organize_due(
            &p.index,
            &p.gate,
            std::slice::from_ref(&shots),
            Some(&catchup),
            "yyyy-MM",
            0,
            now_ms(),
            |s| updated.push(s.path.clone()),
            &|| {},
        )
        .unwrap();
        assert_eq!(due.moved, 1);
        assert!(!live.exists());
        let after = p.index.list_shots(None, 10).unwrap().items;
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, row.id);
        assert_eq!(after[0].ocr_text.as_deref(), Some("남는 글자"));
        assert!(after[0].path.is_file());
        assert_eq!(
            after[0].path.parent().and_then(|d| d.parent()),
            Some(shots.as_path())
        );
        assert_eq!(updated, vec![after[0].path.clone()]);
    }

    #[test]
    fn late_rename_event_for_an_organized_shot_keeps_its_row() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut p, rec) = pipeline(root);
        let shots = normalize_path(&root.join("Screenshots"));
        fs::create_dir_all(&shots).unwrap();
        p.config = WatchConfig {
            watch_subfolders: true,
            organize_by_date: true,
            date_folder_format: "yyyy-MM-dd".into(),
        };
        p.set_folders_split(std::slice::from_ref(&shots), None);

        let live = shots.join("shot.png");
        png(&live, 32, 32);
        p.handle(WatchEvent::Created(live.clone()));
        organizer::organize_due(
            &p.index,
            &p.gate,
            std::slice::from_ref(&shots),
            None,
            "yyyy-MM-dd",
            0,
            now_ms(),
            |_| {},
            &|| {},
        )
        .unwrap();
        let first = p.index.list_shots(None, 10).unwrap().items;
        assert_eq!(first.len(), 1);
        let moved = first[0].path.clone();
        assert_ne!(moved, normalize_path(&live));

        // 감시기가 방금 앱이 한 이동을 뒤늦게 rename 한 쌍으로 알려 줍니다.
        p.handle(WatchEvent::Renamed {
            from: normalize_path(&live),
            to: moved.clone(),
        });

        let after = p.index.list_shots(None, 10).unwrap().items;
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, first[0].id, "row must survive the late rename");
        let log = log(&rec);
        assert_eq!(log.iter().filter(|l| l.starts_with("tray:new")).count(), 1);
        assert!(
            !log.iter().any(|l| l.starts_with("shot:removed")),
            "{log:?}"
        );
    }
}
