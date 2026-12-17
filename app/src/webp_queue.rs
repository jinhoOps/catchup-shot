//! 원본 PNG 스크린샷의 무손실 WebP 변환(M5, 옵트인).
//!
//! 사용자 원본 파일에 손을 대는 유일한 기능이라 속도보다 정확성과 크래시 안전을 앞에 둡니다.
//!
//! # 한 장의 순서 (CLAUDE.md §4-1)
//! 1. 기록 `converting` (`webp_conversions`).
//! 2. [`catchup_imaging::convert_to_webp`]: 디코딩 → `.tmp` 인코딩 → 재디코딩 비교 → fsync →
//!    덮어쓰지 않는 확정. 원본은 읽기만 합니다.
//! 3. 원본을 치우기 직전에 [`catchup_imaging::verify_same_pixels`]로 원본과 `.webp`를 한 번 더 비교.
//! 4. 기록 `committed`.
//! 5. 원본을 휴지통으로(`trash`). 실패하면 **우리가 만든 `.webp`만** 지우고 원본과 DB는 그대로 둔 채
//!    `failed`로 남기고, 시간을 두고(백오프) 다시 시도합니다.
//! 6. 한 트랜잭션에서 `shots` 행을 `.webp`로 바꾸고(id, OCR 텍스트, 썸네일, 사용·만든 시각 유지)
//!    기록을 `done`으로 끝냄 → `shot:updated`.
//!
//! 그동안 감시자가 보내는 `.webp` 생성, 원본 삭제 이벤트는 [`ConversionGate`]가 붙잡아 두므로 새
//! 스크린샷이 생기거나 행이 지워지지 않습니다.
//!
//! # 크래시 복구
//! 시작할 때 파이프라인보다 먼저 [`Converter::recover`]가 끝나지 않은 기록(`converting`/`committed`)을
//! 마무리합니다. 원본과 `.webp`가 둘 다 있으면 픽셀을 비교해 같으면 마저 끝내고, 다르면 우리가 만든
//! `.webp`를 지웁니다. `.webp`만 있으면(원본은 이미 휴지통) DB만 마저 바꾸고, 원본만 있으면 남은
//! `.tmp`를 지우고 실패로 남깁니다.
//!
//! # 워커
//! 스레드 하나(EcoQoS)가 `settings.webp_opt_in && policy.webp_allowed()`일 때만 한 장씩 바꿉니다.
//! 폴링하지 않습니다: 설정·정책이 바뀔 때, OCR 회차가 끝날 때 깨어나고, 다음 장이 조건(만든 지·쓴 지
//! 1시간)을 채우는 시각이나 다시 시도할 시각까지는 한 번의 시간 제한 대기로 잡니다.
//!
//! 개인정보: 파일 경로는 `debug!` 이하에서만 남깁니다.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use anyhow::Context;
use catchup_core::{
    PowerPolicy, WebpBatchProgress, WebpBatchResultDto, WebpOriginalPolicy, events,
};
use catchup_imaging::{self as imaging, ConvertOutcome, ImagingError, SkipReason};
use catchup_index::{Conversion, ConversionStage, Index, Shot};
use tauri::{AppHandle, Emitter, Manager};

use crate::pipeline::{PipelineHandle, now_ms, to_dto};
use crate::webp_gate::ConversionGate;

/// 만든 뒤(또는 마지막으로 쓴 뒤) 이만큼 지난 스크린샷만 바꿉니다. 막 찍어 바로 쓰는 장을 건드리지 않으려고.
pub const MIN_AGE: Duration = Duration::from_secs(60 * 60);

/// 한 장을 바꾼 뒤 다음 장까지 쉬는 시간. 전원이 연결돼 있어도 CPU를 계속 붙잡지 않습니다.
pub const PAUSE_BETWEEN: Duration = Duration::from_secs(1);

