//! OCR 대기열: 전용 스레드 하나가 `ocr_status = pending`인 스크린샷의 글자를 읽어 색인에 넣습니다(M3).
//!
//! - 폴링하지 않습니다. 스레드는 [`Signal`]에서 잠들어 있다가, 시작할 때 한 번과 파이프라인이 새 스크린샷을
//!   색인할 때마다([`OcrHandle::wake`]) 깨어나 대기열이 빌 때까지 최신순으로 처리합니다.
//! - 엔진을 쓸 수 없으면(`Unsupported`, `NoLanguage`) 한 번 info로 남기고 모든 스크린샷을 대기로 둡니다.
//!   OCR 언어를 나중에 설치하면 앱을 다시 켤 때 이어서 읽습니다.
//! - 진행률(`index:progress`)은 한 "회차"(대기열이 찼다가 빌 때까지) 동안 [`PROGRESS_EVERY`]마다 최대 한 번,
//!   그리고 끝에 반드시 `done == total`로 한 번 보냅니다. 회차 중에 들어온 스크린샷은 `total`을 늘립니다.
//!
//! 개인정보: 읽은 텍스트는 로그에 남기지 않습니다. 파일 경로는 `debug!`에서만 남깁니다.
//!
//! TODO(M4): 전원 정책 Scheduler가 워커 수(Normal 2 / Throttle 1 + 작업 간 1초 / Paused 0)를 정하고,
//! 워커 스레드에 EcoQoS를 겁니다. 지금은 워커 하나가 쉬지 않고 처리합니다.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use catchup_core::{IndexProgress, events};
use catchup_index::{Index, OcrStatus, Shot};
use catchup_ocr::{Error as OcrError, OcrEngine};
use tauri::{AppHandle, Emitter};

/// 진행률 이벤트 사이의 최소 간격.
pub const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// 대기 중인 스크린샷을 한 번에 읽어 오는 개수.
const BATCH: u32 = 32;

/// 워커에 일을 알리는 신호. 깨움은 쌓이지 않고 "한 번 더 확인하라"는 표시 하나로 합쳐집니다.
#[derive(Default)]
struct Signal {
    state: Mutex<SignalState>,
    cv: Condvar,
}

#[derive(Default)]
struct SignalState {
    woken: bool,
    stopped: bool,
}

impl Signal {
    fn lock(&self) -> MutexGuard<'_, SignalState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake(&self) {
        self.lock().woken = true;
        self.cv.notify_one();
    }

    fn stop(&self) {
        self.lock().stopped = true;
        self.cv.notify_one();
    }

    /// 깨울 때까지 잡니다. 깨움 표시를 지우고 `true`, 멈추라고 했으면 `false`.
    fn wait(&self) -> bool {
        let guard = self.lock();
        let mut guard = self
            .cv
            .wait_while(guard, |s| !s.woken && !s.stopped)
            .unwrap_or_else(PoisonError::into_inner);
        guard.woken = false;
        !guard.stopped
    }

    /// 자지 않고 깨움 표시만 확인하고 지웁니다.
    fn take_woken(&self) -> bool {
        std::mem::take(&mut self.lock().woken)
    }

    fn is_stopped(&self) -> bool {
        self.lock().stopped
    }
}

/// OCR 워커를 깨우는 핸들. `app.manage()`로 등록하고 파이프라인에도 넘깁니다.
#[derive(Clone)]
pub struct OcrHandle {
    signal: Arc<Signal>,
}

impl OcrHandle {
    /// 새 스크린샷이 색인됐습니다. 워커가 자고 있으면 깨웁니다. 블로킹하지 않습니다.
    pub fn wake(&self) {
        self.signal.wake();
    }

    /// 워커를 멈춥니다. 지금 읽는 한 장을 끝내고 스레드가 끝납니다.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn stop(&self) {
        self.signal.stop();
    }
}

/// 워커가 밖으로 알리는 일. 테스트에서는 Tauri 없이 기록만 합니다.
pub trait OcrSink: Send {
    fn progress(&self, progress: IndexProgress);
}

struct TauriSink(AppHandle);

