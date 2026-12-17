//! WebP 변환 기록(저널)과 후보 조회(M5).
//!
//! 한 장을 변환하는 순서는 CLAUDE.md §4-1을 따르고, 각 단계가 끝날 때마다 이 테이블에 남깁니다.
//!
//! `converting` → (`.webp` 확정, 재검증) → `committed` → (원본 휴지통) → `done`(+ `shots` 행 전환)
//!
//! 중간에 앱이 꺼지면 `converting`/`committed`로 남은 행을 다음 시작 때 [`Index::open_conversions`]로 찾아
//! 마무리합니다. 실패·건너뜀은 `failed`/`skipped`로 남기고, `retry_at`이 없으면 그 파일(경로 + 해시)이
//! 바뀔 때까지 다시 시도하지 않습니다.

use std::path::{Path, PathBuf};

use rusqlite::types::Type;
use rusqlite::{OptionalExtension, Row, params};

use crate::{Index, Result, SHOT_COLUMNS, Shot, path_str, shot_from_row};

/// 변환 시도의 단계. DB의 `webp_conversions.stage` 문자열과 1:1입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConversionStage {
    /// 기록을 남기고 변환을 시작했습니다. 원본은 아직 그대로입니다.
    Converting,
    /// `.webp`가 확정되고 재검증까지 통과했습니다. 이제 원본을 휴지통으로 보냅니다.
    Committed,
    /// 원본을 휴지통으로 보내고 `shots` 행을 `.webp`로 바꿨습니다.
    Done,
    /// 실패했습니다. 원본과 `shots` 행은 그대로입니다.
    Failed,
    /// 변환하지 않기로 했습니다(애니메이션, 색 프로파일, 더 작아지지 않음 등).
    Skipped,
}

impl ConversionStage {
    /// DB에 저장하는 문자열.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Converting => "converting",
            Self::Committed => "committed",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    /// DB 문자열을 단계로 바꿉니다.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "converting" => Self::Converting,
            "committed" => Self::Committed,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "skipped" => Self::Skipped,
            _ => return None,
        })
    }

    /// 아직 끝나지 않은(크래시 복구가 필요한) 단계인지.
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Converting | Self::Committed)
    }
}

/// `webp_conversions` 테이블의 한 행.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    pub id: i64,
    pub shot_id: i64,
    pub source_path: PathBuf,
    pub target_path: PathBuf,
    /// 시도할 때의 `shots.hash`.
    pub source_hash: Option<Vec<u8>>,
    pub stage: ConversionStage,
    pub reason: Option<String>,
    pub before_bytes: Option<u64>,
    pub after_bytes: Option<u64>,
    /// 이 시각(unix ms) 뒤에 다시 시도합니다. `None`이면 파일이 바뀔 때까지 시도하지 않습니다.
    pub retry_at: Option<i64>,
    pub started_at: i64,
    pub updated_at: i64,
}

/// 설정 창의 WebP 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WebpStats {
    /// 변환을 마친 장 수.
    pub converted: u64,
    /// 줄인 바이트 합(원본 크기 − WebP 크기).
    pub saved_bytes: u64,
    /// 아직 변환하지 않았고, 변환 대상이 될 수 있는 PNG 장 수(시간 조건과 OCR 대기 포함).
    pub pending: u64,
}

/// [`Index::finish_conversion`]의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedConversion {
    /// `.webp`로 바뀐 행. 그 사이 행이 지워졌으면 `None`.
    pub shot: Option<Shot>,
    /// `.webp` 경로에 남아 있던 다른 행을 지웠다면 그 id. UI에서 빼야 합니다.
    pub replaced: Option<i64>,
}

const CONVERSION_COLUMNS: &str = "id, shot_id, source_path, target_path, source_hash, stage, \
     reason, before_bytes, after_bytes, retry_at, started_at, updated_at";

/// 변환 후보와 대기 수에 공통인 조건: **지금 감시 중인** 폴더의 파일 PNG.
///
/// `folders_param`은 감시 폴더 id의 JSON 배열(`[1,2]`)을 받는 매개변수입니다([`folder_list`]).
/// 앱이 꺼진 사이 감시에서 뺀 폴더의 행은 DB에 남아 있을 수 있으므로 `folder_id IS NOT NULL`로는
/// 부족합니다. 사용자가 더는 맡기지 않은 폴더의 원본은 절대 건드리지 않습니다.
fn png_file(folders_param: &str) -> String {
    format!(
        "source = 'file' AND format = 'png'
         AND folder_id IN (SELECT value FROM json_each({folders_param}))"
    )
}

