//! SQLite 저장소, 마이그레이션, OCR 텍스트 전문 검색.
//!
//! 검색은 FTS5 `trigram` 토크나이저를 써서 띄어쓰기 없는 한국어도 부분 문자열로 찾습니다.
//! trigram은 3글자 미만을 색인하지 못하므로 1–2글자 질의는 `LIKE`로 대신합니다.

mod model;
mod webp;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use catchup_core::fuzzy::FuzzyQuery;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use rusqlite_migration::{M, Migrations};

pub use model::{Cursor, NewShot, OcrStats, OcrStatus, Page, Shot};
use model::{source_from_str, source_to_str};
pub use webp::{Conversion, ConversionStage, FinishedConversion, WebpStats};

/// 잠긴 DB를 기다리는 최대 시간.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// 이 길이(글자 수) 이상인 질의는 FTS5로, 미만은 `LIKE`로 찾습니다.
const FTS_MIN_CHARS: usize = 3;

/// 띄어 쓴 단어를 따로 찾을 때 볼 단어 수. 더 긴 질의의 나머지 단어는 무시합니다.
const MAX_TERMS: usize = 6;

/// 파일 이름(경로의 마지막 부분). 구분자를 뺀 글자를 오른쪽에서 걷어 내 폴더 부분을 얻고 그만큼 지웁니다.
const FILE_NAME_SQL: &str =
    r"replace(path, rtrim(path, replace(replace(path, '\', ''), '/', '')), '')";

/// 만든 시각의 현지 시간 문자열(예: `2026-12-08 09:30`). 날짜로도 찾을 수 있게 합니다.
const LOCAL_TIME_SQL: &str =
    "strftime('%Y-%m-%d %H:%M', created_at / 1000, 'unixepoch', 'localtime')";

const SHOT_COLUMNS: &str = "id, folder_id, path, source, created_at, width, height, bytes, \
     hash, format, thumb_path, ocr_status, ocr_text, used_at, hidden, color_profile";

/// 이 크레이트의 오류.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("SQLite 오류: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("마이그레이션 실패: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("UTF-8로 표현할 수 없는 경로는 저장할 수 없습니다: {0:?}")]
    NonUtf8Path(PathBuf),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// 스키마 마이그레이션 목록. 순서를 바꾸거나 기존 항목을 고치지 말고 뒤에 추가만 합니다.
fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("migrations/0001_init.sql")),
        M::up(include_str!("migrations/0002_webp_conversions.sql")),
        M::up(include_str!("migrations/0003_hidden_shots.sql")),
        M::up(include_str!("migrations/0004_color_profile.sql")),
    ])
}

/// 스크린샷 색인. 내부에서 연결 하나를 `Mutex`로 감싸므로 `Send + Sync`이고 스레드 간에 공유할 수 있습니다.
#[derive(Debug)]
pub struct Index {
    conn: Mutex<Connection>,
}

impl Index {
    /// 파일 DB를 열고(없으면 만들고) 마이그레이션을 최신으로 올립니다.
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    /// 메모리 DB를 열고 마이그레이션합니다. 테스트용.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // 메모리 DB는 WAL을 지원하지 않아 "memory"가 돌아오지만 오류는 아닙니다.
        let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrations().to_latest(&mut conn)?;
        tracing::debug!(journal_mode = %mode, "index opened");
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// 연결을 잠급니다. 다른 스레드가 패닉해 잠금이 오염돼도 SQLite 상태는 일관되므로 그대로 씁니다.
    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 감시 폴더를 등록하고 id를 돌려줍니다. 이미 있으면 기존 id(`enabled`는 그대로).
    pub fn upsert_folder(&self, path: &Path) -> Result<i64> {
        let path = path_str(path)?;
        let conn = self.conn();
        let id = conn
            .prepare_cached(
                "INSERT INTO folders (path) VALUES (?1)
                 ON CONFLICT(path) DO UPDATE SET path = excluded.path
                 RETURNING id",
            )?
            .query_row([path], |r| r.get(0))?;
        Ok(id)
    }

