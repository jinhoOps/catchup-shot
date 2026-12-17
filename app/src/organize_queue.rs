//! 날짜 폴더 정리를 지연시키는 워커.
//!
//! 새 스크린샷은 원래 경로에 그대로 색인·알림되고, 만든 지 [`MIN_AGE`](WebP와 같은 1시간)가 지난 뒤에야
//! 날짜 폴더로 옮깁니다. 방금 찍은 파일이 곧바로 사라져 탐색기·캡처 도구·다른 앱에서 원래 경로로
//! 여는 흐름이 깨지는 것을 막으려는 것입니다.
//!
//! 폴링하지 않습니다. 한 회차를 돈 뒤 다음 마감(가장 어린 장이 1시간이 되는 시각, 건너뛴 장의 재시도 시각)
//! 까지 한 번의 시간 제한 대기로 잡고, 설정 변경·새 장 색인·종료 때 깨어납니다.
//!
//! 전원 정책과는 무관하게 돕니다. 파일 이름 바꾸기(같은 볼륨 이동)는 가볍고, 배터리를 아끼려고 미루면
//! 폴더 맨 위에 장이 쌓이기만 하기 때문입니다. 무거운 일(OCR·WebP)만 정책을 따릅니다.
//!
//! WebP 변환과는 [`ConversionGate`]로 부딪히지 않게 합니다: 변환이 잡은 장은 건너뛰고 나중에 다시 봅니다.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use anyhow::Context;
use catchup_core::events;
use catchup_index::Index;
use tauri::{AppHandle, Emitter, Manager};

use crate::organizer;
use crate::pipeline::{PipelineHandle, now_ms, to_dto};
use crate::webp_gate::ConversionGate;

/// 만든 지 이만큼 지난 스크린샷만 날짜 폴더로 옮깁니다(WebP 변환과 같은 기준).
pub const MIN_AGE: Duration = Duration::from_secs(60 * 60);

/// 시계가 크게 바뀌어도 너무 오래 잠들지 않게 하는 대기 상한.
const MAX_SLEEP: Duration = Duration::from_secs(60 * 60);

/// 워커가 보는 정리 설정.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrganizeConfig {
    pub enabled: bool,
    pub user_folders: Vec<PathBuf>,
    pub implicit_folder: Option<PathBuf>,
    pub date_folder_format: String,
}

struct State {
    config: OrganizeConfig,
    stopped: bool,
    /// 깨움이 왔음. 다시 훑습니다.
    woken: bool,
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 정리 워커를 깨우고 설정을 알리는 핸들. `app.manage()`로 등록합니다.
#[derive(Clone)]
pub struct OrganizeHandle {
    shared: Arc<Shared>,
}

impl OrganizeHandle {
    /// 설정이나 감시 폴더가 바뀌었습니다.
    pub fn set_config(&self, config: OrganizeConfig) {
        let mut st = self.shared.lock();
        st.config = config;
        st.woken = true;
        self.shared.cv.notify_all();
    }

    /// 새 장이 색인됐습니다. 블로킹하지 않습니다.
    pub fn wake(&self) {
        let mut st = self.shared.lock();
        st.woken = true;
        self.shared.cv.notify_all();
    }

    /// 워커를 멈춥니다.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn stop(&self) {
        let mut st = self.shared.lock();
        st.stopped = true;
        self.shared.cv.notify_all();
    }
}

/// 디버그 빌드 전용: `CATCHUP_ORGANIZE_MIN_AGE_SECS`로 지연을 줄입니다(라이브 확인용).
pub fn min_age_from_env() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("CATCHUP_ORGANIZE_MIN_AGE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        tracing::info!(
            secs,
            "CATCHUP_ORGANIZE_MIN_AGE_SECS overrides the organize delay"
        );
        return Duration::from_secs(secs);
    }
    MIN_AGE
}