/// OCR이 끝난 장만 고르는 조건. `include_pending_ocr`면 OCR 상태를 따지지 않습니다.
fn ocr_filter(include_pending_ocr: bool) -> &'static str {
    if include_pending_ocr {
        ""
    } else {
        " AND ocr_status IN (1, 2)"
    }
}

/// 폴더 id 목록을 `json_each`에 넘길 JSON 배열로.
fn folder_list(folders: &[i64]) -> String {
    let ids: Vec<String> = folders.iter().map(i64::to_string).collect();
    format!("[{}]", ids.join(","))
}

/// `shots` 행(바깥 쿼리)을 지금 막고 있는 기록이 있는지. `?now`는 unix ms 매개변수 번호로 바꿉니다.
///
/// 같은 경로·같은 해시에 대한 기록만 셉니다. 파일이 바뀌면(해시가 다르면) 다시 후보가 됩니다.
fn blocked_by_journal(now_param: &str, permanent_only: bool) -> String {
    let retry = if permanent_only {
        "c.retry_at IS NULL".to_owned()
    } else {
        format!("(c.retry_at IS NULL OR c.retry_at > {now_param})")
    };
    format!(
        "EXISTS (SELECT 1 FROM webp_conversions c
                 WHERE c.shot_id = shots.id AND c.source_path = shots.path
                   AND c.source_hash IS shots.hash
                   AND (c.stage IN ('converting', 'committed')
                        OR (c.stage IN ('failed', 'skipped') AND {retry})))"
    )
}

impl Index {
    /// 변환을 시작한다고 기록하고(`converting`) 기록 id를 돌려줍니다.
    pub fn begin_conversion(&self, shot: &Shot, target: &Path, now_ms: i64) -> Result<i64> {
        let source = path_str(&shot.path)?;
        let target = path_str(target)?;
        let id = self
            .conn()
            .prepare_cached(
                "INSERT INTO webp_conversions
                   (shot_id, source_path, target_path, source_hash, stage, before_bytes,
                    started_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'converting', ?5, ?6, ?6)
                 RETURNING id",
            )?
            .query_row(
                params![shot.id, source, target, shot.hash, shot.bytes, now_ms],
                |r| r.get(0),
            )?;
        Ok(id)
    }

    /// `.webp`가 확정되고 재검증을 통과했다고 기록합니다(`committed`).
    pub fn mark_conversion_committed(
        &self,
        id: i64,
        before_bytes: u64,
        after_bytes: u64,
        now_ms: i64,
    ) -> Result<()> {
        self.conn()
            .prepare_cached(
                "UPDATE webp_conversions
                 SET stage = 'committed', before_bytes = ?2, after_bytes = ?3, updated_at = ?4
                 WHERE id = ?1",
            )?
            .execute(params![id, before_bytes, after_bytes, now_ms])?;
        Ok(())
    }

    /// 실패(`failed`)나 건너뜀(`skipped`)으로 끝냅니다. `retry_at`이 없으면 파일이 바뀔 때까지
    /// 다시 시도하지 않습니다.
    pub fn end_conversion(
        &self,
        id: i64,
        stage: ConversionStage,
        reason: &str,
        retry_at: Option<i64>,
        now_ms: i64,
    ) -> Result<()> {
        debug_assert!(matches!(
            stage,
            ConversionStage::Failed | ConversionStage::Skipped
        ));
        self.conn()
            .prepare_cached(
                "UPDATE webp_conversions
                 SET stage = ?2, reason = ?3, retry_at = ?4, updated_at = ?5
                 WHERE id = ?1",
            )?
            .execute(params![id, stage.as_str(), reason, retry_at, now_ms])?;
        Ok(())
    }