impl OcrSink for TauriSink {
    fn progress(&self, progress: IndexProgress) {
        let _ = self.0.emit(events::INDEX_PROGRESS, progress);
        crate::tray::reading(&self.0, progress);
    }
}

/// OCR 워커 스레드를 띄웁니다. 엔진은 그 스레드 안에서 만듭니다(WinRT 객체를 만든 스레드에서 쓰도록).
pub fn spawn(app: AppHandle, index: Arc<Index>) -> anyhow::Result<OcrHandle> {
    spawn_with(
        index,
        Box::new(TauriSink(app)),
        catchup_ocr::default_engine,
        PROGRESS_EVERY,
    )
}

fn spawn_with<F>(
    index: Arc<Index>,
    sink: Box<dyn OcrSink>,
    make_engine: F,
    progress_every: Duration,
) -> anyhow::Result<OcrHandle>
where
    F: FnOnce() -> catchup_ocr::Result<Box<dyn OcrEngine>> + Send + 'static,
{
    let signal = Arc::new(Signal::default());
    let handle = OcrHandle {
        signal: signal.clone(),
    };
    thread::Builder::new()
        .name("catchup-ocr".into())
        .spawn(move || {
            init_thread();
            let engine = match make_engine() {
                Ok(engine) => engine,
                Err(err) => {
                    log_unavailable(&err);
                    return;
                }
            };
            tracing::info!(languages = ?engine.languages(), "OCR worker started");
            let mut worker = Worker {
                index,
                engine,
                sink,
                signal,
                progress_every,
            };
            worker.run();
        })
        .context("OCR 스레드를 시작할 수 없습니다")?;
    Ok(handle)
}

/// 워커 스레드 초기화. `catchup-ocr`가 요구하는 스레드 초기화(예: COM/WinRT 아파트먼트)를 여기서 합니다.
///
/// 지금 `catchup-ocr` 문서에는 별도 요구가 없어 아무것도 하지 않습니다.
// TODO(ocr): 엔진 구현이 MTA 초기화를 요구하면 여기서 초기화합니다(가드는 스레드 끝까지 살려 둡니다).
// TODO(M4): 여기서 워커 스레드에 EcoQoS를 겁니다.
fn init_thread() {}

fn log_unavailable(err: &OcrError) {
    match err {
        OcrError::Unsupported | OcrError::NoLanguage => {
            tracing::info!("OCR is unavailable ({err}); screenshots stay pending until a restart");
        }
        _ => tracing::warn!(%err, "cannot start OCR engine; screenshots stay pending"),
    }
}

/// 한 장을 처리한 결과.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// 상태를 기록했습니다(완료든 실패든).
    Recorded,
    /// 엔진을 더는 쓸 수 없습니다. 이 장은 대기로 남깁니다.
    EngineGone,
    /// DB에 기록하지 못했습니다. 같은 장을 계속 다시 집지 않도록 이번 회차를 멈춥니다.
    DbFailed,
}

/// 한 회차를 마친 이유.
#[derive(Debug, PartialEq, Eq)]
enum RunEnd {
    /// 대기열이 비었습니다(또는 DB 오류로 이번 회차를 접음). 다음 깨움을 기다립니다.
    Idle,
    /// 엔진을 쓸 수 없거나 멈추라고 했습니다. 스레드를 끝냅니다.
    Exit,
}

struct Worker {
    index: Arc<Index>,
    engine: Box<dyn OcrEngine>,
    sink: Box<dyn OcrSink>,
    signal: Arc<Signal>,
    progress_every: Duration,
}

impl Worker {
    fn run(&mut self) {
        loop {
            if self.drain() == RunEnd::Exit {
                break;
            }
            if !self.signal.wait() {
                break;
            }
        }
        tracing::info!("OCR worker stopped");
    }