/// 일시적인 실패(휴지통 거부, 파일 잠김, 중단된 시도) 뒤 다시 시도하기까지의 첫 간격. 실패할 때마다 두 배.
const RETRY_BASE: Duration = Duration::from_secs(10 * 60);
/// 다시 시도 간격의 상한.
const RETRY_MAX: Duration = Duration::from_secs(24 * 60 * 60);
/// 같은 파일에서 일시적 실패가 이만큼 쌓이면 파일이 바뀔 때까지 더 시도하지 않습니다.
const MAX_ATTEMPTS: u32 = 8;

/// 원본 PNG 처리 함수. 테스트는 가짜를 넣고 앱은 휴지통/직접 삭제를 씁니다.
pub type OriginalRemoveFn =
    Box<dyn Fn(&Path, WebpOriginalPolicy) -> anyhow::Result<()> + Send + Sync>;

/// 실제 원본 처리: 휴지통으로 옮기거나(`Trash`), 바로 지웁니다(`Delete`).
pub fn system_remove_original() -> OriginalRemoveFn {
    Box::new(|path, policy| match policy {
        WebpOriginalPolicy::Trash => trash::delete(path).map_err(anyhow::Error::new),
        WebpOriginalPolicy::Delete => fs::remove_file(path).map_err(anyhow::Error::new),
    })
}

fn policy_to_u8(policy: WebpOriginalPolicy) -> u8 {
    match policy {
        WebpOriginalPolicy::Trash => 0,
        WebpOriginalPolicy::Delete => 1,
    }
}

fn policy_from_u8(raw: u8) -> WebpOriginalPolicy {
    match raw {
        1 => WebpOriginalPolicy::Delete,
        _ => WebpOriginalPolicy::Trash,
    }
}

/// 변환기가 밖으로 알리는 일. 테스트에서는 Tauri 없이 기록만 합니다.
pub trait ConvertSink: Send + Sync {
    /// 행이 `.webp`로 바뀌었습니다(`shot:updated`).
    fn shot_updated(&self, shot: &Shot);
    /// `.webp` 자리에 남아 있던 옛 행을 지웠습니다(`shot:removed`).
    fn shot_removed(&self, id: i64);
    /// [`ConversionGate`]가 보관했던 감시 이벤트를 풀었습니다. 파이프라인을 깨웁니다.
    fn release_parked(&self);
    /// 수동 일괄 변환 진행률(`webp-batch:progress`).
    fn batch_progress(&self, _progress: WebpBatchProgress) {}
}

struct TauriSink(AppHandle);

impl ConvertSink for TauriSink {
    fn shot_updated(&self, shot: &Shot) {
        let _ = self.0.emit(events::SHOT_UPDATED, to_dto(shot));
    }
    fn shot_removed(&self, id: i64) {
        let _ = self
            .0
            .emit(events::SHOT_REMOVED, catchup_core::ShotRemoved { id });
    }
    fn release_parked(&self) {
        if let Some(pipeline) = self.0.try_state::<PipelineHandle>() {
            pipeline.flush_parked();
        }
    }
    fn batch_progress(&self, progress: WebpBatchProgress) {
        let _ = self.0.emit(events::WEBP_BATCH_PROGRESS, progress);
    }
}

/// 한 장을 시도한 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt {
    /// 바꿨습니다.
    Converted { before: u64, after: u64 },
    /// 바꾸지 않기로 했습니다(기록됨).
    Skipped(String),
    /// 실패했습니다(기록됨). 원본과 DB는 그대로입니다.
    Failed(String),
}

/// 한 장씩 바꾸는 일과 크래시 복구. 스레드와 상관없이 테스트할 수 있게 분리했습니다.
pub struct Converter {
    pub index: Arc<Index>,
    pub gate: Arc<ConversionGate>,
    pub sink: Box<dyn ConvertSink>,
    pub original_policy: Arc<AtomicU8>,
    pub remove_original: OriginalRemoveFn,
}