    /// 원본을 휴지통으로 보낸 뒤 부릅니다. 한 트랜잭션에서 `shots` 행을 `.webp`로 바꾸고
    /// (경로, 형식, 크기, 해시. id, OCR 텍스트, 썸네일, 사용 시각, 만든 시각은 그대로) 기록을
    /// `done`으로 끝냅니다.
    ///
    /// 행의 경로가 이미 `to`여도(복구에서 다시 불러도) 같은 결과가 됩니다. `to` 경로에 다른 행이
    /// 있으면(남은 옛 행) 지우고 그 id를 [`FinishedConversion::replaced`]로 알려 줍니다.
    pub fn finish_conversion(
        &self,
        id: i64,
        shot_id: i64,
        to: &Path,
        bytes: u64,
        hash: &[u8],
        now_ms: i64,
    ) -> Result<FinishedConversion> {
        let to = path_str(to)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let replaced: Option<i64> = tx
            .prepare_cached("SELECT id FROM shots WHERE path = ?1 AND id <> ?2")?
            .query_row(params![to, shot_id], |r| r.get(0))
            .optional()?;
        if let Some(other) = replaced {
            tx.prepare_cached("DELETE FROM shots WHERE id = ?1")?
                .execute([other])?;
        }
        tx.prepare_cached(
            "UPDATE shots SET path = ?2, format = 'webp', bytes = ?3, hash = ?4 WHERE id = ?1",
        )?
        .execute(params![shot_id, to, bytes, hash])?;
        tx.prepare_cached(
            "UPDATE webp_conversions
             SET stage = 'done', after_bytes = ?2, reason = NULL, retry_at = NULL, updated_at = ?3
             WHERE id = ?1",
        )?
        .execute(params![id, bytes, now_ms])?;
        let shot = tx
            .prepare_cached(&format!("SELECT {SHOT_COLUMNS} FROM shots WHERE id = ?1"))?
            .query_row([shot_id], shot_from_row)
            .optional()?;
        tx.commit()?;
        Ok(FinishedConversion { shot, replaced })
    }

    /// 기록 하나.
    pub fn get_conversion(&self, id: i64) -> Result<Option<Conversion>> {
        let conn = self.conn();
        let row = conn
            .prepare_cached(&format!(
                "SELECT {CONVERSION_COLUMNS} FROM webp_conversions WHERE id = ?1"
            ))?
            .query_row([id], conversion_from_row)
            .optional()?;
        Ok(row)
    }