    /// 스크린샷을 추가합니다. 같은 `path`가 이미 있으면 오류 없이 기존 행을 돌려줍니다.
    pub fn insert_shot(&self, new: &NewShot) -> Result<Shot> {
        let path = path_str(&new.path)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let inserted = tx
            .prepare_cached(
                "INSERT INTO shots
                   (folder_id, path, source, created_at, width, height, bytes, hash, format,
                    color_profile)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(path) DO NOTHING",
            )?
            .execute(params![
                new.folder_id,
                path,
                source_to_str(new.source),
                new.created_at,
                new.width,
                new.height,
                new.bytes,
                new.hash,
                new.format,
                new.color_profile,
            ])?;
        if inserted == 0 {
            tracing::debug!(path, "shot already indexed");
        }
        let shot = tx
            .prepare_cached(&format!("SELECT {SHOT_COLUMNS} FROM shots WHERE path = ?1"))?
            .query_row([path], shot_from_row)?;
        tx.commit()?;
        Ok(shot)
    }

    /// 색 프로필 여부를 기록합니다(이전 버전이 색인해 아직 모르는 행을 채울 때). 행이 있으면 `true`.
    pub fn set_color_profile(&self, id: i64, has_profile: bool) -> Result<bool> {
        let n = self
            .conn()
            .prepare_cached("UPDATE shots SET color_profile = ?2 WHERE id = ?1")?
            .execute(params![id, has_profile])?;
        Ok(n > 0)
    }

    /// 같은 경로에 새 내용이 덮어써졌을 때 이미지 정보와 해시를 갈아 끼우고 OCR을 다시 대기로 돌립니다.
    /// `created_at`, `used_at`, 경로는 그대로 둡니다. 행이 있으면 `true`.
    pub fn replace_content(&self, id: i64, new: &NewShot) -> Result<bool> {
        let n = self
            .conn()
            .prepare_cached(
                "UPDATE shots SET width = ?2, height = ?3, bytes = ?4, hash = ?5, format = ?6,
                    color_profile = ?7, ocr_status = 0, ocr_text = NULL
                 WHERE id = ?1",
            )?
            .execute(params![
                id,
                new.width,
                new.height,
                new.bytes,
                new.hash,
                new.format,
                new.color_profile,
            ])?;
        Ok(n > 0)
    }

    /// id로 스크린샷 하나를 찾습니다.
    pub fn get_shot(&self, id: i64) -> Result<Option<Shot>> {
        let conn = self.conn();
        let shot = conn
            .prepare_cached(&format!("SELECT {SHOT_COLUMNS} FROM shots WHERE id = ?1"))?
            .query_row([id], shot_from_row)
            .optional()?;
        Ok(shot)
    }

    /// 경로로 스크린샷 하나를 찾습니다. 경로는 저장할 때와 같은 형태(정규화된 경로)여야 합니다.
    pub fn find_by_path(&self, path: &Path) -> Result<Option<Shot>> {
        let path = path_str(path)?;
        let conn = self.conn();
        let shot = conn
            .prepare_cached(&format!("SELECT {SHOT_COLUMNS} FROM shots WHERE path = ?1"))?
            .query_row([path], shot_from_row)
            .optional()?;
        Ok(shot)
    }

    /// 경로로 스크린샷을 지웁니다. 지운 행이 있으면 `true`.
    pub fn remove_by_path(&self, path: &Path) -> Result<bool> {
        let path = path_str(path)?;
        let n = self
            .conn()
            .prepare_cached("DELETE FROM shots WHERE path = ?1")?
            .execute([path])?;
        Ok(n > 0)
    }