impl Converter {
    /// `shot`을 바꿔 봅니다. 결과는 모두 기록합니다. `Err`는 기록조차 못 한 경우(DB 오류)뿐입니다.
    pub fn convert(&self, shot: &Shot) -> anyhow::Result<Attempt> {
        let src = shot.path.clone();
        let target = imaging::webp_target_path(&src);
        let tmp = imaging::webp_tmp_path(&src);
        let release = || self.sink.release_parked();
        let _hold = self.gate.hold(&[&src, &target, &tmp], &release);

        let journal = self.index.begin_conversion(shot, &target, now_ms())?;
        tracing::debug!(id = shot.id, journal, path = %src.display(), "WebP conversion started");

        // 대상 자리에 이미 무언가 있으면 절대 건드리지 않습니다. 크래시 복구가 이 파일을 "우리가 만든
        // .webp"로 오해하지 않도록, 변환을 부르기 전에 건너뜀으로 끝냅니다.
        if exists(&target) {
            return self.skip(journal, shot, "TargetExists");
        }

        let (target, before, after) = match imaging::convert_to_webp(&src) {
            Ok(ConvertOutcome::Converted {
                target,
                before_bytes,
                after_bytes,
            }) => (target, before_bytes, after_bytes),
            Ok(ConvertOutcome::Skipped(SkipReason::SourceChanged)) => {
                // 변환하는 동안 원본이 바뀌었습니다. 조금 뒤에 다시 봅니다.
                return self.fail(journal, shot, "SourceChanged", true);
            }
            Ok(ConvertOutcome::Skipped(reason)) => {
                return self.skip(journal, shot, &format!("{reason:?}"));
            }
            Err(ImagingError::Committed { target, source }) => {
                // 대상은 확정·검증됐지만 정리 단계가 실패했습니다. 아래 재검증 후 계속합니다.
                tracing::debug!(%source, "WebP target committed but cleanup failed; re-verifying");
                remove_quietly(&tmp);
                let after = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                let before = shot.bytes.unwrap_or(0);
                (target, before, after)
            }
            Err(err) => {
                remove_quietly(&tmp);
                // 원본이 사라졌으면(앱이 꺼져 있는 동안 지워짐) 다시 시도해도 소용없습니다.
                let transient = matches!(err, ImagingError::Io(_)) && exists(&src);
                tracing::warn!(id = shot.id, %err, "WebP conversion failed; original untouched");
                return self.fail(journal, shot, &failure_reason(&err), transient);
            }
        };

        self.commit(journal, shot, &src, &target, before, after)
    }

    /// `.webp`가 확정된 뒤: 재검증 → `committed` → 휴지통 → DB 전환.
    fn commit(
        &self,
        journal: i64,
        shot: &Shot,
        src: &Path,
        target: &Path,
        before: u64,
        after: u64,
    ) -> anyhow::Result<Attempt> {
        // 원본을 치우기 직전에 한 번 더 비교합니다. 확정 뒤에 원본이 바뀌었을 수 있습니다.
        match imaging::verify_same_pixels(src, target) {
            Ok(true) => {}
            Ok(false) => {
                self.remove_our_target(target);
                tracing::warn!(id = shot.id, "WebP re-verification failed; original kept");
                return self.fail(journal, shot, "Reverify", false);
            }
            Err(err) => {
                self.remove_our_target(target);
                // 원본을 잠깐 읽지 못한 것이면 나중에 다시, 원본이 사라졌으면(사용자가 치움) 그만.
                let transient = exists(src);
                tracing::warn!(id = shot.id, %err, "cannot re-verify WebP; original kept");
                return self.fail(journal, shot, &failure_reason(&err), transient);
            }
        }

        self.index
            .mark_conversion_committed(journal, before, after, now_ms())?;

        let policy = policy_from_u8(self.original_policy.load(Ordering::Acquire));
        if let Err(err) = (self.remove_original)(src, policy) {
            // 원본은 그대로 있습니다. 우리가 만든 .webp만 지우고 나중에 다시 시도합니다.
            tracing::warn!(
                id = shot.id,
                ?policy,
                "cannot remove the original PNG: {err:#}"
            );
            if exists(src) {
                self.remove_our_target(target);
                let reason = match policy {
                    WebpOriginalPolicy::Trash => "Trash",
                    WebpOriginalPolicy::Delete => "Delete",
                };
                return self.fail(journal, shot, reason, true);
            }
            // 호출은 실패했다는데 원본이 없습니다(이미 옮겨졌거나 누가 치움). .webp가 유일한 사본이므로
            // 지우지 않고 DB를 마저 바꿉니다.
            tracing::warn!(
                id = shot.id,
                "original is gone although removal failed; keeping the WebP"
            );
        }

        self.finish(journal, shot.id, target)?;
        tracing::info!(id = shot.id, before, after, "screenshot converted to WebP");
        Ok(Attempt::Converted { before, after })
    }

