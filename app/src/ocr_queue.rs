//! OCR 대기열: 워커 스레드가 `ocr_status = pending`인 스크린샷의 글자를 읽어 색인에 넣습니다(M3, M4).
//!
//! - 워커 수는 전원 정책을 따릅니다(CLAUDE.md §4-3). 스레드는 [`MAX_WORKERS`]개를 띄워 두고,
//!   `k`번 워커는 `k < policy.ocr_workers()`일 때만 일합니다. Normal 2개, Throttle 1개(한 장마다
//!   [`PowerPolicy::pause_between_jobs`]만큼 쉼), Paused 0개(손에 든 한 장은 끝내고 멈춤).
//! - 폴링하지 않습니다. 워커는 한 `Condvar`에서 잠들어 있다가 시작할 때, 파이프라인이 새 스크린샷을
//!   색인할 때([`OcrHandle::wake`]), 정책이 바뀔 때([`OcrHandle::set_policy`]) 깨어납니다.
//!   Throttle의 쉼도 같은 `Condvar`에서 시간 제한으로 기다리므로 정책이 바뀌거나 멈추면 바로 깹니다.
//! - 두 워커가 같은 장을 읽지 않도록 잠금 안에서 "읽는 중" 목록에 없는 가장 최신 장을 하나씩 집습니다.
//!   그래서 매번 최신순이고, 처리 중에 들어온 새 스크린샷이 남은 옛 것보다 먼저 읽힙니다.
//! - 엔진을 쓸 수 없으면(`Unsupported`, `NoLanguage`) 한 번 info로 남기고 모든 스크린샷을 대기로 둡니다.
//!   OCR 언어를 나중에 설치하면 앱을 다시 켤 때 이어서 읽습니다.
//! - 진행률(`index:progress`)은 워커 전체가 함께 쓰는 한 "회차"(대기열이 찼다가 빌 때까지) 동안
//!   [`PROGRESS_EVERY`]마다 최대 한 번, 그리고 끝에 반드시 `done == total`로 한 번 보냅니다. 회차 중에
//!   들어온 스크린샷은 `total`을 늘립니다. Paused로 멈추면 손에 든 장을 끝낸 뒤 그 회차를 마무리하고
//!   (`done == total`), 다시 풀리면 새 회차로 셉니다. 멈춘 동안 남은 일이 있으면 트레이가 "쉬는 중"입니다.
//!
//! - 엔진은 대기열이 일하는 동안만 들고 있습니다. 대기열이 비거나 정책 때문에 모두 멈추면 워커가 엔진(언어별
//!   WinRT `OcrEngine` 묶음)을 놓아 메모리를 돌려주고, 다음 장을 집을 때 다시 만듭니다(약 20 ms).
//!   CLAUDE.md §4-2의 대기 메모리 예산 때문입니다.
//! - 회차가 끝나면 WebP 변환기를 깨웁니다(OCR이 끝난 장만 변환 후보라서).
//!
//! 개인정보: 읽은 텍스트는 로그에 남기지 않습니다. 파일 경로는 `debug!`에서만 남깁니다.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use catchup_core::{IndexProgress, PowerPolicy, events};
use catchup_index::{Index, OcrStatus, Shot};
use catchup_ocr::{Error as OcrError, OcrEngine};
use tauri::{AppHandle, Emitter, Manager};

/// 진행률 이벤트 사이의 최소 간격.
pub const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// 띄워 두는 워커 스레드 수. 정책이 허락하는 가장 많은 수(Normal)입니다.
pub const MAX_WORKERS: usize = PowerPolicy::Normal.ocr_workers();

/// 워커가 밖으로 알리는 일. 테스트에서는 Tauri 없이 기록만 합니다.
pub trait OcrSink: Send + Sync {
    /// OCR 진행률(`index:progress`).
    fn progress(&self, progress: IndexProgress);
    /// 정책 때문에 멈췄는데 읽을 스크린샷이 남았는지(트레이 "쉬는 중"). 바뀔 때만 부릅니다.
    fn resting(&self, resting: bool);
    /// 회차가 끝났습니다. OCR이 끝난 장이 생겼으니 WebP 변환기를 깨웁니다.
    fn run_finished(&self) {}
    /// 엔진을 쓸 수 있는지가 바뀌었습니다. 쓸 수 없으면 OCR 대기 장이 끝나지 않으므로 WebP 변환기가 알아야 합니다.
    fn engine_unavailable(&self, _unavailable: bool) {}
}

struct TauriSink(AppHandle);

impl OcrSink for TauriSink {
    fn progress(&self, progress: IndexProgress) {
        let _ = self.0.emit(events::INDEX_PROGRESS, progress);
        crate::tray::reading(&self.0, progress);
    }

    fn resting(&self, resting: bool) {
        crate::tray::resting(&self.0, resting);
    }

    fn run_finished(&self) {
        if let Some(webp) = self.0.try_state::<crate::webp_queue::WebpHandle>() {
            webp.wake();
        }
    }

    fn engine_unavailable(&self, unavailable: bool) {
        if let Some(webp) = self.0.try_state::<crate::webp_queue::WebpHandle>() {
            webp.set_ocr_unavailable(unavailable);
        }
    }
}

/// 엔진 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    /// 첫 워커 스레드가 엔진을 만드는 중.
    Starting,
    Ready,
    /// 만들 수 없었거나 쓰는 도중 사라졌습니다. 모든 장을 대기로 둡니다.
    Gone,
}

/// 워커들이 함께 보는 상태. 모두 [`Shared::state`] 잠금 안에서만 바꿉니다.
struct State {
    enabled: bool,
    policy: PowerPolicy,
    stopped: bool,
    engine: Engine,
    /// 새 OCR 언어 설치 등으로 엔진을 다시 만들어야 할 때마다 올립니다.
    engine_gen: u64,
    /// 일하는 동안 들고 있는 엔진. 대기열이 쉬면 워커가 놓습니다([`State::idle`]).
    slot: Option<Arc<dyn OcrEngine>>,
    /// 아무도 집지 않은 대기 스크린샷이 있을 수 있음. 깨움마다 켜고, 집을 게 없으면 끕니다.
    has_work: bool,
    /// 지금 워커가 읽고 있는 스크린샷 id. 다른 워커는 이 장을 집지 않습니다.
    in_flight: Vec<i64>,
    /// 지금 회차의 진행률. 회차가 없으면 `None`.
    run: Option<Run>,
    /// 마지막으로 알린 "쉬는 중".
    resting: bool,
}

impl State {
    /// 더 일할 워커가 없는지(멈춤, 기능 끔, 엔진 없음, 남은 일 없음, 정책상 0명).
    fn idle(&self) -> bool {
        self.stopped
            || !self.enabled
            || self.engine == Engine::Gone
            || !self.has_work
            || self.policy.ocr_workers() == 0
    }
}

