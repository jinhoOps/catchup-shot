//! Catchup 도메인 모델, 이벤트 타입, 설정 구조체.
//!
//! 이 크레이트는 OS 의존성을 두지 않아 어느 플랫폼의 CI에서도 테스트가 돌아갑니다.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const APP_NAME: &str = "Catchup";

/// 스크린샷이 들어온 경로. DB의 `shots.source` 컬럼과 같은 문자열을 씁니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShotSource {
    File,
    Clipboard,
}

/// 사용자 설정. 저장된 JSON에 없는 필드는 기본값으로 채웁니다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 감시할 폴더. 비어 있으면 Known Folder의 Screenshots 폴더를 씁니다.
    pub watch_folders: Vec<PathBuf>,
    /// 갤러리를 여는 전역 단축키.
    pub gallery_hotkey: String,
    /// 숨긴 갤러리 창을 파괴하기까지 기다리는 시간(초).
    pub gallery_idle_destroy_secs: u64,
    /// 무손실 WebP 변환 옵트인.
    pub webp_opt_in: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            watch_folders: Vec::new(),
            gallery_hotkey: "Ctrl+Alt+S".to_owned(),
            gallery_idle_destroy_secs: 300,
            webp_opt_in: false,
        }
    }
}

impl Settings {
    pub fn gallery_idle_destroy(&self) -> Duration {
        Duration::from_secs(self.gallery_idle_destroy_secs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design_doc() {
        let s = Settings::default();
        assert_eq!(s.gallery_hotkey, "Ctrl+Alt+S");
        assert_eq!(s.gallery_idle_destroy(), Duration::from_secs(300));
        assert!(!s.webp_opt_in);
        assert!(s.watch_folders.is_empty());
    }

    #[test]
    fn partial_json_falls_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"webp_opt_in": true}"#).unwrap();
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
}
