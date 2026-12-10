//! 미니 팝업(DESIGN.md §6-3): 새 스크린샷이 들어오면 트레이 바로 위에 최신 한 장을 띄웁니다.
//!
//! - 포커스를 뺏지 않습니다: 처음부터 보이는 상태로 `focused(false)`로 만들어 `SW_SHOWNOACTIVATE`로
//!   뜨게 합니다. 만든 뒤 `show()`를 부르면 창이 활성화되므로 부르지 않습니다.
//! - 이미 떠 있으면 아무것도 하지 않습니다. 팝업 UI가 `shot:new`를 받아 새 항목으로 바꾸고 타이머를
//!   다시 시작합니다(이 함수는 `shot:new`를 보낸 뒤에 불립니다).
//! - 닫기(5초, 드래그 끝, 복사 후, Esc, 포커스를 얻었다가 잃음)는 UI가 판단해서 창을 닫습니다.
//!   닫으면 창이 파괴되어 WebView2가 해제됩니다(숨기지 않음, 메모리 예산).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use catchup_core::ShotDto;
use tauri::{
    AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

/// 팝업 창 라벨. `ui/popup.html`을 엽니다.
pub const POPUP: &str = "popup";

/// 팝업 창을 만드는 스레드가 이미 돌고 있는지. 짧은 사이에 여러 장이 들어와도 창은 한 번만 만듭니다
/// (팝업 UI가 뜰 때 최신 한 장을 직접 불러오고, 그 뒤로는 `shot:new`로 바꿉니다).
static SHOW_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// 별도 스레드에서 바로 [`show`]를 부릅니다. WebView2 창 생성은 수백 ms가 걸리므로 부른 쪽(파이프라인
/// 스레드)은 기다리지 않고 다음 일(썸네일)로 넘어갑니다. 이미 만드는 중이면 아무것도 하지 않습니다.
pub fn show_in_background(app: &AppHandle, shot: &ShotDto) {
    if SHOW_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        tracing::debug!(
            id = shot.id,
            "popup is being created; ui loads the latest shot"
        );
        return;
    }
    let handle = app.clone();
    let queued_shot = shot.clone();
    let spawned = std::thread::Builder::new()
        .name("catchup-popup".into())
        .spawn(move || {
            let started = Instant::now();
            show(&handle, &queued_shot);
            SHOW_IN_FLIGHT.store(false, Ordering::Release);
            tracing::debug!(
                elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "popup show finished"
            );
        });
    if let Err(err) = spawned {
        SHOW_IN_FLIGHT.store(false, Ordering::Release);
        tracing::warn!(%err, "failed to spawn popup thread; showing inline");
        show(app, shot);
    }
}

/// 작은 토마토 접시 팝업 크기(DESIGN.md §6-3).
const COMPACT_WIDTH: f64 = 232.0;
const COMPACT_HEIGHT: f64 = 66.0;
/// 썸네일 미리보기 켜짐 팝업 크기(DESIGN.md §6-3).
const FULL_WIDTH: f64 = 300.0;
const FULL_HEIGHT: f64 = 238.0;
/// 작업 영역 오른쪽 아래에서 띄우는 간격(논리 px).
const MARGIN: f64 = 12.0;

fn size_for(thumbnail: bool) -> (f64, f64) {
    if thumbnail {
        (FULL_WIDTH, FULL_HEIGHT)
    } else {
        (COMPACT_WIDTH, COMPACT_HEIGHT)
    }
}

/// 미니 팝업 설정이나 표시 모드가 바뀌었을 때 떠 있는 팝업을 닫습니다.
pub fn close_if_open(app: &AppHandle) {
    if let Some(popup) = app.get_webview_window(POPUP) {
        let _ = popup.close();
    }
}

/// 새 스크린샷 `shot`을 팝업으로 보여 줍니다. 설정에서 미니 팝업을 껐거나 갤러리가 보이면
/// 아무것도 하지 않습니다.
pub fn show(app: &AppHandle, shot: &ShotDto) {
    if !crate::settings::current(app).mini_popup {
        return;
    }
    let gallery_visible = app
        .get_webview_window(crate::window::GALLERY)
        .is_some_and(|w| w.is_visible().unwrap_or(false));
    if gallery_visible {
        // 갤러리가 이미 새 항목을 보여 줍니다. 떠 있던 팝업도 겹치지 않게 닫습니다.
        if let Some(popup) = app.get_webview_window(POPUP) {
            let _ = popup.close();
        }
        return;
    }
    if app.get_webview_window(POPUP).is_some() {
        tracing::debug!(
            id = shot.id,
            "popup already open; ui switches to the new shot"
        );
        return;
    }
    if let Err(err) = create(app) {
        tracing::error!(%err, "failed to create popup window");
    }
}