    /// 파일 이름 변경을 반영합니다. `from`이 색인에 있으면 `true`.
    ///
    /// `to`에 이미 다른 행이 있으면 그 파일은 덮어써진 것이므로 기존 행을 지우고 옮깁니다.
    pub fn rename_path(&self, from: &Path, to: &Path) -> Result<bool> {
        let from = path_str(from)?;
        let to = path_str(to)?;
        let conn = self.conn();
        if from == to {
            let exists = conn
                .prepare_cached("SELECT 1 FROM shots WHERE path = ?1")?
                .exists([from])?;
            return Ok(exists);
        }
        let tx = conn.unchecked_transaction()?;
        let exists = tx
            .prepare_cached("SELECT 1 FROM shots WHERE path = ?1")?
            .exists([from])?;
        if !exists {
            return Ok(false);
        }
        // 대소문자만 바뀐 이름 변경이면 `to`가 NOCASE 비교로 자기 자신과 같으므로 지우지 않습니다.
        let replaced = tx
            .prepare_cached("DELETE FROM shots WHERE path = ?1 AND NOT (path = ?2)")?
            .execute([to, from])?;
        if replaced > 0 {
            tracing::debug!(from, to, "rename replaced an indexed shot");
        }
        tx.prepare_cached("UPDATE shots SET path = ?2 WHERE path = ?1")?
            .execute([from, to])?;
        tx.commit()?;
        Ok(true)
    }

    /// 썸네일 경로를 기록합니다. 행이 있으면 `true`.
    pub fn set_thumb(&self, id: i64, thumb_path: &Path) -> Result<bool> {
        let thumb = path_str(thumb_path)?;
        let n = self
            .conn()
            .prepare_cached("UPDATE shots SET thumb_path = ?2 WHERE id = ?1")?
            .execute(params![id, thumb])?;
        Ok(n > 0)
    }

    /// OCR 상태와 텍스트를 함께 기록합니다. FTS 색인은 트리거가 갱신합니다. 행이 있으면 `true`.
    pub fn set_ocr(&self, id: i64, status: OcrStatus, text: Option<&str>) -> Result<bool> {
        let n = self
            .conn()
            .prepare_cached("UPDATE shots SET ocr_status = ?2, ocr_text = ?3 WHERE id = ?1")?
            .execute(params![id, status, text])?;
        Ok(n > 0)
    }

    /// [`Index::set_ocr`]와 같되, 행의 해시가 `hash`(읽기 시작 시점)와 같을 때만 기록합니다. 읽는 동안 파일이
    /// 덮어써져 해시가 바뀌었으면 옛 내용의 결과이므로 버리고 `false`를 돌려줍니다(행은 대기로 남음).
    /// `hash`가 `None`이면(해시를 모르는 옛 행) 비교하지 않고 기록합니다.
    pub fn set_ocr_if_hash(
        &self,
        id: i64,
        hash: Option<&[u8]>,
        status: OcrStatus,
        text: Option<&str>,
    ) -> Result<bool> {
        let n = self
            .conn()
            .prepare_cached(
                "UPDATE shots SET ocr_status = ?2, ocr_text = ?3
                 WHERE id = ?1 AND (?4 IS NULL OR hash IS ?4)",
            )?
            .execute(params![id, status, text, hash])?;
        Ok(n > 0)
    }

    /// 마지막 사용 시각(unix ms)을 기록합니다. 행이 있으면 `true`.
    pub fn mark_used(&self, id: i64, ts_ms: i64) -> Result<bool> {
        let n = self
            .conn()
            .prepare_cached("UPDATE shots SET used_at = ?2 WHERE id = ?1")?
            .execute([id, ts_ms])?;
        Ok(n > 0)
    }

    /// 목록과 검색에서 숨깁니다(원본 파일은 건드리지 않습니다). 새로 숨긴 행이 있으면 `true`.
    pub fn hide_shot(&self, id: i64) -> Result<bool> {
        let n = self
            .conn()
            .prepare_cached("UPDATE shots SET hidden = 1 WHERE id = ?1 AND hidden = 0")?
            .execute([id])?;
        Ok(n > 0)
    }