    /// 원본이 치워진 뒤: `shots` 행을 `.webp`로 바꾸고 기록을 끝낸 뒤 UI에 알립니다.
    fn finish(&self, journal: i64, shot_id: i64, target: &Path) -> anyhow::Result<()> {
        let bytes = fs::metadata(target)
            .context("변환한 WebP를 찾을 수 없습니다")?
            .len();
        let hash = imaging::hash_file(target).context("WebP 해시를 계산할 수 없습니다")?;
        let done =
            self.index
                .finish_conversion(journal, shot_id, target, bytes, &hash, now_ms())?;
        if let Some(replaced) = done.replaced {
            self.sink.shot_removed(replaced);
        }
        if let Some(shot) = &done.shot {
            self.sink.shot_updated(shot);
        }
        Ok(())
    }

    fn skip(&self, journal: i64, shot: &Shot, reason: &str) -> anyhow::Result<Attempt> {
        tracing::info!(id = shot.id, reason, "WebP conversion skipped");
        self.index
            .end_conversion(journal, ConversionStage::Skipped, reason, None, now_ms())?;
        Ok(Attempt::Skipped(reason.to_owned()))
    }

    /// 실패로 끝냅니다. `transient`면 백오프 뒤에 다시 시도하고, 아니면 파일이 바뀔 때까지 시도하지 않습니다.
    fn fail(
        &self,
        journal: i64,
        shot: &Shot,
        reason: &str,
        transient: bool,
    ) -> anyhow::Result<Attempt> {
        let now = now_ms();
        let retry_at = if transient {
            // 지금 끝내는 기록은 아직 `converting`/`committed`라 세지 않으므로 +1.
            let failures = self.index.count_failed_conversions(shot)? + 1;
            retry_after(failures).map(|d| now.saturating_add(duration_ms(d)))
        } else {
            None
        };
        self.index
            .end_conversion(journal, ConversionStage::Failed, reason, retry_at, now)?;
        Ok(Attempt::Failed(reason.to_owned()))
    }