/// 엔진을 만드는 함수. 대기열이 쉬었다 다시 일할 때마다 부릅니다.
type MakeEngine = Box<dyn Fn() -> catchup_ocr::Result<Box<dyn OcrEngine>> + Send + Sync>;

struct Run {
    done: u32,
    total: u32,
    progress: Throttle,
}

struct Shared {
    index: Arc<Index>,
    sink: Box<dyn OcrSink>,
    make_engine: MakeEngine,
    progress_every: Duration,
    max_workers: usize,
    state: Mutex<State>,
    /// 깨움, 정책 변경, 멈춤, 엔진 사라짐을 알립니다. 모든 워커가 여기서 기다립니다.
    cv: Condvar,
}

/// 한 장을 읽은 결과.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// 기록할 상태와 텍스트.
    Read(OcrStatus, Option<String>),
    /// 행이 지워졌거나 이미 처리됐습니다. 기록 없이 끝난 것으로 셉니다.
    Skip,
    /// 엔진을 더는 쓸 수 없습니다. 이 장은 대기로 남깁니다.
    EngineGone,
    /// DB를 읽지 못했습니다. 같은 장을 계속 다시 집지 않도록 다음 깨움까지 쉽니다.
    DbFailed,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, guard: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.cv.wait(guard).unwrap_or_else(PoisonError::into_inner)
    }

    /// 아직 아무도 집지 않은 가장 최신 대기 장을 집고, 회차의 `total`을 `done + 남은 수`로 맞춥니다.
    fn claim(&self, st: &mut State) -> catchup_index::Result<Option<Shot>> {
        let remaining = self.index.count_pending_ocr()?;
        if remaining == 0 {
            return Ok(None);
        }
        // 읽는 중인 장도 아직 대기 상태라 그만큼 더 읽으면 집지 않은 장이 반드시 들어 있습니다.
        let limit = u32::try_from(st.in_flight.len() + 1).unwrap_or(u32::MAX);
        let Some(shot) = self
            .index
            .pending_ocr(limit)?
            .into_iter()
            .find(|s| !st.in_flight.contains(&s.id))
        else {
            return Ok(None);
        };
        let remaining = u32::try_from(remaining).unwrap_or(u32::MAX);
        match &mut st.run {
            Some(run) => run.total = run.done.saturating_add(remaining),
            None => {
                tracing::info!(total = remaining, "OCR run started");
                let mut progress = Throttle::new(self.progress_every);
                progress.emit(&*self.sink, 0, remaining);
                st.run = Some(Run {
                    done: 0,
                    total: remaining,
                    progress,
                });
            }
        }
        st.in_flight.push(shot.id);
        Ok(Some(shot))
    }

    /// 읽은 결과를 기록하고 진행률을 올립니다. 엔진 세대가 바뀌었으면(새 언어 설치 직후) 옛 결과를 버리고 다시 대기시킵니다.
    fn record(&self, st: &mut State, shot: &Shot, outcome: Outcome, job_gen: u64) {
        st.in_flight.retain(|&id| id != shot.id);
        if job_gen != st.engine_gen && matches!(outcome, Outcome::Read(_, _)) {
            st.has_work = true;
            return;
        }
        let counted = match outcome {
            Outcome::Read(status, text) => {
                match self.index.set_ocr_if_hash(
                    shot.id,
                    shot.hash.as_deref(),
                    status,
                    text.as_deref(),
                ) {
                    // 읽는 동안 파일이 덮어써졌습니다. 옛 내용의 결과는 버리고 대기로 남겨 다시 읽습니다.
                    Ok(false) => {
                        tracing::debug!(id = shot.id, "OCR result discarded; content changed");
                        st.has_work = true;
                        return;
                    }
                    Ok(true) => {
                        tracing::debug!(id = shot.id, ?status, "OCR recorded");
                        true
                    }
                    Err(err) => {
                        tracing::warn!(id = shot.id, %err, "cannot record OCR result");
                        st.has_work = false;
                        false
                    }
                }
            }
            Outcome::Skip => true,
            Outcome::EngineGone => {
                tracing::info!("OCR engine became unavailable; leaving the rest pending");
                st.engine = Engine::Gone;
                self.sink.engine_unavailable(true);
                self.cv.notify_all();
                false
            }
            Outcome::DbFailed => {
                st.has_work = false;
                false
            }
        };
        if counted && let Some(run) = &mut st.run {
            run.done = run.done.saturating_add(1);
            run.total = run.total.max(run.done);
            run.progress.maybe_emit(&*self.sink, run.done, run.total);
        }
    }

    /// 더 일할 워커가 없으면 회차를 마무리하고, "쉬는 중"이 바뀌었으면 알립니다.
    fn settle(&self, st: &mut State) {
        if st.idle()
            && st.in_flight.is_empty()
            && let Some(mut run) = st.run.take()
        {
            // 남은 일이 없거나(또는 접었거나) 멈췄으므로 done == total로 마무리합니다.
            run.progress.finish(&*self.sink, run.done);
            tracing::info!(done = run.done, policy = ?st.policy, "OCR run finished");
            self.sink.run_finished();
        }

        let resting = st.enabled
            && st.policy == PowerPolicy::Paused
            && st.engine == Engine::Ready
            && !st.stopped
            && st.has_work
            && match self.index.count_pending_ocr() {
                Ok(0) => {
                    st.has_work = false;
                    false
                }
                Ok(_) => true,
                Err(err) => {
                    tracing::debug!(%err, "cannot count pending OCR");
                    true
                }
            };
        if resting != st.resting {
            st.resting = resting;
            self.sink.resting(resting);
        }
    }
}

/// OCR 워커를 깨우고 정책을 알리는 핸들. `app.manage()`로 등록하고 파이프라인과 Scheduler에도 넘깁니다.
#[derive(Clone)]
pub struct OcrHandle {
    shared: Arc<Shared>,
}

impl OcrHandle {
    /// OCR 기능 전체를 켜거나 끕니다. 끄면 진행 중인 회차를 정리하고 잠들며, 켜면 대기열을 깨웁니다.
    pub fn set_enabled(&self, enabled: bool) {
        let mut st = self.shared.lock();
        if st.enabled == enabled {
            return;
        }
        st.enabled = enabled;
        if enabled {
            st.has_work = true;
        }
        self.shared.settle(&mut st);
        self.shared.cv.notify_all();
    }

    /// 새 스크린샷이 색인됐습니다. 워커가 자고 있으면 깨웁니다. 블로킹하지 않습니다.
    pub fn wake(&self) {
        let mut st = self.shared.lock();
        st.has_work = true;
        self.shared.settle(&mut st);
        self.shared.cv.notify_all();
    }