fn create(app: &AppHandle) -> tauri::Result<()> {
    let thumbnail = crate::settings::current(app).mini_popup_thumbnail;
    let size = size_for(thumbnail);
    let url = if thumbnail {
        "popup.html?mode=thumbnail"
    } else {
        "popup.html?mode=compact"
    };
    tracing::debug!(thumbnail, "creating popup window");
    let anchor = bottom_right(app, size)?;
    let mut builder = WebviewWindowBuilder::new(app, POPUP, WebviewUrl::App(url.into()))
        .title("Catchup")
        .inner_size(size.0, size.1)
        .decorations(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .shadow(true) // Windows 11에서 둥근 모서리와 그림자
        .focused(false)
        .visible(true);
    if let Some((logical, _)) = anchor {
        builder = builder.position(logical.x, logical.y);
    }
    let win = builder.build()?;
    // 그림자를 켠 프레임 없는 창은 바깥 사각형에 보이지 않는 테두리가 있어(좌우·아래 몇 px),
    // 보이는 부분(클라이언트 영역)이 정확히 여백 12px에 오도록 물리 좌표로 다시 맞춥니다.
    // set_position은 SWP_NOACTIVATE라 포커스를 가져오지 않습니다.
    if let Some((_, client)) = anchor
        && let Err(err) = place_client_at(&win, client)
    {
        tracing::warn!(%err, "failed to position popup window");
    }
    Ok(())
}

/// 클라이언트 영역의 왼쪽 위가 `client`(물리 좌표)에 오도록 창을 옮깁니다.
fn place_client_at(win: &WebviewWindow, client: PhysicalPosition<i32>) -> tauri::Result<()> {
    let inner = win.inner_position()?;
    let outer = win.outer_position()?;
    win.set_position(PhysicalPosition::new(
        client.x - (inner.x - outer.x),
        client.y - (inner.y - outer.y),
    ))
}

/// 주 모니터 작업 영역(작업 표시줄 제외)의 오른쪽 아래에 붙인, 클라이언트 영역 왼쪽 위 좌표.
/// (논리 좌표, 물리 좌표)를 돌려줍니다. 모니터를 못 찾으면 `None`.
fn bottom_right(
    app: &AppHandle,
    win_size: (f64, f64),
) -> tauri::Result<Option<(tauri::LogicalPosition<f64>, PhysicalPosition<i32>)>> {
    let Some(monitor) = app.primary_monitor()? else {
        return Ok(None);
    };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let (x, y) = anchor_in(
        (area.position.x, area.position.y),
        (area.size.width, area.size.height),
        win_size,
        scale,
    );
    let physical = PhysicalPosition::new(x, y);
    Ok(Some((physical.to_logical(scale), physical)))
}

/// 작업 영역(물리 px) 안에서 팝업(논리 크기 × 배율)의 왼쪽 위 물리 좌표.
fn anchor_in(
    origin: (i32, i32),
    area_size: (u32, u32),
    win_size: (f64, f64),
    scale: f64,
) -> (i32, i32) {
    let px = |logical: f64| (logical * scale).round() as i32;
    let right = origin.0 + area_size.0 as i32;
    let bottom = origin.1 + area_size.1 as i32;
    (
        right - px(win_size.0) - px(MARGIN),
        bottom - px(win_size.1) - px(MARGIN),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_above_taskbar_at_100_percent() {
        // 1920×1080, 아래쪽 작업 표시줄 48px
        assert_eq!(
            anchor_in((0, 0), (1920, 1032), (FULL_WIDTH, FULL_HEIGHT), 1.0),
            (1608, 782)
        );
        assert_eq!(
            anchor_in((0, 0), (1920, 1032), (COMPACT_WIDTH, COMPACT_HEIGHT), 1.0),
            (1920 - 232 - 12, 1032 - 66 - 12)
        );
    }

    #[test]
    fn scales_size_and_margin_at_150_percent() {
        // 2880×1620, 작업 표시줄 72px
        let (x, y) = anchor_in((0, 0), (2880, 1548), (FULL_WIDTH, FULL_HEIGHT), 1.5);
        assert_eq!(x, 2880 - 450 - 18);
        assert_eq!(y, 1548 - 357 - 18);
    }

    #[test]
    fn respects_work_area_offset() {
        // 작업 표시줄이 왼쪽/위에 있으면 작업 영역 원점이 0이 아닙니다.
        assert_eq!(
            anchor_in((62, 0), (1858, 1080), (FULL_WIDTH, FULL_HEIGHT), 1.0),
            (1608, 830)
        );
    }
}