    /// 우리가 방금 만든 `.webp`를 지웁니다(롤백). 실패해도 원본은 그대로라 로그만 남깁니다.
    fn remove_our_target(&self, target: &Path) {
        if let Err(err) = fs::remove_file(target)
            && err.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%err, "cannot remove the WebP we created");
            tracing::debug!(path = %target.display(), "WebP left behind");
        }
    }

    /// 끝나지 않은 기록을 마무리합니다(시작할 때, 파이프라인보다 먼저). 마무리한 기록 수를 돌려줍니다.
    pub fn recover(&self) -> usize {
        let open = match self.index.open_conversions() {
            Ok(open) => open,
            Err(err) => {
                tracing::warn!(%err, "cannot read the WebP journal; recovery skipped");
                return 0;
            }
        };
        let mut handled = 0;
        for row in &open {
            match self.recover_one(row) {
                Ok(()) => handled += 1,
                Err(err) => tracing::warn!(journal = row.id, "WebP recovery failed: {err:#}"),
            }
        }
        if handled > 0 {
            tracing::info!(handled, "finished interrupted WebP conversions");
        }
        handled
    }

    fn recover_one(&self, row: &Conversion) -> anyhow::Result<()> {
        let src = &row.source_path;
        let target = &row.target_path;
        let tmp = imaging::webp_tmp_path(src);
        let release = || self.sink.release_parked();
        let _hold = self.gate.hold(&[src, target, &tmp], &release);
        // 복구용 `Shot` 모양: 백오프는 같은 경로·해시의 실패 기록으로 셉니다.
        let probe = recovery_shot(row);
        tracing::debug!(journal = row.id, stage = ?row.stage, path = %src.display(), "recovering WebP conversion");

        match (exists(src), exists(target)) {
            (true, true) => {
                if !looks_like_ours(row, src, target) {
                    // 우리가 만든 파일이라는 증거가 없습니다. 어느 쪽도 건드리지 않습니다.
                    remove_quietly(&tmp);
                    tracing::warn!(
                        journal = row.id,
                        "WebP target is not ours; leaving both files"
                    );
                    self.fail(row.id, &probe, "RecoverTargetNotOurs", false)?;
                    return Ok(());
                }
                match imaging::verify_same_pixels(src, target) {
                    Ok(true) => {
                        remove_quietly(&tmp);
                        let before = row
                            .before_bytes
                            .or_else(|| fs::metadata(src).ok().map(|m| m.len()))
                            .unwrap_or(0);
                        let after = fs::metadata(target).map(|m| m.len()).unwrap_or(0);
                        if row.stage == ConversionStage::Converting {
                            self.index.mark_conversion_committed(
                                row.id,
                                before,
                                after,
                                now_ms(),
                            )?;
                        }
                        let policy = policy_from_u8(self.original_policy.load(Ordering::Acquire));
                        if let Err(err) = (self.remove_original)(src, policy) {
                            tracing::warn!(
                                journal = row.id,
                                ?policy,
                                "recovery cannot remove the original: {err:#}"
                            );
                            if exists(src) {
                                self.remove_our_target(target);
                                let reason = match policy {
                                    WebpOriginalPolicy::Trash => "Trash",
                                    WebpOriginalPolicy::Delete => "Delete",
                                };
                                self.fail(row.id, &probe, reason, true)?;
                                return Ok(());
                            }
                        }
                        self.finish(row.id, row.shot_id, target)
                    }
                    Ok(false) | Err(_) => {
                        self.remove_our_target(target);
                        remove_quietly(&tmp);
                        self.fail(row.id, &probe, "RecoverMismatch", false)?;
                        Ok(())
                    }
                }
            }
            (false, true) => {
                // 원본은 이미 휴지통에 있습니다. DB만 마저 바꿉니다.
                remove_quietly(&tmp);
                self.finish(row.id, row.shot_id, target)
            }
            (true, false) => {
                remove_quietly(&tmp);
                self.fail(row.id, &probe, "Interrupted", true)?;
                Ok(())
            }
            (false, false) => {
                remove_quietly(&tmp);
                self.fail(row.id, &probe, "Missing", false)?;
                Ok(())
            }
        }
    }
}

/// 복구 때 백오프를 세려고 기록에서 만든 최소한의 `Shot`.
fn recovery_shot(row: &Conversion) -> Shot {
    Shot {
        id: row.shot_id,
        folder_id: None,
        path: row.source_path.clone(),
        source: catchup_core::ShotSource::File,
        created_at: 0,
        width: None,
        height: None,
        bytes: row.before_bytes,
        hash: row.source_hash.clone(),
        format: None,
        thumb_path: None,
        ocr_status: catchup_index::OcrStatus::Done,
        ocr_text: None,
        used_at: None,
        hidden: false,
        color_profile: None,
    }
}

/// 원본과 대상이 둘 다 있을 때, 대상이 우리가 만든 `.webp`라는 증거가 있는지.
///
/// 변환은 원본의 수정 시각을 `.webp`에 복사하고, `committed` 기록에는 `.webp` 크기가 남습니다.
/// 사용자가 원래 갖고 있던 같은 이름의 `.webp`라면 둘 다 맞을 리 없습니다.
fn looks_like_ours(row: &Conversion, src: &Path, target: &Path) -> bool {
    let Ok(target_meta) = fs::metadata(target) else {
        return false;
    };
    if row
        .after_bytes
        .is_some_and(|after| after == target_meta.len())
    {
        return true;
    }
    let src_modified = fs::metadata(src).and_then(|m| m.modified()).ok();
    src_modified.is_some() && target_meta.modified().ok() == src_modified
}

