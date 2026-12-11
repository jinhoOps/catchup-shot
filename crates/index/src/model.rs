//! DB 행과 대응하는 도메인 타입.

use std::path::PathBuf;

use catchup_core::ShotSource;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use serde::{Deserialize, Serialize};

/// OCR 진행 상태. DB의 `shots.ocr_status` 정수(0..=3)와 1:1로 대응합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum OcrStatus {
    /// 아직 OCR을 돌리지 않음.
    #[default]
    Pending = 0,
    /// OCR 완료(`ocr_text`가 비어 있을 수도 있음).
    Done = 1,
    /// OCR 실패.
    Failed = 2,
    /// OCR 대상이 아니어서 건너뜀.
    Skipped = 3,
}

impl OcrStatus {
    /// DB에 저장하는 정수 값.
    pub const fn as_i64(self) -> i64 {
        self as i64
    }

    /// DB 정수 값을 상태로 바꿉니다. 범위를 벗어나면 `None`.
    pub const fn from_i64(v: i64) -> Option<Self> {
        match v {
            0 => Some(Self::Pending),
            1 => Some(Self::Done),
            2 => Some(Self::Failed),
            3 => Some(Self::Skipped),
            _ => None,
        }
    }
}

impl ToSql for OcrStatus {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_i64()))
    }
}

impl FromSql for OcrStatus {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value {
            // 컬럼이 NULL 허용(DEFAULT 0)이라 NULL은 대기 상태로 봅니다.
            ValueRef::Null => Ok(Self::Pending),
            ValueRef::Integer(v) => Self::from_i64(v).ok_or(FromSqlError::OutOfRange(v)),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// `ShotSource`를 DB 문자열로 바꿉니다. serde 표현(소문자)과 같습니다.
pub(crate) const fn source_to_str(source: ShotSource) -> &'static str {
    match source {
        ShotSource::File => "file",
        ShotSource::Clipboard => "clipboard",
    }
}

/// DB 문자열을 `ShotSource`로 바꿉니다.
pub(crate) fn source_from_str(s: &str) -> Option<ShotSource> {
    match s {
        "file" => Some(ShotSource::File),
        "clipboard" => Some(ShotSource::Clipboard),
        _ => None,
    }
}

/// 새로 색인할 스크린샷. 썸네일·OCR 결과는 나중에 `set_thumb`/`set_ocr`로 채웁니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewShot {
    pub folder_id: Option<i64>,
    pub path: PathBuf,
    pub source: ShotSource,
    /// 생성 시각(unix ms).
    pub created_at: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bytes: Option<u64>,
    /// blake3 해시.
    pub hash: Option<Vec<u8>>,
    /// `"png"`, `"webp"`, `"jpg"` 등.
    pub format: Option<String>,
    /// WebP로 옮기면 잃는 색 정보(ICC 프로필 등)가 있는지. `None`은 확인하지 않음.
    pub color_profile: Option<bool>,
}

impl NewShot {
    /// 필수 필드만 채운 `NewShot`. 나머지는 `None`입니다.
    pub fn new(path: impl Into<PathBuf>, source: ShotSource, created_at: i64) -> Self {
        Self {
            folder_id: None,
            path: path.into(),
            source,
            created_at,
            width: None,
            height: None,
            bytes: None,
            hash: None,
            format: None,
            color_profile: None,
        }
    }
}

/// `shots` 테이블의 한 행.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    pub id: i64,
    pub folder_id: Option<i64>,
    pub path: PathBuf,
    pub source: ShotSource,
    /// 생성 시각(unix ms).
    pub created_at: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bytes: Option<u64>,
    /// blake3 해시.
    pub hash: Option<Vec<u8>>,
    pub format: Option<String>,
    pub thumb_path: Option<PathBuf>,
    pub ocr_status: OcrStatus,
    pub ocr_text: Option<String>,
    /// 마지막으로 사용(복사·붙여넣기 등)한 시각(unix ms).
    pub used_at: Option<i64>,
    /// 갤러리 목록·검색에서 숨겼는지. 원본 파일은 지우지 않습니다.
    pub hidden: bool,
    /// WebP로 옮기면 잃는 색 정보(ICC 프로필 등)가 있는지. `None`은 아직 확인하지 않음.
    pub color_profile: Option<bool>,
}

/// 키셋 페이지네이션 커서. 마지막으로 받은 행의 `(created_at, id)`입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cursor {
    pub created_at: i64,
    pub id: i64,
}

impl From<&Shot> for Cursor {
    fn from(shot: &Shot) -> Self {
        Self {
            created_at: shot.created_at,
            id: shot.id,
        }
    }
}

/// `list_shots` 결과 한 페이지. 다음 페이지가 없으면 `next_cursor`는 `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub items: Vec<Shot>,
    pub next_cursor: Option<Cursor>,
}

/// 설정 창의 OCR 색인 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OcrStats {
    pub total: u64,
    pub done: u64,
    pub pending: u64,
}