    /// OCR 대기 중인 스크린샷을 최신순으로 최대 `limit`개 돌려줍니다.
    pub fn pending_ocr(&self, limit: u32) -> Result<Vec<Shot>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {SHOT_COLUMNS} FROM shots
             WHERE hidden = 0 AND (ocr_status = 0 OR ocr_status IS NULL)
             ORDER BY created_at DESC, id DESC
             LIMIT ?1"
        ))?;
        let rows = stmt.query_map([limit], shot_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// OCR 대기 중인 스크린샷 수. OCR 진행률의 `total`을 셀 때 씁니다.
    pub fn count_pending_ocr(&self) -> Result<u64> {
        let n: i64 = self
            .conn()
            .prepare_cached(
                "SELECT COUNT(*) FROM shots WHERE hidden = 0 AND (ocr_status = 0 OR ocr_status IS NULL)",
            )?
            .query_row([], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// 설정 창의 글자 읽기 통계: 전체, 읽음(`Done`), 대기(`Pending`).
    pub fn ocr_stats(&self) -> Result<OcrStats> {
        let (total, done, pending): (i64, i64, i64) = self
            .conn()
            .prepare_cached(
                "SELECT
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN ocr_status = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN ocr_status = 0 OR ocr_status IS NULL THEN 1 ELSE 0 END), 0)
                 FROM shots
                 WHERE hidden = 0",
            )?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(OcrStats {
            total: u64::try_from(total).unwrap_or(0),
            done: u64::try_from(done).unwrap_or(0),
            pending: u64::try_from(pending).unwrap_or(0),
        })
    }

    /// 최신순 목록 한 페이지. `(created_at, id)` 키셋 페이지네이션이라 `created_at`이 같은 행도
    /// 빠지거나 겹치지 않습니다. 첫 페이지는 `cursor = None`, 다음 페이지는 받은 `next_cursor`를 넘깁니다.
    pub fn list_shots(&self, cursor: Option<Cursor>, limit: u32) -> Result<Page> {
        if limit == 0 {
            return Ok(Page {
                items: Vec::new(),
                next_cursor: None,
            });
        }
        // 한 행 더 읽어 다음 페이지가 있는지 판단합니다.
        let fetch = i64::from(limit) + 1;
        let conn = self.conn();
        let mut items: Vec<Shot> = match cursor {
            None => {
                let mut stmt = conn.prepare_cached(&format!(
                    "SELECT {SHOT_COLUMNS} FROM shots
                     WHERE hidden = 0
                     ORDER BY created_at DESC, id DESC
                     LIMIT ?1"
                ))?;
                stmt.query_map([fetch], shot_from_row)?
                    .collect::<rusqlite::Result<_>>()?
            }
            Some(c) => {
                let mut stmt = conn.prepare_cached(&format!(
                    "SELECT {SHOT_COLUMNS} FROM shots
                     WHERE hidden = 0 AND (created_at < ?1 OR (created_at = ?1 AND id < ?2))
                     ORDER BY created_at DESC, id DESC
                     LIMIT ?3"
                ))?;
                stmt.query_map([c.created_at, c.id, fetch], shot_from_row)?
                    .collect::<rusqlite::Result<_>>()?
            }
        };
        let next_cursor = if items.len() > limit as usize {
            items.truncate(limit as usize);
            items.last().map(Cursor::from)
        } else {
            None
        };
        Ok(Page { items, next_cursor })
    }

    /// OCR 텍스트 검색. 결과에는 중복이 없습니다.
    ///
    /// 앞뒤 공백을 뺀 질의가 3글자 이상이면 FTS5 구문(phrase) 검색으로 관련도(`bm25`)순, 같은 점수끼리는
    /// 최신순입니다(DESIGN.md §6-2). 1–2글자면 `LIKE` 부분 일치로 최신순, 비어 있으면 빈 결과입니다. 질의의 특수문자는 모두 이스케이프하므로 문법 오류가 나지 않습니다.
    ///
    /// 정확한 결과가 `limit`보다 적고 질의에 한글이 3음절 이상이면, OCR이 비슷한 자모를 잘못 읽은 스크린샷을
    /// 근사 검색([`catchup_core::fuzzy`])으로 찾아 뒤에 붙입니다(가까운 순, 같으면 최신순).
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<Shot>> {
        let q = query.trim();
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let mut shots = self.search_exact(q, limit)?;
        let room = (limit as usize).saturating_sub(shots.len());
        if room > 0 {
            let found = self.search_terms(q, &shots, room)?;
            shots.extend(found);
        }
        let room = (limit as usize).saturating_sub(shots.len());
        if room > 0
            && let Some(fuzzy) = FuzzyQuery::new(q)
        {
            let found = self.search_fuzzy(&fuzzy, &shots, room)?;
            shots.extend(found);
        }
        Ok(shots)
    }

    /// 띄어 쓴 단어마다 따로 찾습니다(모든 단어가 있어야 함, 순서·줄 무관). 정확한 결과(`exclude`) 뒤에 최신순으로 붙습니다.
    ///
    /// 3글자 이상인 단어는 OCR 글자뿐 아니라 파일 이름과 만든 날짜(`2026-12-08 09:30`)에서도 찾습니다.
    /// 짧은 단어까지 그러면 거의 모든 스크린샷이 걸리므로(`1`, `png`) OCR 글자에서만 찾습니다.
    fn search_terms(&self, q: &str, exclude: &[Shot], room: usize) -> Result<Vec<Shot>> {
        let terms: Vec<&str> = q.split_whitespace().take(MAX_TERMS).collect();
        let mut conditions = Vec::with_capacity(terms.len());
        let mut patterns = Vec::with_capacity(terms.len());
        for (i, term) in terms.iter().enumerate() {
            let n = i + 1;
            conditions.push(if term.chars().count() >= FTS_MIN_CHARS {
                format!(
                    r"(ocr_text LIKE ?{n} ESCAPE '\' OR {FILE_NAME_SQL} LIKE ?{n} ESCAPE '\' OR {LOCAL_TIME_SQL} LIKE ?{n} ESCAPE '\')"
                )
            } else {
                format!(r"ocr_text LIKE ?{n} ESCAPE '\'")
            });
            patterns.push(like_pattern(term));
        }
        if conditions.is_empty() {
            return Ok(Vec::new());
        }
        let limit_at = terms.len() + 1;
        let sql = format!(
            "SELECT {SHOT_COLUMNS} FROM shots
             WHERE hidden = 0 AND {}
             ORDER BY created_at DESC, id DESC
             LIMIT ?{limit_at}",
            conditions.join(" AND ")
        );
        let exclude: HashSet<i64> = exclude.iter().map(|s| s.id).collect();
        let fetch = i64::try_from(room.saturating_add(exclude.len())).unwrap_or(i64::MAX);
        let mut values: Vec<&dyn rusqlite::ToSql> =
            patterns.iter().map(|p| p as &dyn rusqlite::ToSql).collect();
        values.push(&fetch);
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(values.as_slice(), shot_from_row)?;
        let mut out = Vec::new();
        for shot in rows {
            let shot = shot?;
            if !exclude.contains(&shot.id) {
                out.push(shot);
                if out.len() == room {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn search_exact(&self, q: &str, limit: u32) -> Result<Vec<Shot>> {
        let conn = self.conn();
        let shots = if q.chars().count() >= FTS_MIN_CHARS {
            // bm25()는 작을수록 관련도가 높습니다. 같은 점수면 최신순.
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {SHOT_COLUMNS} FROM shots
                 JOIN (SELECT rowid AS fts_id, bm25(shots_fts) AS fts_rank
                       FROM shots_fts WHERE shots_fts MATCH ?1) ON id = fts_id
                 WHERE hidden = 0
                 ORDER BY fts_rank, created_at DESC, id DESC
                 LIMIT ?2"
            ))?;
            stmt.query_map(params![fts_phrase(q), limit], shot_from_row)?
                .collect::<rusqlite::Result<_>>()?
        } else {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {SHOT_COLUMNS} FROM shots
                 WHERE hidden = 0 AND ocr_text LIKE ?1 ESCAPE '\\'
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?2"
            ))?;
            stmt.query_map(params![like_pattern(q), limit], shot_from_row)?
                .collect::<rusqlite::Result<_>>()?
        };
        Ok(shots)
    }

    /// 숨기지 않은 모든 OCR 텍스트를 훑어 근사 일치를 찾습니다. `exclude`에 있는 행(정확한 결과)은 뺍니다.
    fn search_fuzzy(&self, fuzzy: &FuzzyQuery, exclude: &[Shot], room: usize) -> Result<Vec<Shot>> {
        let exclude: HashSet<i64> = exclude.iter().map(|s| s.id).collect();
        let conn = self.conn();
        let mut hits: Vec<(u32, i64)> = Vec::new();
        {
            // 최신순으로 읽으므로 같은 비용끼리는 안정 정렬로 최신순이 유지됩니다.
            let mut stmt = conn.prepare_cached(
                "SELECT id, ocr_text FROM shots
                 WHERE hidden = 0 AND ocr_text IS NOT NULL AND ocr_text <> ''
                 ORDER BY created_at DESC, id DESC",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                if exclude.contains(&id) {
                    continue;
                }
                let Ok(text) = row.get_ref(1)?.as_str() else {
                    continue;
                };
                if let Some(cost) = fuzzy.best_cost(text) {
                    hits.push((cost, id));
                }
            }
        }
        hits.sort_by_key(|&(cost, _)| cost);
        let mut stmt =
            conn.prepare_cached(&format!("SELECT {SHOT_COLUMNS} FROM shots WHERE id = ?1"))?;
        hits.into_iter()
            .take(room)
            .map(|(_, id)| Ok(stmt.query_row([id], shot_from_row)?))
            .collect()
    }
}

