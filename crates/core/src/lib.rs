//! Catchup 도메인 모델, 이벤트 타입, 설정 구조체.
//!
//! 이 크레이트는 OS 의존성을 두지 않아 어느 플랫폼의 CI에서도 테스트가 돌아갑니다.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

mod date_folder;
pub mod fuzzy;
mod power;
pub use date_folder::{
    DEFAULT_DATE_FOLDER_FORMAT, format_date_subpath, validate_date_folder_format,
};
pub use power::{LOW_BATTERY_PERCENT, PowerOptions, PowerPolicy, PowerStatus};

pub const APP_NAME: &str = "Catchup";

/// 스크린샷이 들어온 경로. DB의 `shots.source` 컬럼과 같은 문자열을 씁니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShotSource {
    File,
    Clipboard,
}

fn default_true() -> bool {
    true
}

fn default_date_folder_format() -> String {
    DEFAULT_DATE_FOLDER_FORMAT.to_owned()
}

/// 사용자 설정. 저장된 JSON에 없는 필드는 기본값으로 채웁니다.
/// IPC와 `settings.json` 모두 camelCase를 씁니다(`ui/src/lib/types.ts`의 `Settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// 감시할 폴더. 비어 있으면 Known Folder의 Screenshots 폴더를 씁니다.
    pub watch_folders: Vec<PathBuf>,
    /// 갤러리를 여는 전역 단축키.
    pub gallery_hotkey: String,
    /// 가장 최근 스크린샷을 현재 창에 붙여넣는 전역 단축키. 비어 있으면 끔.
    pub paste_latest_hotkey: String,
    /// 화면에서 영역을 골라 바로 편집하는 영역 캡처 전역 단축키. 비어 있으면 끔.
    pub capture_hotkey: String,
    /// 숨긴 갤러리 창을 파괴하기까지 기다리는 시간(초).
    pub gallery_idle_destroy_secs: u64,
    /// 무손실 WebP 변환 옵트인.
    pub webp_opt_in: bool,
    /// WebP 스크린샷을 복사하거나 끌어다 놓을 때 임시 PNG로 건네줄지(기본 켜짐).
    #[serde(default = "default_true")]
    pub copy_webp_as_png: bool,
    /// 새 스크린샷이 들어오면 트레이 위에 미니 팝업을 띄웁니다(DESIGN.md §6-3).
    pub mini_popup: bool,
    /// 미니 팝업에 큰 16:10 썸네일 미리보기를 보여 줄지(끄면 작은 토마토 접시 알약).
    pub mini_popup_thumbnail: bool,
    /// 새 스크린샷을 날짜 하위 폴더로 자동 정리할지.
    pub organize_by_date: bool,
    /// 날짜 폴더 정리 서식(예: `yyyy-MM`).
    #[serde(default = "default_date_folder_format")]
    pub date_folder_format: String,
    /// 연결된 폴더의 하위 폴더까지 감시할지(날짜 정리를 켜면 함께 켜집니다).
    pub watch_subfolders: bool,
    /// 스크린샷 속 글자를 읽어 검색할지(기본 켜짐).
    #[serde(default = "default_true")]
    pub ocr_enabled: bool,
    /// 하위 호환용 배터리 절약 플래그. `ocrThrottleOnBattery`·`ocrPauseOnBatterySaver`와 동기화합니다.
    pub battery_saver: bool,
    /// 배터리를 쓸 때 글자 읽기 속도를 늦출지(기본 켜짐).
    #[serde(default = "default_true")]
    pub ocr_throttle_on_battery: bool,
    /// 절전 모드나 배터리 20% 미만일 때 글자 읽기를 멈출지(기본 켜짐).
    #[serde(default = "default_true")]
    pub ocr_pause_on_battery_saver: bool,
    /// 시작할 때 새 버전이 있는지 확인합니다(24시간에 한 번까지). 끄면 설정 창의 "업데이트 확인"으로만 확인합니다.
    pub auto_update_check: bool,
    /// 앱 실행 중 시스템 트레이 아이콘을 표시합니다.
    #[serde(default = "default_true")]
    pub show_tray_icon: bool,
    /// 클립보드에 복사한 이미지를 `사진\Screenshots\Catchup`에 PNG로 저장합니다.
    pub clipboard_capture: bool,
    /// 첫 실행 온보딩을 마쳤는지(또는 닫았는지).
    pub onboarding_done: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            watch_folders: Vec::new(),
            gallery_hotkey: "Alt+Shift+A".to_owned(),
            paste_latest_hotkey: String::new(),
            capture_hotkey: "Alt+Shift+S".to_owned(),
            gallery_idle_destroy_secs: 300,
            webp_opt_in: false,
            copy_webp_as_png: true,
            mini_popup: true,
            mini_popup_thumbnail: false,
            organize_by_date: false,
            date_folder_format: default_date_folder_format(),
            watch_subfolders: false,
            ocr_enabled: true,
            battery_saver: true,
            ocr_throttle_on_battery: true,
            ocr_pause_on_battery_saver: true,
            auto_update_check: true,
            show_tray_icon: true,
            clipboard_capture: false,
            onboarding_done: false,
        }
    }
}