    /// 전원 정책이 바뀌었습니다. 쉬던 워커를 깨우거나, 손에 든 장을 끝낸 뒤 멈추게 합니다.
    pub fn set_policy(&self, policy: PowerPolicy) {
        let mut st = self.shared.lock();
        if st.policy == policy {
            return;
        }
        tracing::debug!(
            ?policy,
            workers = policy.ocr_workers(),
            "OCR follows power policy"
        );
        st.policy = policy;
        self.shared.settle(&mut st);
        self.shared.cv.notify_all();
    }

    /// 워커를 멈춥니다. 지금 읽는 장을 끝내고 스레드가 끝납니다.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn stop(&self) {
        let mut st = self.shared.lock();
        st.stopped = true;
        self.shared.settle(&mut st);
        self.shared.cv.notify_all();
    }

    /// OCR 언어 팩 설치·삭제 뒤 호출합니다. 기존 글자를 유지한 채 모든 스크린샷을 OCR 대기로 되돌리고
    /// 엔진을 새로 만들어 다시 읽게 합니다.
    pub fn reload_and_requeue(&self) -> anyhow::Result<u64> {
        let count = requeue_keeping_text(&self.shared.index)?;
        let (old_engine, respawn) = {
            let mut st = self.shared.lock();
            st.engine_gen = st.engine_gen.wrapping_add(1);
            let old_engine = st.slot.take();
            st.has_work = true;
            let respawn = st.engine == Engine::Gone && !st.stopped;
            if respawn {
                st.engine = Engine::Starting;
            } else {
                self.shared.settle(&mut st);
                self.shared.cv.notify_all();
            }
            (old_engine, respawn)
        };
        drop(old_engine);
        if respawn {
            spawn_workers(self.shared.clone())?;
        }
        tracing::info!(count, "OCR engine reloaded and shots requeued");
        Ok(count)
    }
}

/// 워커 스레드를 띄웁니다. 엔진은 첫 워커 스레드 안에서 만들고 다른 워커와 나눠 씁니다.
pub fn spawn(
    app: AppHandle,
    index: Arc<Index>,
    policy: PowerPolicy,
    enabled: bool,
) -> anyhow::Result<OcrHandle> {
    spawn_with(
        index,
        Box::new(TauriSink(app)),
        Box::new(catchup_ocr::default_engine),
        Options {
            enabled,
            policy,
            progress_every: PROGRESS_EVERY,
            max_workers: MAX_WORKERS,
        },
    )
}

struct Options {
    enabled: bool,
    policy: PowerPolicy,
    progress_every: Duration,
    /// 띄울 스레드 수. 앱은 [`MAX_WORKERS`], 테스트는 순서를 확정하려고 1을 쓰기도 합니다.
    max_workers: usize,
}

fn spawn_with(
    index: Arc<Index>,
    sink: Box<dyn OcrSink>,
    make_engine: MakeEngine,
    options: Options,
) -> anyhow::Result<OcrHandle> {
    let shared = Arc::new(Shared {
        index,
        sink,
        make_engine,
        progress_every: options.progress_every,
        max_workers: options.max_workers.max(1),
        state: Mutex::new(State {
            enabled: options.enabled,
            policy: options.policy,
            stopped: false,
            engine: Engine::Starting,
            engine_gen: 0,
            slot: None,
            // 시작할 때 한 번 대기열을 확인합니다.
            has_work: true,
            in_flight: Vec::new(),
            run: None,
            resting: false,
        }),
        cv: Condvar::new(),
    });
    let handle = OcrHandle {
        shared: shared.clone(),
    };
    spawn_workers(shared)?;
    Ok(handle)
}

fn spawn_workers(shared: Arc<Shared>) -> anyhow::Result<()> {
    let max_workers = shared.max_workers;
    thread::Builder::new()
        .name("catchup-ocr-0".into())
        .spawn(move || {
            init_thread();
            let start_gen = shared.lock().engine_gen;
            // 쓸 수 있는지 알려고 처음 한 번 만듭니다. 일이 없으면 워커가 곧 놓습니다.
            let engine: Arc<dyn OcrEngine> = match (shared.make_engine)() {
                Ok(engine) => Arc::from(engine),
                Err(err) => {
                    log_unavailable(&err);
                    let mut st = shared.lock();
                    st.engine = Engine::Gone;
                    shared.sink.engine_unavailable(true);
                    shared.settle(&mut st);
                    return;
                }
            };
            tracing::info!(languages = ?engine.languages(), "OCR engine ready");
            {
                let mut st = shared.lock();
                st.engine = Engine::Ready;
                shared.sink.engine_unavailable(false);
                if st.engine_gen == start_gen {
                    st.slot = Some(engine);
                }
                // 멈춘 채로 시작했으면 여기서 처음 "쉬는 중"을 정합니다.
                shared.settle(&mut st);
            }
            for k in 1..max_workers {
                let worker = Worker {
                    k,
                    shared: shared.clone(),
                };
                let spawned = thread::Builder::new()
                    .name(format!("catchup-ocr-{k}"))
                    .spawn(move || {
                        init_thread();
                        worker.run();
                    });
                if let Err(err) = spawned {
                    tracing::warn!(%err, k, "cannot start an extra OCR worker; continuing with fewer");
                }
            }
            Worker { k: 0, shared }.run();
        })
        .context("OCR 스레드를 시작할 수 없습니다")?;
    Ok(())
}

/// 워커 스레드 초기화: 전력 효율 모드(EcoQoS)를 겁니다(CLAUDE.md §4-2).
///
/// MTA 초기화는 `catchup-ocr`가 처음 부를 때 스스로 합니다.
fn init_thread() {
    if let Err(err) = catchup_platform_win::ecoqos::enable_for_current_thread() {
        tracing::debug!(%err, "cannot enable EcoQoS for the OCR worker");
    }
}

fn log_unavailable(err: &OcrError) {
    match err {
        OcrError::Unsupported | OcrError::NoLanguage => {
            tracing::info!("OCR is unavailable ({err}); screenshots stay pending until a restart");
        }
        _ => tracing::warn!(%err, "cannot start OCR engine; screenshots stay pending"),
    }
}

struct Worker {
    /// 워커 번호(0부터). 정책의 워커 수보다 작을 때만 일합니다.
    k: usize,
    shared: Arc<Shared>,
}