    /// 끝나지 않은(`converting`/`committed`) 기록. 시작 때 크래시 복구에 씁니다. 오래된 것부터.
    pub fn open_conversions(&self) -> Result<Vec<Conversion>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {CONVERSION_COLUMNS} FROM webp_conversions
             WHERE stage IN ('converting', 'committed')
             ORDER BY id"
        ))?;
        let rows = stmt.query_map([], conversion_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 같은 장(같은 경로·해시)의 `failed` 기록 수. 다시 시도할 간격(백오프)을 정할 때 씁니다.
    pub fn count_failed_conversions(&self, shot: &Shot) -> Result<u32> {
        let path = path_str(&shot.path)?;
        let n: i64 = self
            .conn()
            .prepare_cached(
                "SELECT COUNT(*) FROM webp_conversions
                 WHERE shot_id = ?1 AND source_path = ?2 AND source_hash IS ?3 AND stage = 'failed'",
            )?
            .query_row(params![shot.id, path, shot.hash], |r| r.get(0))?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    /// 지금 변환할 수 있는 장을 오래된 것부터 최대 `limit`개.
    ///
    /// `folders`(지금 감시 중인 폴더 id)에 있는 파일 PNG이고, OCR이 끝났고(완료 또는 실패), `cutoff_ms`(보통 지금 − 1시간) 전에
    /// 만들어졌고 그 뒤로 쓰지(끌기·복사) 않았으며, 막는 기록이 없는 장입니다.
    ///
    /// `include_pending_ocr`는 OCR 기능이 꺼져 있을 때 켭니다. 꺼진 OCR은 대기 장을 영영 끝내지 않으므로
    /// 기다리면 자동 변환이 영원히 돌지 않습니다.
    pub fn webp_candidates(
        &self,
        now_ms: i64,
        cutoff_ms: i64,
        folders: &[i64],
        limit: u32,
        include_pending_ocr: bool,
    ) -> Result<Vec<Shot>> {
        let blocked = blocked_by_journal("?1", false);
        let png = png_file("?4");
        let ocr_filter = ocr_filter(include_pending_ocr);
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {SHOT_COLUMNS} FROM shots
             WHERE {png}{ocr_filter}
               AND created_at <= ?2 AND (used_at IS NULL OR used_at <= ?2)
               AND NOT {blocked}
             ORDER BY created_at ASC, id ASC
             LIMIT ?3"
        ))?;
        let rows = stmt.query_map(
            params![now_ms, cutoff_ms, limit, folder_list(folders)],
            shot_from_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 수동 일괄 변환("이미 있는 PNG 변환…") 대상: 1시간 조건·사용 시각·일시 실패 백오프를 무시하고
    /// 영구 차단(`skipped`/완료/진행 중/한도 초과)이 없는 PNG를 오래된 것부터 가져옵니다.
    pub fn webp_batch_candidates(
        &self,
        folders: &[i64],
        include_pending_ocr: bool,
        limit: u32,
    ) -> Result<Vec<Shot>> {
        let blocked = blocked_by_journal("NULL", true);
        let png = png_file("?2");
        let ocr_filter = ocr_filter(include_pending_ocr);
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {SHOT_COLUMNS} FROM shots
             WHERE {png}{ocr_filter}
               AND NOT {blocked}
             ORDER BY created_at ASC, id ASC
             LIMIT ?1"
        ))?;
        let rows = stmt.query_map(params![limit, folder_list(folders)], shot_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 지금은 후보가 아니지만 시간이 지나면 후보가 되는 가장 이른 시각(unix ms).
    ///
    /// `min_age_ms`가 지나야 하는 장(만든 시각·마지막 사용 시각 기준)과 다시 시도할 시각이 정해진
    /// 기록을 봅니다. OCR이 끝나지 않은 장은 OCR이 끝날 때 깨우므로 세지 않습니다. 없으면 `None`.
    pub fn next_webp_candidate_at(
        &self,
        now_ms: i64,
        min_age_ms: i64,
        folders: &[i64],
        include_pending_ocr: bool,
    ) -> Result<Option<i64>> {
        let blocked = blocked_by_journal("?1", false);
        let png = png_file("?3");
        let ocr_filter = ocr_filter(include_pending_ocr);
        let conn = self.conn();
        let aging: Option<i64> = conn
            .prepare_cached(&format!(
                "SELECT MIN(MAX(created_at, COALESCE(used_at, created_at)) + ?2) FROM shots
                 WHERE {png}{ocr_filter}
                   AND MAX(created_at, COALESCE(used_at, created_at)) + ?2 > ?1
                   AND NOT {blocked}"
            ))?
            .query_row(params![now_ms, min_age_ms, folder_list(folders)], |r| {
                r.get(0)
            })?;
        let retry: Option<i64> = conn
            .prepare_cached(
                "SELECT MIN(retry_at) FROM webp_conversions
                 WHERE stage IN ('failed', 'skipped') AND retry_at > ?1",
            )?
            .query_row([now_ms], |r| r.get(0))?;
        Ok(match (aging, retry) {
            (Some(a), Some(r)) => Some(a.min(r)),
            (a, r) => a.or(r),
        })
    }

    /// 설정 창의 WebP 통계. 대기 수는 `folders`(지금 감시 중인 폴더 id)만 셉니다.
    pub fn webp_stats(&self, folders: &[i64]) -> Result<WebpStats> {
        let blocked = blocked_by_journal("NULL", true);
        let png = png_file("?1");
        let conn = self.conn();
        let (converted, saved): (i64, i64) = conn
            .prepare_cached(
                "SELECT COUNT(*), COALESCE(SUM(MAX(before_bytes - after_bytes, 0)), 0)
                 FROM webp_conversions WHERE stage = 'done'",
            )?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let pending: i64 = conn
            .prepare_cached(&format!(
                "SELECT COUNT(*) FROM shots WHERE {png} AND NOT {blocked}"
            ))?
            .query_row([folder_list(folders)], |r| r.get(0))?;
        let to_u64 = |v: i64| u64::try_from(v).unwrap_or(0);
        Ok(WebpStats {
            converted: to_u64(converted),
            saved_bytes: to_u64(saved),
            pending: to_u64(pending),
        })
    }
}

fn conversion_from_row(row: &Row<'_>) -> rusqlite::Result<Conversion> {
    let stage: String = row.get(5)?;
    let stage = ConversionStage::parse(&stage).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            Type::Text,
            format!("알 수 없는 stage 값: {stage:?}").into(),
        )
    })?;
    Ok(Conversion {
        id: row.get(0)?,
        shot_id: row.get(1)?,
        source_path: PathBuf::from(row.get::<_, String>(2)?),
        target_path: PathBuf::from(row.get::<_, String>(3)?),
        source_hash: row.get(4)?,
        stage,
        reason: row.get(6)?,
        before_bytes: row.get(7)?,
        after_bytes: row.get(8)?,
        retry_at: row.get(9)?,
        started_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}