impl Settings {
    pub fn gallery_idle_destroy(&self) -> Duration {
        Duration::from_secs(self.gallery_idle_destroy_secs)
    }
}

/// UI로 보내는 스크린샷 한 장. `ui/src/lib/types.ts`의 `ShotDto`와 모양을 맞춥니다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotDto {
    pub id: i64,
    /// 원본 파일의 절대 경로.
    pub path: String,
    /// 표시용 파일 이름.
    pub file_name: String,
    /// 생성 시각(unix ms).
    pub created_at: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// `"png"`, `"jpg"`, `"webp"`.
    pub format: Option<String>,
    /// 썸네일 절대 경로. 아직 만들지 않았으면 `None`.
    pub thumb_path: Option<String>,
    /// 마지막으로 사용한 시각(unix ms).
    pub used_at: Option<i64>,
    /// 새 항목 배지를 보일지. [`is_new`]로 계산합니다.
    pub is_new: bool,
    /// 검색 결과에서만 채우는, 검색어가 들어 있는 OCR 문구 한 줄(DESIGN.md §6-2). 목록과 이벤트에서는 `None`.
    pub snippet: Option<String>,
    /// WebP로 옮기면 잃는 색 정보(ICC 프로필, HDR 등)가 있는 PNG. 카드에 색 프로필 표시를 답니다.
    pub color_profile: bool,
    /// 내용이 바뀌면 달라지는 값(파일 해시 앞 8바이트, 해시를 모르면 0). 같은 경로를 덮어쓴 뒤
    /// 썸네일 URL에 붙여 WebView 캐시를 피합니다.
    pub content_rev: i64,
}

/// 새 항목으로 보는 기간. 이보다 오래된 스크린샷에는 배지를 달지 않습니다.
pub const NEW_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;

/// 새 항목 배지 판정(DESIGN.md §6-1). 아직 쓰지 않았고 최근 24시간 안에 생긴 스크린샷이면 새 항목입니다.
/// 사용(드래그, 복사, 폴더에서 보기)하면 `used_at`이 채워져 배지가 사라집니다.
pub fn is_new(created_at: i64, used_at: Option<i64>, now_ms: i64) -> bool {
    used_at.is_none() && now_ms.saturating_sub(created_at) < NEW_WINDOW_MS
}

/// 검색 결과 카드에 보여 줄 OCR 문구 한 줄(DESIGN.md §6-2)을 고릅니다.
///
/// `text`에서 `query`를 대소문자 없이 포함하는 첫 줄을 찾고, 일치 부분을 둘러싼 약 `max_chars`글자를
/// 돌려줍니다. 글자(`char`) 단위로 자르므로 UTF-8 코드 포인트가 갈라지지 않고, 잘린 쪽에는 `…`를 붙입니다
/// (`…`는 `max_chars`에 세지 않습니다). 카드는 한 줄 말줄임이라 일치 부분이 앞쪽에 오도록, 남는 글자의
/// 1/3 정도만 앞 문맥으로 씁니다. 질의가 비었거나 어느 줄에도 없으면 `None`입니다.
pub fn snippet(text: &str, query: &str, max_chars: usize) -> Option<String> {
    let needle: Vec<char> = query.trim().chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() || max_chars == 0 {
        return None;
    }
    text.split(['\n', '\r']).find_map(|line| {
        let chars: Vec<char> = line.trim().chars().collect();
        let (start, len) = find_folded(&chars, &needle)?;
        Some(cut_around(&chars, start, len, max_chars))
    })
}