    /// 대기열이 빌 때까지 최신순으로 처리합니다. 처리 중에 깨움이 오면(새 스크린샷) 목록을 다시 읽어
    /// 새 스크린샷을 먼저 읽고, `total`도 다시 셉니다.
    fn drain(&mut self) -> RunEnd {
        let mut done: u32 = 0;
        let mut total: u32 = 0;
        let mut progress = Throttle::new(self.progress_every);
        let end = loop {
            let batch = match self.next_batch(done, &mut total) {
                Ok(batch) => batch,
                Err(err) => {
                    tracing::warn!("cannot read the OCR queue: {err:#}");
                    break RunEnd::Idle;
                }
            };
            if batch.is_empty() {
                break RunEnd::Idle;
            }
            if done == 0 {
                tracing::info!(total, "OCR run started");
                progress.emit(&*self.sink, done, total);
            }
            let mut stop = None;
            for shot in batch {
                if self.signal.is_stopped() {
                    stop = Some(RunEnd::Exit);
                    break;
                }
                match self.process(&shot) {
                    Step::Recorded => {}
                    Step::EngineGone => {
                        stop = Some(RunEnd::Exit);
                        break;
                    }
                    Step::DbFailed => {
                        stop = Some(RunEnd::Idle);
                        break;
                    }
                }
                done = done.saturating_add(1);
                total = total.max(done);
                progress.maybe_emit(&*self.sink, done, total);
                if self.signal.take_woken() {
                    break; // 새 스크린샷: 목록을 다시 읽습니다.
                }
            }
            if let Some(end) = stop {
                break end;
            }
        };
        if done > 0 {
            // 회차 끝: 남은 일이 없으므로(또는 접었으므로) done == total로 마무리합니다.
            progress.finish(&*self.sink, done);
            tracing::info!(done, "OCR run finished");
        }
        end
    }

    /// 다음 처리할 묶음을 읽고 `total`을 `done + 남은 수`로 맞춥니다.
    fn next_batch(&self, done: u32, total: &mut u32) -> catchup_index::Result<Vec<Shot>> {
        let remaining = self.index.count_pending_ocr()?;
        *total = done.saturating_add(u32::try_from(remaining).unwrap_or(u32::MAX));
        if remaining == 0 {
            return Ok(Vec::new());
        }
        self.index.pending_ocr(BATCH)
    }

    fn process(&self, shot: &Shot) -> Step {
        // 목록을 읽은 뒤에 이름이 바뀌었을 수 있어 파일이 없으면 최신 행을 다시 봅니다.
        let path = if shot.path.is_file() {
            shot.path.clone()
        } else {
            match self.index.get_shot(shot.id) {
                Ok(Some(current)) if current.ocr_status == OcrStatus::Pending => current.path,
                Ok(_) => return Step::Recorded, // 지워졌거나 이미 처리됨
                Err(err) => {
                    tracing::warn!(id = shot.id, %err, "cannot re-read shot");
                    return Step::DbFailed;
                }
            }
        };
        let (status, text) = match recognize(&*self.engine, &path) {
            Ok(text) => (OcrStatus::Done, Some(text)),
            Err(OcrError::Unsupported | OcrError::NoLanguage) => {
                tracing::info!("OCR engine became unavailable; leaving the rest pending");
                return Step::EngineGone;
            }
            Err(err) => {
                // 에러 문구에는 읽은 텍스트가 들어가지 않습니다.
                tracing::warn!(id = shot.id, %err, "OCR failed");
                tracing::debug!(id = shot.id, path = %path.display(), "OCR failed for this file");
                (OcrStatus::Failed, None)
            }
        };
        match self.index.set_ocr(shot.id, status, text.as_deref()) {
            Ok(_) => {
                tracing::debug!(id = shot.id, ?status, "OCR recorded");
                Step::Recorded
            }
            Err(err) => {
                tracing::warn!(id = shot.id, %err, "cannot record OCR result");
                Step::DbFailed
            }
        }
    }
}

/// 파일이 없으면 엔진을 부르지 않고 실패로 봅니다.
fn recognize(engine: &dyn OcrEngine, path: &Path) -> catchup_ocr::Result<String> {
    if !path.is_file() {
        return Err(OcrError::Image("파일이 없습니다".into()));
    }
    engine.recognize(path)
}

/// 진행률 이벤트를 `every`마다 최대 한 번만 보냅니다.
struct Throttle {
    every: Duration,
    last: Option<Instant>,
    /// 마지막으로 보낸 값.
    sent: Option<(u32, u32)>,
}

impl Throttle {
    fn new(every: Duration) -> Self {
        Self {
            every,
            last: None,
            sent: None,
        }
    }