/// 경로를 DB에 저장할 문자열로 바꿉니다.
fn path_str(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::NonUtf8Path(path.to_path_buf()))
}

/// 질의를 FTS5 구문 하나로 감쌉니다. 안쪽 큰따옴표는 두 번 써서 이스케이프합니다.
fn fts_phrase(q: &str) -> String {
    format!("\"{}\"", q.replace('"', "\"\""))
}

/// `LIKE ... ESCAPE '\'`용 부분 일치 패턴. `\`, `%`, `_`를 이스케이프합니다.
fn like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for ch in q.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

fn shot_from_row(row: &Row<'_>) -> rusqlite::Result<Shot> {
    let source: String = row.get(3)?;
    let source = source_from_str(&source).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            Type::Text,
            format!("알 수 없는 source 값: {source:?}").into(),
        )
    })?;
    Ok(Shot {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        path: PathBuf::from(row.get::<_, String>(2)?),
        source,
        created_at: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
        bytes: row.get(7)?,
        hash: row.get(8)?,
        format: row.get(9)?,
        thumb_path: row.get::<_, Option<String>>(10)?.map(PathBuf::from),
        ocr_status: row.get(11)?,
        ocr_text: row.get(12)?,
        used_at: row.get(13)?,
        hidden: row.get::<_, i64>(14)? != 0,
        color_profile: row.get(15)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_valid() {
        assert!(migrations().validate().is_ok());
    }

    #[test]
    fn fts_phrase_doubles_quotes() {
        assert_eq!(fts_phrase("abc"), "\"abc\"");
        assert_eq!(fts_phrase("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("결제"), "%결제%");
        assert_eq!(like_pattern("%_"), "%\\%\\_%");
        assert_eq!(like_pattern("a\\"), "%a\\\\%");
    }

    #[test]
    fn ocr_status_round_trips() {
        for s in [
            OcrStatus::Pending,
            OcrStatus::Done,
            OcrStatus::Failed,
            OcrStatus::Skipped,
        ] {
            assert_eq!(OcrStatus::from_i64(s.as_i64()), Some(s));
        }
        assert_eq!(OcrStatus::from_i64(4), None);
    }

    #[test]
    fn index_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Index>();
    }
}