/// `failures`번째 일시적 실패 뒤 기다릴 시간. 너무 많이 실패했으면 `None`(파일이 바뀔 때까지 안 함).
fn retry_after(failures: u32) -> Option<Duration> {
    if failures >= MAX_ATTEMPTS {
        return None;
    }
    let factor = 1u32 << failures.saturating_sub(1).min(16);
    Some(RETRY_BASE.saturating_mul(factor).min(RETRY_MAX))
}

fn duration_ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// 기록에 남길 실패 이유. 경로가 들어가지 않는 짧은 이름입니다.
fn failure_reason(err: &ImagingError) -> String {
    match err {
        ImagingError::Io(e) => format!("Io({:?})", e.kind()),
        ImagingError::Image(_) => "Decode".to_owned(),
        ImagingError::UnsupportedFormat => "UnsupportedFormat".to_owned(),
        ImagingError::MalformedPng => "MalformedPng".to_owned(),
        ImagingError::Encode(_) => "Encode".to_owned(),
        ImagingError::VerificationFailed => "VerificationFailed".to_owned(),
        ImagingError::Committed { .. } => "Committed".to_owned(),
        _ => "Other".to_owned(),
    }
}

/// 심볼릭 링크를 따라가지 않고 그 경로에 무언가 있는지.
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 앱이 만든 `.tmp`를 지웁니다(없으면 그만). imaging 계약상 지워도 되는 파일만 넘깁니다.
fn remove_quietly(tmp: &Path) {
    if let Err(err) = fs::remove_file(tmp)
        && err.kind() != io::ErrorKind::NotFound
    {
        tracing::debug!(%err, "cannot remove leftover WebP .tmp");
    }
}

// --- 워커 ----------------------------------------------------------------------------------

const BATCH_LIMIT: u32 = 10_000;

struct BatchRequest {
    include_pending_ocr: bool,
    reply: mpsc::Sender<anyhow::Result<WebpBatchResultDto>>,
}

struct State {
    enabled: bool,
    /// OCR 기능이 꺼져 있음. OCR 대기 장도 후보로 봅니다(OCR이 끝내 주지 않으므로).
    ocr_disabled: bool,
    policy: PowerPolicy,
    stopped: bool,
    /// 깨움이 왔음. 후보를 다시 봅니다.
    woken: bool,
    batch: Option<BatchRequest>,
    batch_running: bool,
}

impl State {
    fn may_run(&self) -> bool {
        self.enabled && self.policy.webp_allowed() && !self.stopped
    }
}

struct Shared {
    original_policy: Arc<AtomicU8>,
    state: Mutex<State>,
    cv: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 변환 워커를 깨우고 설정·정책을 알리는 핸들. `app.manage()`로 등록합니다.
#[derive(Clone)]
pub struct WebpHandle {
    shared: Arc<Shared>,
}

impl WebpHandle {
    /// 설정의 WebP 옵트인이 바뀌었습니다.
    pub fn set_enabled(&self, on: bool) {
        let mut st = self.shared.lock();
        if st.enabled != on {
            tracing::info!(on, "WebP conversion setting changed");
        }
        st.enabled = on;
        st.woken = true;
        self.shared.cv.notify_all();
    }

    /// 설정의 OCR 기능이 켜지거나 꺼졌습니다. 꺼지면 OCR이 안 끝난 장도 변환 대상이 됩니다.
    pub fn set_ocr_enabled(&self, on: bool) {
        let mut st = self.shared.lock();
        st.ocr_disabled = !on;
        st.woken = true;
        self.shared.cv.notify_all();
    }

    /// 원본 PNG 처리 방식(휴지통 vs 바로 지우기)이 바뀌었습니다.
    pub fn set_original_policy(&self, policy: WebpOriginalPolicy) {
        self.shared
            .original_policy
            .store(policy_to_u8(policy), Ordering::Release);
    }