/// 워커 스레드를 띄웁니다.
pub fn spawn(
    app: AppHandle,
    index: Arc<Index>,
    gate: Arc<ConversionGate>,
    config: OrganizeConfig,
    min_age: Duration,
) -> anyhow::Result<OrganizeHandle> {
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            config,
            stopped: false,
            woken: true,
        }),
        cv: Condvar::new(),
    });
    let handle = OrganizeHandle {
        shared: shared.clone(),
    };
    thread::Builder::new()
        .name("catchup-organize".into())
        .spawn(move || {
            if let Err(err) = catchup_platform_win::ecoqos::enable_for_current_thread() {
                tracing::debug!(%err, "cannot enable EcoQoS for the organize worker");
            }
            let on_release = || {
                if let Some(pipeline) = app.try_state::<PipelineHandle>() {
                    pipeline.flush_parked();
                }
            };
            let on_updated = |shot: &catchup_index::Shot| {
                let _ = app.emit(events::SHOT_UPDATED, to_dto(shot));
            };
            run(&shared, &index, &gate, min_age, &on_updated, &on_release);
        })
        .context("정리 스레드를 시작할 수 없습니다")?;
    Ok(handle)
}

fn run(
    shared: &Shared,
    index: &Index,
    gate: &ConversionGate,
    min_age: Duration,
    on_updated: &dyn Fn(&catchup_index::Shot),
    on_release: &dyn Fn(),
) {
    let min_age_ms = i64::try_from(min_age.as_millis()).unwrap_or(i64::MAX);
    let mut st = shared.lock();
    loop {
        if st.stopped {
            break;
        }
        if !st.config.enabled {
            st.woken = false;
            st = shared.cv.wait(st).unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        st.woken = false;
        let config = st.config.clone();
        drop(st);

        let now = now_ms();
        let wait = match organizer::organize_due(
            index,
            gate,
            &config.user_folders,
            config.implicit_folder.as_deref(),
            &config.date_folder_format,
            min_age_ms,
            now,
            on_updated,
            on_release,
        ) {
            Ok(outcome) => {
                if outcome.moved > 0 {
                    tracing::info!(
                        moved = outcome.moved,
                        "organized screenshots into date folders"
                    );
                }
                outcome.next_at.map(|at| {
                    let ms = u64::try_from(at.saturating_sub(now_ms())).unwrap_or(0);
                    Duration::from_millis(ms.max(1)).min(MAX_SLEEP.max(min_age))
                })
            }
            Err(err) => {
                tracing::warn!("cannot organize screenshots: {err:#}");
                None
            }
        };

        st = shared.lock();
        if st.woken || st.stopped {
            continue;
        }
        st = match wait {
            Some(wait) => {
                shared
                    .cv
                    .wait_timeout_while(st, wait, |s| !s.woken && !s.stopped)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => shared.cv.wait(st).unwrap_or_else(PoisonError::into_inner),
        };
    }
    tracing::info!("organize worker stopped");
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Instant;

    use catchup_core::{ShotSource, normalize_path};
    use catchup_index::NewShot;

    use super::*;

    #[test]
    fn worker_sleeps_until_the_shot_is_old_enough_then_moves_it_and_stops_on_request() {
        let tmp = tempfile::tempdir().unwrap();
        let shots = normalize_path(&tmp.path().join("Screenshots"));
        fs::create_dir_all(&shots).unwrap();
        let file = shots.join("a.png");
        fs::write(&file, b"png").unwrap();
        let index = Arc::new(Index::open_in_memory().unwrap());
        let row = index
            .insert_shot(&NewShot::new(file.clone(), ShotSource::File, now_ms()))
            .unwrap();
        let gate = Arc::new(ConversionGate::default());
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                config: OrganizeConfig {
                    enabled: true,
                    user_folders: vec![shots.clone()],
                    implicit_folder: None,
                    date_folder_format: "yyyy-MM".into(),
                },
                stopped: false,
                woken: true,
            }),
            cv: Condvar::new(),
        });
        let handle = OrganizeHandle {
            shared: shared.clone(),
        };
        let worker = {
            let (index, gate) = (index.clone(), gate.clone());
            thread::spawn(move || {
                run(
                    &shared,
                    &index,
                    &gate,
                    Duration::from_millis(400),
                    &|_| {},
                    &|| {},
                );
            })
        };

        // 첫 회차에는 아직 어려서 그대로 둡니다.
        thread::sleep(Duration::from_millis(100));
        assert!(file.is_file());

        let start = Instant::now();
        while file.exists() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !file.exists(),
            "worker should move the shot after the delay"
        );
        let moved = index.list_shots(None, 10).unwrap().items;
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].id, row.id);
        assert!(moved[0].path.is_file());

        handle.stop();
        worker.join().unwrap();
    }
}