/// 줄 `chars`에서 `start`부터 `len`글자인 일치 부분을 둘러싼 약 `max_chars`글자를 잘라 냅니다.
/// 잘린 쪽에는 `…`를 붙이고, 남는 글자의 1/3 정도만 앞 문맥으로 씁니다([`snippet`]).
pub(crate) fn cut_around(chars: &[char], start: usize, len: usize, max_chars: usize) -> String {
    let room = max_chars.saturating_sub(len);
    let mut from = start.saturating_sub(room / 3);
    let to = (from + max_chars.max(len)).min(chars.len());
    // 줄 끝에 닿았으면 남는 칸만큼 앞 문맥을 더 보여 줍니다.
    from = from.min(to.saturating_sub(max_chars.max(len)));
    let mut out = String::new();
    if from > 0 {
        out.push('…');
    }
    out.extend(&chars[from..to]);
    if to < chars.len() {
        out.push('…');
    }
    out
}

/// `hay`에서 소문자로 바꾼 `needle`과 같은 첫 구간의 (시작, 길이)를 원래 글자 단위로 찾습니다.
/// 소문자로 바꾸면 글자 수가 달라지는 문자(예: `İ`)도 있어 시작점마다 원래 글자를 늘려 가며 비교합니다.
fn find_folded(hay: &[char], needle: &[char]) -> Option<(usize, usize)> {
    (0..hay.len()).find_map(|start| {
        let mut folded = 0;
        for (len, ch) in hay[start..].iter().enumerate() {
            for lower in ch.to_lowercase() {
                if needle.get(folded) != Some(&lower) {
                    return None;
                }
                folded += 1;
            }
            if folded == needle.len() {
                return Some((start, len + 1));
            }
        }
        None
    })
}

/// 설정 창에 보여 줄 감시 폴더 하나(`get_watch_folders`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchFolderDto {
    /// 정규화된 절대 경로.
    pub path: String,
    /// Windows 기본 Screenshots 폴더인지.
    pub is_default: bool,
    /// 폴더가 있고 읽을 수 있는지. 아니면 설정 창에 "접근할 수 없어요"를 보여 줍니다.
    pub accessible: bool,
}

/// 설정 창의 WebP 변환 통계(`get_webp_stats`). `ui/src/lib/types.ts`의 `WebpStats`와 같은 모양입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebpStatsDto {
    /// WebP로 바꾼 장 수.
    pub converted: u32,
    /// 줄인 저장 공간(바이트).
    pub saved_bytes: u64,
    /// 아직 바꾸지 않은 PNG 장 수(조건이 맞으면 바꿀 장).
    pub pending: u32,
}

/// 설정 창의 OCR 색인 통계(`get_ocr_stats`). `ui/src/lib/types.ts`의 `OcrStats`와 같은 모양입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrStatsDto {
    /// 전체 스크린샷 장 수.
    pub total: u32,
    /// 글자 읽기를 끝낸 장 수.
    pub done: u32,
    /// 아직 글자 읽기를 기다리는 장 수.
    pub pending: u32,
}

/// 전역 단축키별 등록 오류(`get_hotkey_errors`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyErrorsDto {
    pub gallery: Option<String>,
    pub paste_latest: Option<String>,
    pub capture: Option<String>,
}

/// Windows 설정 하나의 점검 결과. 못 읽으면 `Unknown`이고 UI는 막지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemCheckState {
    /// 그 Windows 설정이 켜져 있음.
    On,
    /// 그 Windows 설정이 꺼져 있음.
    Off,
    /// 읽지 못했거나 이 OS에서는 점검하지 않음.
    #[default]
    Unknown,
}

/// Windows 시스템 옵션 점검 결과(`get_system_checks`). 각 값은 "그 Windows 설정이 켜져 있는가"입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCheckDto {
    /// "PrtSc 키로 캡처 도구 열기". 켜져 있으면 PrtSc 한 번에 캡처 도구가 뜹니다.
    pub print_screen_snipping: SystemCheckState,
    /// Windows 전역 알림(토스트). 꺼져 있으면 새 스크린샷 알림이 보이지 않습니다.
    pub notifications: SystemCheckState,
}

/// 폴더 루트에 정리되지 않고 남은 스크린샷 수(`get_organize_stats`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeStatsDto {
    pub unorganized: u32,
}