impl Worker {
    fn run(&self) {
        let shared = &*self.shared;
        let mut st = shared.lock();
        loop {
            if st.stopped || st.engine == Engine::Gone {
                break;
            }
            if !st.enabled || self.k >= st.policy.ocr_workers() || !st.has_work {
                if st.idle() && st.in_flight.is_empty() && st.slot.is_some() {
                    // 대기열 전체가 쉽니다. 엔진을 놓아 메모리를 돌려줍니다(잠금 밖에서 해제).
                    let engine = st.slot.take();
                    drop(st);
                    drop(engine);
                    tracing::debug!("OCR engine released while idle");
                    st = shared.lock();
                    continue;
                }
                st = shared.wait(st);
                continue;
            }
            let shot = match shared.claim(&mut st) {
                Ok(Some(shot)) => shot,
                Ok(None) => {
                    st.has_work = false;
                    shared.settle(&mut st);
                    continue;
                }
                Err(err) => {
                    tracing::warn!("cannot read the OCR queue: {err:#}");
                    st.has_work = false;
                    shared.settle(&mut st);
                    continue;
                }
            };
            let engine = match st.slot.clone() {
                Some(engine) => engine,
                None => match (shared.make_engine)() {
                    Ok(engine) => {
                        let engine: Arc<dyn OcrEngine> = Arc::from(engine);
                        tracing::debug!("OCR engine recreated");
                        st.slot = Some(engine.clone());
                        engine
                    }
                    Err(err) => {
                        log_unavailable(&err);
                        shared.record(&mut st, &shot, Outcome::EngineGone, 0);
                        shared.settle(&mut st);
                        continue;
                    }
                },
            };
            let job_gen = st.engine_gen;
            drop(st);
            let outcome = read(&shared.index, &*engine, &shot);
            drop(engine);
            st = shared.lock();
            shared.record(&mut st, &shot, outcome, job_gen);
            shared.settle(&mut st);

            // Throttle: 한 장마다 쉽니다. 정책이 바뀌거나 멈추면 바로 깹니다.
            let policy = st.policy;
            let pause = policy.pause_between_jobs();
            if !pause.is_zero() {
                st = shared
                    .cv
                    .wait_timeout_while(st, pause, |s| {
                        !s.stopped && s.engine != Engine::Gone && s.policy == policy
                    })
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
        shared.settle(&mut st);
        drop(st);
        tracing::info!(k = self.k, "OCR worker stopped");
    }
}

/// 한 장을 읽습니다. 잠금 밖에서 부릅니다.
fn read(index: &Index, engine: &dyn OcrEngine, shot: &Shot) -> Outcome {
    // 목록을 읽은 뒤에 이름이 바뀌었을 수 있어 파일이 없으면 최신 행을 다시 봅니다.
    let path = if shot.path.is_file() {
        shot.path.clone()
    } else {
        match index.get_shot(shot.id) {
            Ok(Some(current)) if current.ocr_status == OcrStatus::Pending => current.path,
            Ok(_) => return Outcome::Skip, // 지워졌거나 이미 처리됨
            Err(err) => {
                tracing::warn!(id = shot.id, %err, "cannot re-read shot");
                return Outcome::DbFailed;
            }
        }
    };
    match recognize(engine, &path) {
        Ok(text) => Outcome::Read(OcrStatus::Done, Some(text)),
        Err(OcrError::Unsupported | OcrError::NoLanguage) => Outcome::EngineGone,
        Err(err) => {
            // 에러 문구에는 읽은 텍스트가 들어가지 않습니다. 새 읽기가 실패해도 기존 검색용 글자는 유지합니다.
            tracing::warn!(id = shot.id, %err, "OCR failed");
            tracing::debug!(id = shot.id, path = %path.display(), "OCR failed for this file");
            Outcome::Read(OcrStatus::Failed, shot.ocr_text.clone())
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

/// 모든 스크린샷의 기존 `ocr_text`를 유지한 채 OCR 대기 상태로 되돌립니다.
/// 새 OCR 언어 팩을 설치한 뒤 다시 읽는 동안에도 기존 텍스트 검색이 계속 동작하게 합니다.
pub fn requeue_keeping_text(index: &Index) -> anyhow::Result<u64> {
    let mut cursor = None;
    let mut count: u64 = 0;
    loop {
        let page = index.list_shots(cursor, 500)?;
        for shot in &page.items {
            if shot.ocr_status != OcrStatus::Pending
                && index.set_ocr(shot.id, OcrStatus::Pending, shot.ocr_text.as_deref())?
            {
                count += 1;
            }
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    Ok(count)
}

/// 디버그 빌드 전용: 환경 변수 `CATCHUP_REQUEUE_OCR`가 있으면 색인의 모든 스크린샷을 OCR 대기로 되돌립니다.
///
/// 전원 정책별 CPU 사용량을 같은 조건에서 재려고 OCR 밀린 일을 만드는 용도입니다. 앱 자신의 DB
/// (`ocr_status`, `ocr_text`)만 바꾸고 스크린샷 파일은 건드리지 않습니다.
#[cfg(debug_assertions)]
pub fn requeue_all_from_env(index: &Index) {
    if std::env::var_os("CATCHUP_REQUEUE_OCR").is_none() {
        return;
    }
    let mut cursor = None;
    let mut count: u64 = 0;
    loop {
        let page = match index.list_shots(cursor, 500) {
            Ok(page) => page,
            Err(err) => {
                tracing::warn!(%err, "CATCHUP_REQUEUE_OCR: cannot list shots");
                return;
            }
        };
        for shot in &page.items {
            match index.set_ocr(shot.id, OcrStatus::Pending, None) {
                Ok(_) => count += 1,
                Err(err) => tracing::warn!(id = shot.id, %err, "CATCHUP_REQUEUE_OCR: cannot reset"),
            }
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    tracing::info!(
        count,
        "CATCHUP_REQUEUE_OCR: every shot's OCR is pending again"
    );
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

    /// 파일 이름을 "읽은 글자"로 돌려주는 가짜 엔진. 부른 순서, 시각, 동시 호출 수를 기록합니다.
    #[derive(Clone, Default)]
    struct FakeEngine {
        calls: Arc<Mutex<Vec<(String, Instant)>>>,
        /// 이 이름이면 이미지 에러.
        broken: Arc<Mutex<HashSet<String>>>,
        /// 이만큼 부른 뒤로는 `NoLanguage`.
        gone_after: Option<usize>,
        /// 부를 때마다 기다리는 시간.
        delay: Duration,
        count: Arc<AtomicUsize>,
        active: Arc<AtomicUsize>,
        max_active: Arc<AtomicUsize>,
    }

    impl OcrEngine for FakeEngine {
        fn recognize(&self, path: &Path) -> catchup_ocr::Result<String> {
            let n = self.count.fetch_add(1, Ordering::SeqCst);
            if self.gone_after.is_some_and(|limit| n >= limit) {
                return Err(OcrError::NoLanguage);
            }
            let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(now, Ordering::SeqCst);
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            self.calls
                .lock()
                .unwrap()
                .push((name.clone(), Instant::now()));
            thread::sleep(self.delay);
            self.active.fetch_sub(1, Ordering::SeqCst);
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
        fn with_delay(ms: u64) -> Self {
            Self {
                delay: Duration::from_millis(ms),
                ..Self::default()
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .map(|(n, _)| n.clone())
                .collect()
        }

        fn times(&self) -> Vec<Instant> {
            self.calls.lock().unwrap().iter().map(|&(_, t)| t).collect()
        }

        fn max_active(&self) -> usize {
            self.max_active.load(Ordering::SeqCst)
        }
    }

    #[derive(Clone, Default)]
    struct Recorder {
        progress: Arc<Mutex<Vec<IndexProgress>>>,
        resting: Arc<Mutex<Vec<bool>>>,
        finished_runs: Arc<AtomicUsize>,
        unavailable: Arc<Mutex<Vec<bool>>>,
    }

    impl OcrSink for Recorder {
        fn progress(&self, progress: IndexProgress) {
            self.progress.lock().unwrap().push(progress);
        }
        fn resting(&self, resting: bool) {
            self.resting.lock().unwrap().push(resting);
        }
        fn run_finished(&self) {
            self.finished_runs.fetch_add(1, Ordering::SeqCst);
        }
        fn engine_unavailable(&self, unavailable: bool) {
            self.unavailable.lock().unwrap().push(unavailable);
        }
    }

    /// 만든 수와 살아 있는 수를 세는 엔진 래퍼.
    struct Counted {
        inner: FakeEngine,
        alive: Arc<AtomicUsize>,
    }

    impl OcrEngine for Counted {
        fn recognize(&self, path: &Path) -> catchup_ocr::Result<String> {
            self.inner.recognize(path)
        }
        fn languages(&self) -> Vec<String> {
            self.inner.languages()
        }
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            self.alive.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl Recorder {
        fn events(&self) -> Vec<(u32, u32)> {
            self.progress
                .lock()
                .unwrap()
                .iter()
                .map(|p| (p.done, p.total))
                .collect()
        }

        fn last(&self) -> Option<(u32, u32)> {
            self.events().last().copied()
        }

        fn resting(&self) -> Vec<bool> {
            self.resting.lock().unwrap().clone()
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

        fn add_many(&self, n: i64) {
            for i in 0..n {
                self.add(&format!("{i:02}.png"), i);
            }
        }

        fn spawn(
            &self,
            engine: &FakeEngine,
            rec: &Recorder,
            policy: PowerPolicy,
            max_workers: usize,
            every: Duration,
        ) -> OcrHandle {
            let e = engine.clone();
            spawn_with(
                self.index.clone(),
                Box::new(rec.clone()),
                Box::new(move || Ok(Box::new(e.clone()) as Box<dyn OcrEngine>)),
                Options {
                    enabled: true,
                    policy,
                    progress_every: every,
                    max_workers,
                },
            )
            .unwrap()
        }

        /// 정해진 순서를 보려고 워커 하나, 간격 0으로 띄웁니다.
        fn spawn_one(&self, engine: &FakeEngine, rec: &Recorder) -> OcrHandle {
            self.spawn(engine, rec, PowerPolicy::Normal, 1, Duration::ZERO)
        }

        fn status(&self, shot: &Shot) -> (OcrStatus, Option<String>) {
            let s = self.index.get_shot(shot.id).unwrap().unwrap();
            (s.ocr_status, s.ocr_text)
        }

        fn pending(&self) -> u64 {
            self.index.count_pending_ocr().unwrap()
        }
    }

    /// 조건이 참이 될 때까지 최대 10초 기다립니다.
    fn eventually(mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(Instant::now() < deadline, "timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// 진행률 이벤트가 한 회차 안에서 줄지 않고, done <= total인지.
    fn assert_consistent(events: &[(u32, u32)]) {
        assert!(events.iter().all(|&(d, t)| d <= t), "{events:?}");
        assert!(
            events.windows(2).all(|w| w[1].0 == 0 || w[0].0 <= w[1].0),
            "{events:?}"
        );
    }

    #[test]
    fn result_read_before_an_overwrite_is_discarded_and_the_shot_is_read_again() {
        let fx = Fixture::new();
        let path = fx.dir.join("o.png");
        std::fs::write(&path, b"fake").unwrap();
        let mut new = NewShot::new(path, ShotSource::File, 1);
        new.hash = Some(vec![1; 32]);
        let shot = fx.index.insert_shot(&new).unwrap();
        let engine = FakeEngine::with_delay(300);
        let rec = Recorder::default();

        let h = fx.spawn_one(&engine, &rec);
        eventually(|| !engine.calls().is_empty());
        // 읽는 동안 파일이 덮어써져 행의 해시가 바뀌고 OCR이 다시 대기가 됩니다.
        new.hash = Some(vec![2; 32]);
        fx.index.replace_content(shot.id, &new).unwrap();
        // 옛 내용 읽기가 끝나도 결과를 저장하지 않고, 새 내용을 한 번 더 읽습니다.
        eventually(|| engine.calls().len() == 2 && fx.pending() == 0);
        h.stop();

        assert_eq!(
            fx.status(&shot),
            (OcrStatus::Done, Some("text of o.png".to_owned()))
        );
        assert_eq!(
            fx.index.get_shot(shot.id).unwrap().unwrap().hash,
            Some(vec![2; 32])
        );
    }

    #[test]
    fn drains_newest_first_and_records_text() {
        let fx = Fixture::new();
        let old = fx.add("old.png", 1);
        let new = fx.add("new.png", 3);
        let mid = fx.add("mid.png", 2);
        let engine = FakeEngine::default();
        let rec = Recorder::default();

        let h = fx.spawn_one(&engine, &rec);
        eventually(|| rec.last() == Some((3, 3)));
        h.stop();

        assert_eq!(engine.calls(), vec!["new.png", "mid.png", "old.png"]);
        for (shot, name) in [(&old, "old.png"), (&new, "new.png"), (&mid, "mid.png")] {
            assert_eq!(
                fx.status(shot),
                (OcrStatus::Done, Some(format!("text of {name}")))
            );
        }
        assert_eq!(fx.pending(), 0);
        // 시작 0/3, 매 장(간격 0). 끝 3/3은 이미 보냈으니 다시 보내지 않습니다.
        assert_eq!(rec.events(), vec![(0, 3), (1, 3), (2, 3), (3, 3)]);
    }

    #[test]
    fn progress_is_throttled_but_always_ends_complete() {
        let fx = Fixture::new();
        fx.add_many(10);
        let rec = Recorder::default();
        let h = fx.spawn(
            &FakeEngine::default(),
            &rec,
            PowerPolicy::Normal,
            MAX_WORKERS,
            Duration::from_secs(60),
        );
        eventually(|| rec.last() == Some((10, 10)));
        h.stop();
        assert_eq!(rec.events(), vec![(0, 10), (10, 10)]);
    }

    #[test]
    fn empty_queue_emits_nothing() {
        let fx = Fixture::new();
        let rec = Recorder::default();
        let engine = FakeEngine::default();
        let h = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Normal,
            MAX_WORKERS,
            Duration::ZERO,
        );
        thread::sleep(Duration::from_millis(100));
        h.stop();
        assert!(rec.events().is_empty());
        assert!(engine.calls().is_empty());
        assert!(rec.resting().is_empty());
    }

    #[test]
    fn engine_gone_mid_run_reports_unavailable() {
        let fx = Fixture::new();
        fx.add("a.png", 2);
        fx.add("b.png", 1);
        let engine = FakeEngine {
            gone_after: Some(1),
            ..FakeEngine::default()
        };
        let rec = Recorder::default();
        fx.spawn_one(&engine, &rec);
        eventually(|| rec.unavailable.lock().unwrap().contains(&true));
        // 처음엔 살아 있다가(false) 도중에 사라집니다(true).
        assert_eq!(rec.unavailable.lock().unwrap().first(), Some(&false));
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

        let rec = Recorder::default();
        let h = fx.spawn_one(&engine, &rec);
        eventually(|| rec.last() == Some((3, 3)));
        h.stop();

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
        assert_eq!(
            read(&fx.index, &engine, &worker_view),
            Outcome::Read(OcrStatus::Done, Some("text of after.png".into()))
        );
        assert_eq!(engine.calls(), vec!["after.png"]);
    }

    #[test]
    fn removed_row_is_skipped_quietly() {
        let fx = Fixture::new();
        let shot = fx.add("x.png", 1);
        std::fs::remove_file(&shot.path).unwrap();
        fx.index.remove_by_path(&shot.path).unwrap();
        let engine = FakeEngine::default();
        assert_eq!(read(&fx.index, &engine, &shot), Outcome::Skip);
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
        fx.spawn_one(&engine, &rec);
        eventually(|| rec.last() == Some((1, 1)));

        assert_eq!(fx.status(&a).0, OcrStatus::Done);
        assert_eq!(fx.status(&b), (OcrStatus::Pending, None));
        assert_eq!(fx.status(&c), (OcrStatus::Pending, None));
    }

    #[test]
    fn unavailable_engine_keeps_everything_pending() {
        let fx = Fixture::new();
        let shot = fx.add("a.png", 1);
        let rec = Recorder::default();
        let handle = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            Box::new(|| Err(OcrError::Unsupported)),
            Options {
                enabled: true,
                policy: PowerPolicy::Paused,
                progress_every: Duration::ZERO,
                max_workers: MAX_WORKERS,
            },
        )
        .unwrap();
        handle.wake();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(fx.status(&shot), (OcrStatus::Pending, None));
        assert!(rec.events().is_empty());
        // 엔진이 없으면 "쉬는 중"이 아닙니다(쉬어도 읽을 수 없으니까).
        assert!(rec.resting().is_empty());
        // WebP 변환기가 OCR 대기 장을 기다리지 않도록 엔진 없음을 알립니다.
        eventually(|| rec.unavailable.lock().unwrap().contains(&true));
    }

    #[test]
    fn thread_drains_on_start_then_sleeps_until_woken() {
        let fx = Fixture::new();
        let first = fx.add("first.png", 1);
        let engine = FakeEngine::default();
        let rec = Recorder::default();
        let handle = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Normal,
            MAX_WORKERS,
            Duration::ZERO,
        );
        eventually(|| fx.status(&first).0 == OcrStatus::Done);
        eventually(|| rec.last() == Some((1, 1)));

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
        let engine = FakeEngine::with_delay(60);
        let rec = Recorder::default();
        let handle = fx.spawn_one(&engine, &rec);
        eventually(|| !engine.calls().is_empty());
        let fresh = fx.add("fresh.png", 100);
        handle.wake();
        eventually(|| fx.pending() == 0);
        eventually(|| rec.last() == Some((5, 5)));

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

    // --- 전원 정책 (M4) -------------------------------------------------------------------

    #[test]
    fn normal_runs_two_workers_without_reading_a_shot_twice() {
        let fx = Fixture::new();
        fx.add_many(20);
        let engine = FakeEngine::with_delay(15);
        let rec = Recorder::default();
        let h = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Normal,
            MAX_WORKERS,
            Duration::ZERO,
        );
        eventually(|| rec.last() == Some((20, 20)));
        h.stop();

        assert_eq!(engine.max_active(), 2);
        let calls = engine.calls();
        let unique: HashSet<&String> = calls.iter().collect();
        assert_eq!(calls.len(), 20, "{calls:?}");
        assert_eq!(unique.len(), 20, "a shot was read twice: {calls:?}");
        assert_eq!(fx.pending(), 0);
        // 대략 최신순: 두 워커가 번갈아 집으므로 앞의 두 장은 가장 최신 두 장입니다.
        let mut first_two = calls[..2].to_vec();
        first_two.sort();
        assert_eq!(first_two, vec!["18.png", "19.png"]);
        // 한 회차로 이어지고 끝은 done == total
        let events = rec.events();
        assert_eq!(events[0], (0, 20));
        assert_eq!(events.iter().filter(|&&(d, _)| d == 0).count(), 1);
        assert_consistent(&events);
    }

    #[test]
    fn throttle_runs_one_worker_and_pauses_between_shots() {
        let fx = Fixture::new();
        fx.add_many(3);
        let engine = FakeEngine::default();
        let rec = Recorder::default();
        let h = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Throttle,
            MAX_WORKERS,
            Duration::ZERO,
        );
        eventually(|| rec.last() == Some((3, 3)));
        h.stop();

        assert_eq!(engine.max_active(), 1);
        assert_eq!(engine.calls(), vec!["02.png", "01.png", "00.png"]);
        let pause = PowerPolicy::Throttle.pause_between_jobs();
        for w in engine.times().windows(2) {
            assert!(w[1] - w[0] >= pause, "gap {:?}", w[1] - w[0]);
        }
    }

    #[test]
    fn leaving_throttle_wakes_the_pause_early() {
        let fx = Fixture::new();
        fx.add_many(3);
        let engine = FakeEngine::default();
        let rec = Recorder::default();
        let h = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Throttle,
            MAX_WORKERS,
            Duration::ZERO,
        );
        eventually(|| engine.calls().len() == 1);
        let switched = Instant::now();
        h.set_policy(PowerPolicy::Normal);
        eventually(|| rec.last() == Some((3, 3)));
        assert!(switched.elapsed() < Duration::from_millis(900));
        h.stop();
    }

    #[test]
    fn paused_reads_nothing_and_resumes_when_the_policy_changes() {
        let fx = Fixture::new();
        fx.add_many(4);
        let engine = FakeEngine::default();
        let rec = Recorder::default();
        let h = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Paused,
            // 워커가 둘이면 같은 순간에 집은 두 장의 호출 기록 순서가 스레드 스케줄에 달려 있어 순서를 확정할 수 없습니다.
            1,
            Duration::ZERO,
        );
        // 멈춘 동안 남은 일이 있으면 "쉬는 중"
        eventually(|| rec.resting() == vec![true]);
        thread::sleep(Duration::from_millis(150));
        assert!(engine.calls().is_empty());
        assert!(rec.events().is_empty());

        // 새 스크린샷이 와도 읽지 않습니다.
        fx.add("new.png", 100);
        h.wake();
        thread::sleep(Duration::from_millis(100));
        assert!(engine.calls().is_empty());

        h.set_policy(PowerPolicy::Normal);
        eventually(|| rec.last() == Some((5, 5)));
        assert_eq!(engine.calls()[0], "new.png");
        assert_eq!(rec.resting(), vec![true, false]);
        assert_eq!(fx.pending(), 0);
        h.stop();
    }

    #[test]
    fn pausing_mid_run_finishes_the_shot_in_hand_and_closes_the_run() {
        let fx = Fixture::new();
        fx.add_many(10);
        let engine = FakeEngine::with_delay(80);
        let rec = Recorder::default();
        let h = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Normal,
            MAX_WORKERS,
            Duration::ZERO,
        );
        eventually(|| engine.calls().len() >= 2);
        h.set_policy(PowerPolicy::Paused);
        // 손에 든 장(최대 워커 수만큼)을 끝내고 회차를 done == total로 닫습니다.
        eventually(|| rec.last().is_some_and(|(d, t)| d == t && d > 0));
        let read_before = engine.calls().len();
        let (done, _) = rec.last().unwrap();
        assert_eq!(u64::from(done), 10 - fx.pending());
        thread::sleep(Duration::from_millis(250));
        assert_eq!(engine.calls().len(), read_before, "read while paused");
        assert_eq!(rec.resting(), vec![true]);

        // 다시 풀리면 새 회차로 나머지를 읽습니다.
        h.set_policy(PowerPolicy::Throttle);
        eventually(|| rec.resting() == vec![true, false]);
        h.set_policy(PowerPolicy::Normal);
        eventually(|| fx.pending() == 0);
        eventually(|| rec.last().is_some_and(|(d, t)| d == t && t == 10 - done));
        let calls = engine.calls();
        let unique: HashSet<&String> = calls.iter().collect();
        assert_eq!((calls.len(), unique.len()), (10, 10));
        assert_consistent(&rec.events());
        h.stop();
    }

    #[test]
    fn paused_with_nothing_to_read_is_not_resting() {
        let fx = Fixture::new();
        let engine = FakeEngine::default();
        let rec = Recorder::default();
        let h = fx.spawn(
            &engine,
            &rec,
            PowerPolicy::Normal,
            MAX_WORKERS,
            Duration::ZERO,
        );
        thread::sleep(Duration::from_millis(50));
        h.set_policy(PowerPolicy::Paused);
        thread::sleep(Duration::from_millis(50));
        assert!(rec.resting().is_empty());
        // 멈춘 동안 새 스크린샷이 오면 쉬는 중, 풀리면 읽고 끝
        fx.add("a.png", 1);
        h.wake();
        assert_eq!(rec.resting(), vec![true]);
        h.set_policy(PowerPolicy::Normal);
        eventually(|| rec.last() == Some((1, 1)));
        assert_eq!(rec.resting(), vec![true, false]);
        h.stop();
    }

    #[test]
    fn engine_is_released_when_idle_and_recreated_for_new_work() {
        let fx = Fixture::new();
        fx.add_many(3);
        let engine = FakeEngine::default();
        let rec = Recorder::default();
        let made = Arc::new(AtomicUsize::new(0));
        let alive = Arc::new(AtomicUsize::new(0));
        let (e, m, a) = (engine.clone(), made.clone(), alive.clone());
        let h = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            Box::new(move || {
                m.fetch_add(1, Ordering::SeqCst);
                a.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Counted {
                    inner: e.clone(),
                    alive: a.clone(),
                }) as Box<dyn OcrEngine>)
            }),
            Options {
                enabled: true,
                policy: PowerPolicy::Normal,
                progress_every: Duration::ZERO,
                max_workers: MAX_WORKERS,
            },
        )
        .unwrap();
        eventually(|| rec.last() == Some((3, 3)));
        // 회차가 끝나면 엔진을 놓고 변환기를 깨웁니다.
        eventually(|| alive.load(Ordering::SeqCst) == 0);
        assert_eq!(made.load(Ordering::SeqCst), 1);
        assert_eq!(rec.finished_runs.load(Ordering::SeqCst), 1);

        // 새 일이 오면 다시 만들고, 끝나면 다시 놓습니다.
        fx.add("later.png", 100);
        h.wake();
        eventually(|| rec.last() == Some((1, 1)));
        eventually(|| alive.load(Ordering::SeqCst) == 0);
        assert_eq!(made.load(Ordering::SeqCst), 2);
        assert_eq!(engine.calls().len(), 4);
        assert_eq!(rec.finished_runs.load(Ordering::SeqCst), 2);

        // 멈춤 정책에서도 엔진을 들고 있지 않습니다.
        fx.add("paused.png", 200);
        h.set_policy(PowerPolicy::Paused);
        h.wake();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(alive.load(Ordering::SeqCst), 0);
        assert_eq!(made.load(Ordering::SeqCst), 2);
        h.stop();
    }

    #[test]
    fn engine_that_disappears_on_recreate_leaves_work_pending() {
        let fx = Fixture::new();
        let rec = Recorder::default();
        let made = Arc::new(AtomicUsize::new(0));
        let alive = Arc::new(AtomicUsize::new(0));
        let (m, a) = (made.clone(), alive.clone());
        let h = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            Box::new(move || {
                // 처음에는 되고, 다시 만들 때는 언어 팩이 사라졌다고 합니다.
                if m.fetch_add(1, Ordering::SeqCst) == 0 {
                    a.fetch_add(1, Ordering::SeqCst);
                    Ok(Box::new(Counted {
                        inner: FakeEngine::default(),
                        alive: a.clone(),
                    }) as Box<dyn OcrEngine>)
                } else {
                    Err(OcrError::NoLanguage)
                }
            }),
            Options {
                enabled: true,
                policy: PowerPolicy::Normal,
                progress_every: Duration::ZERO,
                max_workers: 1,
            },
        )
        .unwrap();
        // 첫 엔진이 만들어졌다가 할 일이 없어 해제될 때까지 기다립니다(부하가 있어도 순서가 같도록).
        eventually(|| made.load(Ordering::SeqCst) == 1 && alive.load(Ordering::SeqCst) == 0);
        let shot = fx.add("a.png", 1);
        h.wake();
        eventually(|| made.load(Ordering::SeqCst) == 2);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(fx.status(&shot), (OcrStatus::Pending, None));
        h.stop();
    }

    #[test]
    fn stop_wakes_parked_workers() {
        let fx = Fixture::new();
        fx.add_many(2);
        let rec = Recorder::default();
        let h = fx.spawn(
            &FakeEngine::default(),
            &rec,
            PowerPolicy::Paused,
            MAX_WORKERS,
            Duration::ZERO,
        );
        eventually(|| rec.resting() == vec![true]);
        h.stop();
        eventually(|| rec.resting() == vec![true, false]);
    }

    #[test]
    fn reload_and_requeue_keeps_old_text_until_new_read_succeeds_and_respects_power_policy() {
        let fx = Fixture::new();
        let shot = fx.add("a.png", 1);
        fx.index
            .set_ocr(shot.id, OcrStatus::Done, Some("기존 한국어 텍스트"))
            .unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = calls.clone();
        let rec = Recorder::default();
        let h = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            Box::new(move || {
                let n = calls_ref.fetch_add(1, Ordering::SeqCst);
                let mut e = FakeEngine::with_delay(80);
                if n >= 1 {
                    // 두 번째(재생성) 엔진은 새 텍스트를 읽는 것처럼 동작합니다.
                    e.delay = Duration::from_millis(20);
                }
                Ok(Box::new(e) as Box<dyn OcrEngine>)
            }),
            Options {
                enabled: true,
                policy: PowerPolicy::Paused,
                progress_every: Duration::ZERO,
                max_workers: 1,
            },
        )
        .unwrap();

        // 처음에는 대기 중이라 아무것도 돌지 않고 기존 텍스트가 검색됩니다.
        thread::sleep(Duration::from_millis(50));
        assert_eq!(fx.index.search("기존 한국어", 10).unwrap().len(), 1);

        // Paused 상태에서 reload_and_requeue -> 상태는 Pending이지만 기존 텍스트와 검색은 유지, 워커는 여전히 대기.
        assert_eq!(h.reload_and_requeue().unwrap(), 1);
        assert_eq!(
            fx.status(&shot),
            (OcrStatus::Pending, Some("기존 한국어 텍스트".into()))
        );
        assert_eq!(fx.index.search("기존 한국어", 10).unwrap().len(), 1);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(fx.status(&shot).0, OcrStatus::Pending);

        // AC(Normal)로 풀리면 새로 만든 엔진으로 다시 읽어 새 텍스트로 바뀝니다.
        h.set_policy(PowerPolicy::Normal);
        eventually(|| fx.status(&shot).0 == OcrStatus::Done);
        eventually(|| rec.last() == Some((1, 1)));
        assert_eq!(fx.status(&shot).1.as_deref(), Some("text of a.png"));
        assert!(calls.load(Ordering::SeqCst) >= 2);
        h.stop();
    }

    #[test]
    fn requeued_failure_keeps_old_text_searchable() {
        let fx = Fixture::new();
        let shot = fx.add("broken.png", 1);
        fx.index
            .set_ocr(shot.id, OcrStatus::Done, Some("보존할 기존 글자"))
            .unwrap();
        assert_eq!(requeue_keeping_text(&fx.index).unwrap(), 1);
        assert_eq!(
            fx.status(&shot),
            (OcrStatus::Pending, Some("보존할 기존 글자".into()))
        );

        let engine = FakeEngine::default();
        engine.broken.lock().unwrap().insert("broken.png".into());
        let rec = Recorder::default();
        let h = fx.spawn_one(&engine, &rec);
        eventually(|| rec.last() == Some((1, 1)));
        h.stop();

        assert_eq!(
            fx.status(&shot),
            (OcrStatus::Failed, Some("보존할 기존 글자".into()))
        );
        assert_eq!(fx.index.search("보존할 기존", 10).unwrap().len(), 1);
    }

    #[test]
    fn reload_recovers_after_initial_no_language() {
        let fx = Fixture::new();
        let shot = fx.add("a.png", 1);
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_ref = attempts.clone();
        let rec = Recorder::default();
        let h = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            Box::new(move || {
                if attempts_ref.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(OcrError::NoLanguage)
                } else {
                    Ok(Box::new(FakeEngine::default()) as Box<dyn OcrEngine>)
                }
            }),
            Options {
                enabled: true,
                policy: PowerPolicy::Normal,
                progress_every: Duration::ZERO,
                max_workers: 1,
            },
        )
        .unwrap();
        eventually(|| attempts.load(Ordering::SeqCst) == 1);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(fx.status(&shot).0, OcrStatus::Pending);

        // 언어 팩 설치 뒤 재시도하면 워커를 다시 띄워 읽습니다.
        h.reload_and_requeue().unwrap();
        eventually(|| fx.status(&shot).0 == OcrStatus::Done);
        h.stop();
    }

    #[test]
    fn disable_ocr_pauses_without_resting_and_reenable_resumes() {
        let fx = Fixture::new();
        let shot = fx.add("a.png", 1);
        let rec = Recorder::default();
        let h = spawn_with(
            fx.index.clone(),
            Box::new(rec.clone()),
            Box::new(|| Ok(Box::new(FakeEngine::default()) as Box<dyn OcrEngine>)),
            Options {
                enabled: false,
                policy: PowerPolicy::Paused,
                progress_every: Duration::ZERO,
                max_workers: 1,
            },
        )
        .unwrap();
        thread::sleep(Duration::from_millis(80));
        assert_eq!(fx.status(&shot).0, OcrStatus::Pending);
        // 기능이 꺼진 동안은 Paused여도 트레이를 "쉬는 중"으로 바꾸지 않습니다.
        assert!(rec.resting().is_empty());

        h.set_policy(PowerPolicy::Normal);
        thread::sleep(Duration::from_millis(60));
        assert_eq!(fx.status(&shot).0, OcrStatus::Pending);

        h.set_enabled(true);
        eventually(|| fx.status(&shot).0 == OcrStatus::Done);
        h.stop();
    }
}