    fn maybe_emit(&mut self, sink: &dyn OcrSink, done: u32, total: u32) {
        if self.last.is_none_or(|t| t.elapsed() >= self.every) {
            self.emit(sink, done, total);
        }
    }

    fn emit(&mut self, sink: &dyn OcrSink, done: u32, total: u32) {
        sink.progress(IndexProgress { done, total });
        self.last = Some(Instant::now());
        self.sent = Some((done, total));
    }

    /// 회차 끝. 아직 보내지 않았으면 `done == total`을 보냅니다(간격과 상관없이).
    fn finish(&mut self, sink: &dyn OcrSink, done: u32) {
        if self.sent != Some((done, done)) {
            self.emit(sink, done, done);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use catchup_core::ShotSource;
    use catchup_index::NewShot;

    use super::*;

    /// 파일 이름을 "읽은 글자"로 돌려주는 가짜 엔진. 부른 순서를 기록합니다.
    #[derive(Clone, Default)]
    struct FakeEngine {
        calls: Arc<Mutex<Vec<String>>>,
        /// 이 이름이면 이미지 에러.
        broken: Arc<Mutex<HashSet<String>>>,
        /// 이만큼 부른 뒤로는 `NoLanguage`.
        gone_after: Option<usize>,
        /// 부를 때마다 기다리는 시간(회차 중 깨움 테스트용).
        delay: Duration,
        count: Arc<AtomicUsize>,
    }

    impl OcrEngine for FakeEngine {
        fn recognize(&self, path: &Path) -> catchup_ocr::Result<String> {
            let n = self.count.fetch_add(1, Ordering::SeqCst);
            if self.gone_after.is_some_and(|limit| n >= limit) {
                return Err(OcrError::NoLanguage);
            }
            thread::sleep(self.delay);
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            self.calls.lock().unwrap().push(name.clone());
            if self.broken.lock().unwrap().contains(&name) {
                return Err(OcrError::Image("broken".into()));
            }
            Ok(format!("text of {name}"))
        }
        fn languages(&self) -> Vec<String> {
            vec!["ko".into()]
        }
    }

    impl FakeEngine {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<IndexProgress>>>);

    impl OcrSink for Recorder {
        fn progress(&self, progress: IndexProgress) {
            self.0.lock().unwrap().push(progress);
        }
    }

    impl Recorder {
        fn events(&self) -> Vec<(u32, u32)> {
            self.0
                .lock()
                .unwrap()
                .iter()
                .map(|p| (p.done, p.total))
                .collect()
        }
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
        index: Arc<Index>,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            Self {
                dir: tmp.path().to_path_buf(),
                _tmp: tmp,
                index: Arc::new(Index::open_in_memory().unwrap()),
            }
        }

        /// 파일을 만들고 색인합니다(OCR 대기). 가짜 엔진은 내용을 읽지 않습니다.
        fn add(&self, name: &str, created_at: i64) -> Shot {
            let path = self.dir.join(name);
            std::fs::write(&path, b"fake").unwrap();
            self.index
                .insert_shot(&NewShot::new(path, ShotSource::File, created_at))
                .unwrap()
        }

        fn worker(&self, engine: FakeEngine, sink: Recorder, every: Duration) -> Worker {
            Worker {
                index: self.index.clone(),
                engine: Box::new(engine),
                sink: Box::new(sink),
                signal: Arc::new(Signal::default()),
                progress_every: every,
            }
        }

        fn status(&self, shot: &Shot) -> (OcrStatus, Option<String>) {
            let s = self.index.get_shot(shot.id).unwrap().unwrap();
            (s.ocr_status, s.ocr_text)
        }
    }

    /// 조건이 참이 될 때까지 최대 5초 기다립니다.
    fn eventually(mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cond() {
            assert!(Instant::now() < deadline, "timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn drain_reads_newest_first_and_records_text() {
        let fx = Fixture::new();
        let old = fx.add("old.png", 1);
        let new = fx.add("new.png", 3);
        let mid = fx.add("mid.png", 2);
        let engine = FakeEngine::default();
        let rec = Recorder::default();

        let mut w = fx.worker(engine.clone(), rec.clone(), Duration::ZERO);
        assert_eq!(w.drain(), RunEnd::Idle);

        assert_eq!(engine.calls(), vec!["new.png", "mid.png", "old.png"]);
        for (shot, name) in [(&old, "old.png"), (&new, "new.png"), (&mid, "mid.png")] {
            assert_eq!(
                fx.status(shot),
                (OcrStatus::Done, Some(format!("text of {name}")))
            );
        }
        assert_eq!(fx.index.count_pending_ocr().unwrap(), 0);
        // 시작 0/3, 매 장(간격 0). 끝 3/3은 이미 보냈으니 다시 보내지 않습니다.
        assert_eq!(rec.events(), vec![(0, 3), (1, 3), (2, 3), (3, 3)]);
    }

    #[test]
    fn progress_is_throttled_but_always_ends_complete() {
        let fx = Fixture::new();
        for i in 0..10 {
            fx.add(&format!("{i}.png"), i);
        }
        let rec = Recorder::default();
        let mut w = fx.worker(FakeEngine::default(), rec.clone(), Duration::from_secs(60));
        w.drain();
        assert_eq!(rec.events(), vec![(0, 10), (10, 10)]);
    }

    #[test]
    fn empty_queue_emits_nothing() {
        let fx = Fixture::new();
        let rec = Recorder::default();
        let engine = FakeEngine::default();
        let mut w = fx.worker(engine.clone(), rec.clone(), Duration::ZERO);
        assert_eq!(w.drain(), RunEnd::Idle);
        assert!(rec.events().is_empty());
        assert!(engine.calls().is_empty());
    }

    #[test]
    fn missing_or_broken_file_is_failed_and_the_run_goes_on() {
        let fx = Fixture::new();
        let ok = fx.add("ok.png", 1);
        let broken = fx.add("broken.png", 2);
        let gone = fx.add("gone.png", 3);
        std::fs::remove_file(&gone.path).unwrap();
        let engine = FakeEngine::default();
        engine.broken.lock().unwrap().insert("broken.png".into());

        let mut w = fx.worker(engine.clone(), Recorder::default(), Duration::ZERO);
        assert_eq!(w.drain(), RunEnd::Idle);

        // 없는 파일은 엔진을 부르지 않습니다.
        assert_eq!(engine.calls(), vec!["broken.png", "ok.png"]);
        assert_eq!(fx.status(&gone), (OcrStatus::Failed, None));
        assert_eq!(fx.status(&broken), (OcrStatus::Failed, None));
        assert_eq!(fx.status(&ok).0, OcrStatus::Done);
    }

    #[test]
    fn renamed_file_is_read_at_its_new_path() {
        let fx = Fixture::new();
        let shot = fx.add("before.png", 1);
        let worker_view = fx.index.pending_ocr(10).unwrap().remove(0);
        // 목록을 읽은 뒤 이름이 바뀜
        let after = fx.dir.join("after.png");
        std::fs::rename(&shot.path, &after).unwrap();
        fx.index.rename_path(&shot.path, &after).unwrap();

        let engine = FakeEngine::default();
        let w = fx.worker(engine.clone(), Recorder::default(), Duration::ZERO);
        assert_eq!(w.process(&worker_view), Step::Recorded);
        assert_eq!(engine.calls(), vec!["after.png"]);
        assert_eq!(
            fx.status(&shot),
            (OcrStatus::Done, Some("text of after.png".into()))
        );
    }

    #[test]
    fn removed_row_is_skipped_quietly() {
        let fx = Fixture::new();
        let shot = fx.add("x.png", 1);
        std::fs::remove_file(&shot.path).unwrap();
        fx.index.remove_by_path(&shot.path).unwrap();
        let engine = FakeEngine::default();
        let w = fx.worker(engine.clone(), Recorder::default(), Duration::ZERO);
        assert_eq!(w.process(&shot), Step::Recorded);
        assert!(engine.calls().is_empty());
    }

    #[test]
    fn engine_gone_mid_run_leaves_the_rest_pending() {
        let fx = Fixture::new();
        let a = fx.add("a.png", 3);
        let b = fx.add("b.png", 2);
        let c = fx.add("c.png", 1);
        let engine = FakeEngine {
            gone_after: Some(1),
            ..FakeEngine::default()
        };
        let rec = Recorder::default();
        let mut w = fx.worker(engine, rec.clone(), Duration::ZERO);
        assert_eq!(w.drain(), RunEnd::Exit);

        assert_eq!(fx.status(&a).0, OcrStatus::Done);
        assert_eq!(fx.status(&b), (OcrStatus::Pending, None));
        assert_eq!(fx.status(&c), (OcrStatus::Pending, None));
        // 진행률은 처리한 만큼으로 마무리합니다.
        assert_eq!(rec.events().last(), Some(&(1, 1)));
    }

    #[test]
    fn unavailable_engine_keeps_everything_pending() {
        let fx = Fixture::new();
        let shot = fx.add("a.png", 1);
        let rec = Recorder::default();
        let handle = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            || Err(OcrError::Unsupported),
            Duration::ZERO,
        )
        .unwrap();
        handle.wake();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(fx.status(&shot), (OcrStatus::Pending, None));
        assert!(rec.events().is_empty());
    }

    #[test]
    fn thread_drains_on_start_then_sleeps_until_woken() {
        let fx = Fixture::new();
        let first = fx.add("first.png", 1);
        let engine = FakeEngine::default();
        let rec = Recorder::default();
        let e = engine.clone();
        let handle = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            move || Ok(Box::new(e) as Box<dyn OcrEngine>),
            Duration::ZERO,
        )
        .unwrap();
        eventually(|| fx.status(&first).0 == OcrStatus::Done);
        eventually(|| rec.events().last() == Some(&(1, 1)));

        // 새 스크린샷은 깨워야 읽습니다(폴링 없음).
        let second = fx.add("second.png", 2);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(fx.status(&second).0, OcrStatus::Pending);
        handle.wake();
        eventually(|| fx.status(&second).0 == OcrStatus::Done);
        eventually(|| rec.events().len() == 4);
        assert_eq!(rec.events(), vec![(0, 1), (1, 1), (0, 1), (1, 1)]);
        assert_eq!(engine.calls(), vec!["first.png", "second.png"]);
        handle.stop();
    }

    #[test]
    fn shots_added_mid_run_grow_total_and_jump_the_queue() {
        let fx = Fixture::new();
        for i in 0..4 {
            fx.add(&format!("old{i}.png"), i);
        }
        let engine = FakeEngine {
            delay: Duration::from_millis(60),
            ..FakeEngine::default()
        };
        let rec = Recorder::default();
        let e = engine.clone();
        let handle = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            move || Ok(Box::new(e) as Box<dyn OcrEngine>),
            Duration::ZERO,
        )
        .unwrap();
        eventually(|| !engine.calls().is_empty());
        let fresh = fx.add("fresh.png", 100);
        handle.wake();
        eventually(|| fx.index.count_pending_ocr().unwrap() == 0);
        eventually(|| rec.events().last() == Some(&(5, 5)));

        let calls = engine.calls();
        assert_eq!(calls.len(), 5);
        assert_eq!(calls[0], "old3.png");
        // 새 스크린샷은 남은 옛 것보다 먼저 읽습니다(최신순).
        let pos = calls.iter().position(|c| c == "fresh.png").unwrap();
        assert!(pos <= 2, "fresh read at {pos}: {calls:?}");
        assert_eq!(fx.status(&fresh).0, OcrStatus::Done);
        // 한 회차: 첫 이벤트는 0/4, total은 4에서 5로 늘고 줄지 않습니다.
        let events = rec.events();
        assert_eq!(events[0], (0, 4));
        assert!(events.iter().any(|&(_, t)| t == 5));
        assert!(
            events
                .windows(2)
                .all(|w| w[0].1 <= w[1].1 && w[0].0 <= w[1].0)
        );
        assert!(events.iter().all(|&(d, t)| d <= t));
        handle.stop();
    }

    #[test]
    fn signal_wakes_once_and_stops() {
        let s = Signal::default();
        s.wake();
        s.wake(); // 합쳐집니다
        assert!(s.wait());
        assert!(!s.take_woken());
        s.stop();
        assert!(!s.wait());
        assert!(s.is_stopped());
    }
}