/// 기존 스크린샷 일괄 정리 결과(`organize_existing_shots`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeResultDto {
    pub moved: u32,
    pub failed: u32,
}

/// `webp-batch:progress` 이벤트 페이로드.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebpBatchProgress {
    pub done: u32,
    pub total: u32,
}

/// 기존 PNG 일괄 WebP 변환 결과(`convert_existing_webp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebpBatchResultDto {
    pub converted: u32,
    pub skipped: u32,
    pub failed: u32,
    pub saved_bytes: u64,
}

/// 찾은 새 버전(`check_update`, `update:available`). `ui/src/lib/types.ts`의 `UpdateInfo`와 같은 모양입니다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfoDto {
    /// 새 버전(`"0.2.0"`, 앞의 `v` 없이).
    pub version: String,
    /// 릴리스 노트. 없으면 `None`.
    pub notes: Option<String>,
}

/// 설정 창 고급 섹션의 OCR 언어 상태(`get_ocr_languages`). `ui/src/lib/types.ts`의 `OcrLanguage`와 같은 모양입니다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLanguageDto {
    pub tag: String,
    pub installed: bool,
    /// Windows 표시 언어(주 언어)에 해당하는 언어. 이 팩은 지우지 못합니다.
    pub primary: bool,
}

/// `ocr-install:progress` 이벤트 페이로드(설치·삭제 공용).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrInstallProgress {
    pub tag: String,
    pub percent: Option<u8>,
}

/// `editor:open` 이벤트 페이로드.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorOpenPayload {
    pub id: i64,
}

/// 편집 화면 텍스트 선택 오버레이용 단어 좌표(`recognize_shot_text`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWordDto {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 편집 화면 텍스트 선택 오버레이용 OCR 한 줄(`recognize_shot_text`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLineDto {
    pub text: String,
    pub words: Vec<OcrWordDto>,
}

/// 커서 페이지네이션 결과. `next_cursor`는 다음 요청에 넘길 마지막 항목의 id입니다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<i64>,
}

/// `index:progress` 이벤트 페이로드.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexProgress {
    pub done: u32,
    pub total: u32,
}

/// `shot:removed` 이벤트 페이로드.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotRemoved {
    pub id: i64,
}

/// IPC 이벤트 이름. CLAUDE.md §5 표와 같아야 합니다.
pub mod events {
    pub const SHOT_NEW: &str = "shot:new";
    pub const SHOT_UPDATED: &str = "shot:updated";
    pub const SHOT_REMOVED: &str = "shot:removed";
    pub const INDEX_PROGRESS: &str = "index:progress";
    /// 새 버전을 찾음. payload는 [`super::UpdateInfoDto`].
    pub const UPDATE_AVAILABLE: &str = "update:available";
    /// OCR 언어 팩 설치·삭제 진행률. payload는 [`super::OcrInstallProgress`].
    pub const OCR_INSTALL_PROGRESS: &str = "ocr-install:progress";
    /// 열린 편집기 창에 다른 스크린샷을 불러옴. payload는 [`super::EditorOpenPayload`].
    pub const EDITOR_OPEN: &str = "editor:open";
    /// 기존 PNG 일괄 WebP 변환 진행률. payload는 [`super::WebpBatchProgress`].
    pub const WEBP_BATCH_PROGRESS: &str = "webp-batch:progress";
}

/// 경로를 DB 키로 쓸 수 있게 정규화합니다.
///
/// Windows에서는 `\\?\` 접두어를 떼고, `/`를 `\`로 바꾸고, 드라이브 문자를 대문자로 맞춥니다.
/// 같은 파일이 `c:/a.png`와 `C:\a.png` 두 행으로 들어가는 것을 막기 위해서입니다.
/// 다른 OS에서는 그대로 돌려줍니다.
pub fn normalize_path(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(normalize_windows_str(&path.to_string_lossy()))
    } else {
        path.to_path_buf()
    }
}

