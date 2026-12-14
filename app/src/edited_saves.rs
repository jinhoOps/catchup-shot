//! 편집 창이 방금 저장한 파일 기록. 감시 폴더(`Catchup`)에 저장되므로 파이프라인이 새 스크린샷으로
//! 받아 색인하지만, 사용자가 직접 저장한 파일이라 트레이 깜빡임·미니 팝업으로 다시 알리지는 않습니다.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use catchup_core::normalize_path;

/// 저장 기록을 들고 있는 시간. 파이프라인은 보통 1초 안에 받지만, 바쁘거나 멈춰 있어도 넉넉히 둡니다.
const KEEP: Duration = Duration::from_secs(60);

/// `app.manage()`로 등록하는 편집 저장 기록.
#[derive(Default)]
pub struct EditedSaves {
    watch_suppressed: Mutex<Vec<(PathBuf, Instant)>>,
    reveal_allowed: Mutex<Vec<PathBuf>>,
}

impl EditedSaves {
    /// 편집 창이 `path`에 저장했습니다.
    pub fn record(&self, path: &Path) {
        self.record_at(path, Instant::now());
    }

    /// `path`가 방금 편집 창이 저장한 파일이면 기록을 지우고 `true`. 한 번만 `true`입니다.
    pub fn take(&self, path: &Path) -> bool {
        self.take_at(path, Instant::now())
    }

    /// 이 세션에서 편집 창이 저장한 경로로 등록해 `reveal_edited_path`가 열 수 있게 합니다.
    pub fn allow_reveal(&self, path: &Path) {
        let normalized = normalize_path(path);
        let mut list = self
            .reveal_allowed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !list.iter().any(|p| same_path(p, &normalized)) {
            list.push(normalized);
        }
    }

    /// `path`가 이번 세션에 편집 창으로 저장된 경로인지 확인합니다.
    pub fn is_reveal_allowed(&self, path: &Path) -> bool {
        let normalized = normalize_path(path);
        let list = self
            .reveal_allowed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        list.iter().any(|p| same_path(p, &normalized))
    }

    fn record_at(&self, path: &Path, now: Instant) {
        let mut saves = self
            .watch_suppressed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        saves.retain(|(_, at)| now.saturating_duration_since(*at) <= KEEP);
        saves.push((normalize_path(path), now));
    }

    fn take_at(&self, path: &Path, now: Instant) -> bool {
        let wanted = normalize_path(path);
        let mut saves = self
            .watch_suppressed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        saves.retain(|(_, at)| now.saturating_duration_since(*at) <= KEEP);
        let found = saves
            .iter()
            .position(|(saved, _)| same_path(saved, &wanted));
        found.map(|i| saves.swap_remove(i)).is_some()
    }
}

/// Windows 경로는 대소문자를 가리지 않습니다(CLAUDE.md §4-4).
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .to_lowercase()
        .eq(&b.to_string_lossy().to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abs(name: &str) -> PathBuf {
        std::env::temp_dir().join("Catchup").join(name)
    }

    #[test]
    fn takes_a_recorded_save_once() {
        let saves = EditedSaves::default();
        let path = abs("Edited 2026-12-10 120000.png");
        saves.record(&path);
        assert!(!saves.take(&abs("other.png")));
        assert!(saves.take(&path));
        assert!(!saves.take(&path), "second take must miss");
    }

    #[test]
    fn matches_paths_case_insensitively() {
        let saves = EditedSaves::default();
        saves.record(&abs("Edited A.png"));
        assert!(saves.take(&abs("edited a.PNG")));
    }

    #[test]
    fn forgets_old_saves() {
        let saves = EditedSaves::default();
        let path = abs("Edited B.png");
        let then = Instant::now();
        saves.record_at(&path, then);
        assert!(!saves.take_at(&path, then + KEEP + Duration::from_secs(1)));
    }

    #[test]
    fn allows_reveal_only_for_recorded_paths() {
        let saves = EditedSaves::default();
        let saved = abs("Custom Export.png");
        assert!(!saves.is_reveal_allowed(&saved));

        saves.allow_reveal(&saved);
        assert!(saves.is_reveal_allowed(&saved));
        assert!(saves.is_reveal_allowed(&abs("custom export.PNG")));
        assert!(!saves.is_reveal_allowed(&abs("Unrelated.png")));
    }
}