    /// 이미 있는 PNG를 지금 한꺼번에 WebP로 바꿉니다(1시간 조건과 자동 옵트인을 우회).
    pub fn convert_existing(
        &self,
        include_pending_ocr: bool,
    ) -> anyhow::Result<WebpBatchResultDto> {
        let (tx, rx) = mpsc::channel();
        {
            let mut st = self.shared.lock();
            anyhow::ensure!(!st.stopped, "변환기가 종료 중이에요");
            anyhow::ensure!(
                st.batch.is_none() && !st.batch_running,
                "이미 기존 PNG를 변환하고 있어요"
            );
            st.batch = Some(BatchRequest {
                include_pending_ocr,
                reply: tx,
            });
            st.woken = true;
            self.shared.cv.notify_all();
        }
        rx.recv().context("일괄 변환 결과를 받지 못했어요")?
    }

    /// 전원 정책이 바뀌었습니다. WebP는 Normal(AC)에서만 돕니다.
    pub fn set_policy(&self, policy: PowerPolicy) {
        let mut st = self.shared.lock();
        st.policy = policy;
        st.woken = true;
        self.shared.cv.notify_all();
    }

    /// 후보가 생겼을 수 있습니다(OCR 회차가 끝남 등). 블로킹하지 않습니다.
    pub fn wake(&self) {
        let mut st = self.shared.lock();
        st.woken = true;
        self.shared.cv.notify_all();
    }

    /// 워커를 멈춥니다. 바꾸는 중인 장은 끝내고 스레드가 끝납니다.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn stop(&self) {
        let mut st = self.shared.lock();
        st.stopped = true;
        self.shared.cv.notify_all();
    }
}

/// 워커 설정.
pub struct Options {
    pub enabled: bool,
    /// 설정에서 OCR 기능이 꺼져 있는지.
    pub ocr_disabled: bool,
    pub policy: PowerPolicy,
    pub min_age: Duration,
    pub pause_between: Duration,
}

/// 진짜 앱의 변환기(Tauri 이벤트, 설정에 따른 원본 처리).
pub fn converter(
    app: &AppHandle,
    index: Arc<Index>,
    gate: Arc<ConversionGate>,
    original_policy: WebpOriginalPolicy,
) -> Converter {
    Converter {
        index,
        gate,
        sink: Box::new(TauriSink(app.clone())),
        original_policy: Arc::new(AtomicU8::new(policy_to_u8(original_policy))),
        remove_original: system_remove_original(),
    }
}

/// 디버그 빌드 전용: `CATCHUP_WEBP_MIN_AGE_SECS`로 1시간 조건을 줄입니다(라이브 확인용).
pub fn min_age_from_env() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("CATCHUP_WEBP_MIN_AGE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        tracing::info!(
            secs,
            "CATCHUP_WEBP_MIN_AGE_SECS overrides the WebP age rule"
        );
        return Duration::from_secs(secs);
    }
    MIN_AGE
}

/// 워커 스레드를 띄웁니다.
pub fn spawn(converter: Converter, options: Options) -> anyhow::Result<WebpHandle> {
    let shared = Arc::new(Shared {
        original_policy: converter.original_policy.clone(),
        state: Mutex::new(State {
            enabled: options.enabled,
            ocr_disabled: options.ocr_disabled,
            policy: options.policy,
            stopped: false,
            woken: true,
            batch: None,
            batch_running: false,
        }),
        cv: Condvar::new(),
    });
    let handle = WebpHandle {
        shared: shared.clone(),
    };
    thread::Builder::new()
        .name("catchup-webp".into())
        .spawn(move || {
            if let Err(err) = catchup_platform_win::ecoqos::enable_for_current_thread() {
                tracing::debug!(%err, "cannot enable EcoQoS for the WebP worker");
            }
            run(&shared, &converter, &options);
        })
        .context("WebP 변환 스레드를 시작할 수 없습니다")?;
    Ok(handle)
}

