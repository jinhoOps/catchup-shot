//! 미니 팝업(DESIGN.md §6-3): 새 스크린샷이 들어오면 트레이 바로 위에 최신 한 장을 띄웁니다.
//!
//! TODO(popup worker): 창 생성(포커스를 뺏지 않음), 배치, 8초/드래그/복사 후 닫기, 파괴.

use catchup_core::ShotDto;
use tauri::AppHandle;

/// 팝업 창 라벨. `ui/popup.html`을 엽니다.
#[allow(dead_code, reason = "popup worker가 씁니다")]
pub const POPUP: &str = "popup";

/// 새 스크린샷 `shot`을 팝업으로 보여 줍니다. 설정에서 미니 팝업을 껐으면 아무것도 하지 않습니다.
pub fn show(app: &AppHandle, shot: &ShotDto) {
    if !crate::settings::current(app).mini_popup {
        return;
    }
    let _ = shot;
}