/// 경로 비교용 키. [`normalize_path`]로 정규화하고, 끝의 구분자를 떼고, 소문자로 바꿉니다.
///
/// Windows 경로는 대소문자를 가리지 않으므로(CLAUDE.md §4-4) 같은 폴더인지 볼 때 이 키를 비교합니다.
pub fn path_key(path: &Path) -> String {
    let normalized = normalize_path(path);
    let s = normalized.to_string_lossy();
    // `C:\`나 `/` 같은 루트는 구분자를 남깁니다.
    let mut key = s.trim_end_matches(['\\', '/']).to_owned();
    if (key.is_empty() || key.ends_with(':'))
        && let Some(sep) = s[key.len()..].chars().next()
    {
        key.push(sep);
    }
    key.to_lowercase()
}

/// 두 경로가 같은 위치를 가리키는지(대소문자, 끝 구분자 무시). [`path_key`]를 비교합니다.
pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

fn normalize_windows_str(s: &str) -> String {
    let s = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(s).to_owned()
    };
    let mut s = s.replace('/', r"\");
    if s.len() >= 2 && s.as_bytes()[1] == b':' {
        s[..1].make_ascii_uppercase();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dto_uses_camel_case() {
        let page = Page {
            items: vec![ShotDto {
                id: 1,
                path: "C:\\s\\a.png".into(),
                file_name: "a.png".into(),
                created_at: 5,
                width: Some(10),
                height: Some(20),
                format: Some("png".into()),
                thumb_path: None,
                used_at: None,
                is_new: true,
                snippet: None,
                color_profile: true,
                content_rev: 7,
            }],
            next_cursor: Some(1),
        };
        let json = serde_json::to_value(&page).unwrap();
        assert_eq!(json["nextCursor"], 1);
        assert_eq!(json["items"][0]["isNew"], true);
        assert_eq!(json["items"][0]["colorProfile"], true);
        assert_eq!(json["items"][0]["fileName"], "a.png");
        assert_eq!(json["items"][0]["createdAt"], 5);
        assert!(json["items"][0]["thumbPath"].is_null());
    }

    #[test]
    fn webp_stats_dto_uses_camel_case() {
        let json = serde_json::to_value(WebpStatsDto {
            converted: 12,
            saved_bytes: 3_400_000,
            pending: 3,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "converted": 12, "savedBytes": 3_400_000, "pending": 3 })
        );
    }

    #[test]
    fn ocr_stats_dto_uses_camel_case() {
        let json = serde_json::to_value(OcrStatsDto {
            total: 20,
            done: 15,
            pending: 3,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "total": 20, "done": 15, "pending": 3 })
        );
    }

    #[test]
    fn removed_webp_original_policy_in_saved_settings_is_ignored() {
        // 예전에 "바로 삭제"로 저장된 설정도 읽혀야 하고, 다른 값은 그대로 남아야 합니다.
        let old: Settings = serde_json::from_str(
            r#"{"webpOptIn": true, "webpOriginalPolicy": "delete", "miniPopup": false}"#,
        )
        .unwrap();
        assert!(old.webp_opt_in);
        assert!(!old.mini_popup);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("webpOriginalPolicy"));
    }

    #[test]
    fn new_settings_and_dtos_preserve_defaults_and_camel_case() {
        let legacy: Settings = serde_json::from_str(r#"{"webpOptIn": true}"#).unwrap();
        assert!(legacy.webp_opt_in);
        assert_eq!(legacy.paste_latest_hotkey, "");
        assert!(legacy.copy_webp_as_png);
        assert!(!legacy.mini_popup_thumbnail);
        assert!(!legacy.organize_by_date);
        assert_eq!(legacy.date_folder_format, "yyyy-MM");
        assert!(!legacy.watch_subfolders);
        assert!(legacy.ocr_enabled);
        assert!(legacy.ocr_throttle_on_battery);
        assert!(legacy.ocr_pause_on_battery_saver);

        let hk = serde_json::to_value(HotkeyErrorsDto {
            gallery: Some("err".into()),
            paste_latest: None,
            capture: None,
        })
        .unwrap();
        assert_eq!(
            hk,
            serde_json::json!({ "gallery": "err", "pasteLatest": null, "capture": null })
        );

        let sys = serde_json::to_value(SystemCheckDto {
            print_screen_snipping: SystemCheckState::On,
            notifications: SystemCheckState::Unknown,
        })
        .unwrap();
        assert_eq!(
            sys,
            serde_json::json!({ "printScreenSnipping": "on", "notifications": "unknown" })
        );

        let org = serde_json::to_value(OrganizeStatsDto { unorganized: 4 }).unwrap();
        assert_eq!(org, serde_json::json!({ "unorganized": 4 }));

        let res = serde_json::to_value(OrganizeResultDto {
            moved: 3,
            failed: 1,
        })
        .unwrap();
        assert_eq!(res, serde_json::json!({ "moved": 3, "failed": 1 }));

        let prog = serde_json::to_value(WebpBatchProgress { done: 2, total: 5 }).unwrap();
        assert_eq!(prog, serde_json::json!({ "done": 2, "total": 5 }));

        let batch = serde_json::to_value(WebpBatchResultDto {
            converted: 2,
            skipped: 1,
            failed: 0,
            saved_bytes: 1234,
        })
        .unwrap();
        assert_eq!(
            batch,
            serde_json::json!({ "converted": 2, "skipped": 1, "failed": 0, "savedBytes": 1234 })
        );
    }

    #[test]
    fn windows_paths_are_normalized() {
        assert_eq!(
            normalize_windows_str("c:/Users/a/shot.png"),
            r"C:\Users\a\shot.png"
        );
        assert_eq!(normalize_windows_str(r"\\?\D:\x\y.png"), r"D:\x\y.png");
        assert_eq!(
            normalize_windows_str(r"\\?\UNC\srv\share\a.png"),
            r"\\srv\share\a.png"
        );
        assert_eq!(
            normalize_windows_str(r"C:\already\ok.png"),
            r"C:\already\ok.png"
        );
    }

    #[test]
    fn path_keys_ignore_case_and_trailing_separators() {
        assert!(same_path(Path::new("/Shots/A"), Path::new("/shots/a/")));
        assert!(!same_path(Path::new("/shots/a"), Path::new("/shots/ab")));
        if cfg!(windows) {
            assert_eq!(path_key(Path::new("/")), r"\");
            assert!(same_path(
                Path::new(r"c:/Users/A/"),
                Path::new(r"C:\users\a")
            ));
            assert_eq!(path_key(Path::new(r"C:\")), r"c:\");
        } else {
            assert_eq!(path_key(Path::new("/")), "/");
        }
    }

    #[test]
    fn defaults_match_design_doc() {
        let s = Settings::default();
        assert_eq!(s.gallery_hotkey, "Alt+Shift+A");
        assert_eq!(s.capture_hotkey, "Alt+Shift+S");
        assert_eq!(s.gallery_idle_destroy(), Duration::from_secs(300));
        assert!(!s.webp_opt_in);
        assert!(s.watch_folders.is_empty());
        assert!(s.auto_update_check);
        assert!(!s.clipboard_capture);
        assert!(!s.onboarding_done);
    }

    #[test]
    fn clipboard_capture_and_onboarding_done_default_false_for_old_files() {
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert!(!empty.clipboard_capture);
        assert!(!empty.onboarding_done);

        let old: Settings = serde_json::from_str(r#"{"webpOptIn": true}"#).unwrap();
        assert!(!old.clipboard_capture);
        assert!(!old.onboarding_done);

        let set: Settings =
            serde_json::from_str(r#"{"clipboardCapture": true, "onboardingDone": true}"#).unwrap();
        assert!(set.clipboard_capture);
        assert!(set.onboarding_done);
    }

    #[test]
    fn ocr_language_dto_uses_camel_case() {
        let json = serde_json::to_value(OcrLanguageDto {
            tag: "zh-Hans".into(),
            installed: true,
            primary: false,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "tag": "zh-Hans", "installed": true, "primary": false })
        );

        let primary_json = serde_json::to_value(OcrLanguageDto {
            tag: "ko".into(),
            installed: true,
            primary: true,
        })
        .unwrap();
        assert_eq!(
            primary_json,
            serde_json::json!({ "tag": "ko", "installed": true, "primary": true })
        );
    }

    #[test]
    fn auto_update_check_is_camel_case_and_defaults_on_for_old_files() {
        // M6 이전 settings.json에는 이 필드가 없습니다.
        let s: Settings = serde_json::from_str(r#"{"webpOptIn": false}"#).unwrap();
        assert!(s.auto_update_check);
        let s: Settings = serde_json::from_str(r#"{"autoUpdateCheck": false}"#).unwrap();
        assert!(!s.auto_update_check);
    }

    #[test]
    fn update_info_dto_uses_camel_case() {
        let json = serde_json::to_value(UpdateInfoDto {
            version: "0.2.0".into(),
            notes: None,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "version": "0.2.0", "notes": null })
        );
    }

    #[test]
    fn partial_json_falls_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"webpOptIn": true}"#).unwrap();
        assert!(s.webp_opt_in);
        assert_eq!(s.gallery_idle_destroy_secs, 300);
    }

    #[test]
    fn shot_source_uses_db_strings() {
        assert_eq!(
            serde_json::to_string(&ShotSource::Clipboard).unwrap(),
            r#""clipboard""#
        );
        assert_eq!(
            serde_json::from_str::<ShotSource>(r#""file""#).unwrap(),
            ShotSource::File
        );
    }

    #[test]
    fn snippet_picks_the_first_matching_line() {
        let text = "주문 내역\n결제 완료되었습니다\n결제 완료 영수증";
        assert_eq!(
            snippet(text, "결제 완료", 40).as_deref(),
            Some("결제 완료되었습니다")
        );
        assert_eq!(
            snippet(text, "  영수증 ", 40).as_deref(),
            Some("결제 완료 영수증")
        );
        assert_eq!(
            snippet("a\r\nb hit\r\n", "hit", 40).as_deref(),
            Some("b hit")
        );
    }

    #[test]
    fn snippet_cuts_around_the_match_with_ellipses() {
        let line = "가나다라마바사아자차카타파하".repeat(4); // 56글자
        let text = format!("{line}결제완료{line}");
        let s = snippet(&text, "결제완료", 16).unwrap();
        assert!(s.starts_with('…') && s.ends_with('…'));
        let body: String = s.trim_matches('…').to_owned();
        assert_eq!(body.chars().count(), 16);
        // 남는 12칸의 1/3(4글자)이 앞 문맥
        assert_eq!(body.chars().position(|c| c == '결'), Some(4));
    }

    #[test]
    fn snippet_at_line_start_and_end() {
        let text = "Total amount due 42,000 KRW please pay";
        // 줄 맨 앞: 앞 말줄임 없음
        assert_eq!(snippet(text, "total", 10).as_deref(), Some("Total amou…"));
        // 줄 맨 끝: 뒤 말줄임 없이 남는 칸을 앞 문맥으로
        assert_eq!(snippet(text, "pay", 10).as_deref(), Some("…please pay"));
        // 줄이 짧으면 그대로
        assert_eq!(snippet("pay now", "PAY", 40).as_deref(), Some("pay now"));
    }

    #[test]
    fn snippet_ignores_case_and_handles_japanese() {
        assert_eq!(
            snippet("Invoice PAID in full", "paid", 40).as_deref(),
            Some("Invoice PAID in full")
        );
        assert_eq!(
            snippet(
                "お支払いが完了しました。ありがとうございます",
                "完了しました",
                8
            )
            .as_deref(),
            Some("…完了しました。あ…")
        );
        // 소문자로 바꾸면 길어지는 글자도 원래 글자 단위로 자릅니다.
        assert_eq!(
            snippet("x\u{130}y", "i\u{307}", 40).as_deref(),
            Some("x\u{130}y")
        );
    }

    #[test]
    fn snippet_query_longer_than_window_keeps_whole_match() {
        assert_eq!(
            snippet("앞 영수증번호 뒤", "영수증번호", 3).as_deref(),
            Some("…영수증번호…")
        );
    }

    #[test]
    fn snippet_without_match_is_none() {
        assert_eq!(snippet("결제 완료", "배송", 40), None);
        assert_eq!(snippet("결제\n완료", "결제 완료", 40), None); // 줄을 넘는 일치는 없음
        assert_eq!(snippet("abc", "", 40), None);
        assert_eq!(snippet("abc", "   ", 40), None);
        assert_eq!(snippet("", "a", 40), None);
        assert_eq!(snippet("abc", "a", 0), None);
    }

    #[test]
    fn new_badge_needs_unused_and_recent() {
        let now = 10 * NEW_WINDOW_MS;
        assert!(is_new(now - 1_000, None, now));
        assert!(!is_new(now - 1_000, Some(now), now));
        assert!(!is_new(now - NEW_WINDOW_MS, None, now));
        // 시계가 뒤로 가도(미래 시각) 새 항목으로 봅니다.
        assert!(is_new(now + 5_000, None, now));
    }
}