fn run_batch(
    shared: &Shared,
    converter: &Converter,
    include_pending_ocr: bool,
) -> anyhow::Result<WebpBatchResultDto> {
    let folders = converter.gate.watched_folders();
    let candidates =
        converter
            .index
            .webp_batch_candidates(&folders, include_pending_ocr, BATCH_LIMIT)?;
    let total = u32::try_from(candidates.len()).unwrap_or(u32::MAX);
    converter
        .sink
        .batch_progress(WebpBatchProgress { done: 0, total });

    let mut result = WebpBatchResultDto::default();
    for (idx, shot) in candidates.iter().enumerate() {
        if shared.lock().stopped {
            break;
        }
        match converter.convert(shot) {
            Ok(Attempt::Converted { before, after }) => {
                result.converted = result.converted.saturating_add(1);
                result.saved_bytes = result
                    .saved_bytes
                    .saturating_add(before.saturating_sub(after));
            }
            Ok(Attempt::Skipped(_)) => {
                result.skipped = result.skipped.saturating_add(1);
            }
            Ok(Attempt::Failed(_)) | Err(_) => {
                result.failed = result.failed.saturating_add(1);
            }
        }
        let done = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        converter
            .sink
            .batch_progress(WebpBatchProgress { done, total });
    }
    Ok(result)
}

fn run(shared: &Shared, converter: &Converter, options: &Options) {
    let min_age = duration_ms(options.min_age);
    let mut st = shared.lock();
    loop {
        if st.stopped {
            break;
        }
        let include_pending_ocr = st.ocr_disabled;
        if let Some(req) = st.batch.take() {
            st.batch_running = true;
            st.woken = false;
            drop(st);
            let res = run_batch(shared, converter, req.include_pending_ocr);
            st = shared.lock();
            st.batch_running = false;
            drop(st);
            let _ = req.reply.send(res);
            st = shared.lock();
            continue;
        }
        if !st.may_run() {
            st.woken = false;
            st = shared.cv.wait(st).unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        st.woken = false;
        drop(st);

        let now = now_ms();
        let folders = converter.gate.watched_folders();
        let picked = converter
            .index
            .webp_candidates(
                now,
                now.saturating_sub(min_age),
                &folders,
                1,
                include_pending_ocr,
            )
            .map(|mut v| v.pop());
        let mut wait: Option<Duration> = None;
        let mut sleep_until_woken = false;
        match picked {
            Ok(Some(shot)) => {
                match converter.convert(&shot) {
                    Ok(_) => wait = Some(options.pause_between),
                    Err(err) => {
                        // 기록조차 못 했습니다. 같은 장을 계속 집지 않도록 다음 깨움까지 쉽니다.
                        tracing::warn!("WebP conversion bookkeeping failed: {err:#}");
                        sleep_until_woken = true;
                    }
                }
            }
            Ok(None) => match converter.index.next_webp_candidate_at(
                now,
                min_age,
                &folders,
                include_pending_ocr,
            ) {
                Ok(Some(at)) => {
                    let ms = u64::try_from(at.saturating_sub(now_ms())).unwrap_or(0);
                    // 시계가 크게 바뀌어도 너무 오래 잠들지 않게 한 시간으로 자릅니다.
                    wait = Some(Duration::from_millis(ms.max(1)).min(MIN_AGE.max(options.min_age)));
                }
                Ok(None) => sleep_until_woken = true,
                Err(err) => {
                    tracing::warn!(%err, "cannot plan the next WebP conversion");
                    sleep_until_woken = true;
                }
            },
            Err(err) => {
                tracing::warn!(%err, "cannot read WebP candidates");
                sleep_until_woken = true;
            }
        }

        st = shared.lock();
        if st.woken || st.stopped || !st.may_run() {
            continue;
        }
        if sleep_until_woken {
            st = shared.cv.wait(st).unwrap_or_else(PoisonError::into_inner);
        } else if let Some(wait) = wait.filter(|w| !w.is_zero()) {
            st = shared
                .cv
                .wait_timeout_while(st, wait, |s| !s.woken && !s.stopped && s.may_run())
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
    drop(st);
    tracing::info!("WebP worker stopped");
}

#[cfg(test)]
#[path = "webp_queue_tests.rs"]
mod tests;
