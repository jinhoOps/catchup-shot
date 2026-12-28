//! 미니 팝업(DESIGN.md §6-3): 새 스크린샷이 들어오면 트레이 바로 위에 최신 한 장을 띄웁니다.
//!
//! - 포커스를 뺏지 않습니다: 처음부터 보이는 상태로 `focused(false)`로 만들어 `SW_SHOWNOACTIVATE`로
//!   뜨게 합니다. 만든 뒤 `show()`를 부르면 창이 활성화되므로 부르지 않습니다.
//! - 이미 떠 있으면 아무것도 하지 않습니다. 팝업 UI가 `shot:new`를 받아 새 항목으로 바꾸고 타이머를
//!   다시 시작합니다(이 함수는 `shot:new`를 보낸 뒤에 불립니다).
//! - 닫기(5초, 드래그 끝, 복사 후, Esc, 포커스를 얻었다가 잃음)는 UI가 판단해서 창을 닫습니다.
//!   닫으면 창이 파괴되어 WebView2가 해제됩니다(숨기지 않음, 메모리 예산).
//! - 업데이트 팝업([`show_update`])도 같은 자리에 같은 방식으로 뜨지만 창은 따로입니다. 새 스크린샷이
//!   들어오면 비켜 주고(닫힘), 업데이트는 트레이 메뉴에 남습니다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use catchup_core::ShotDto;
use catchup_platform_win::toast::ScreenRect;
use tauri::{
    AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

/// 팝업 창 라벨. `ui/popup.html`을 엽니다.
pub const POPUP: &str = "popup";
/// 업데이트 팝업 창 라벨. `ui/popup.html?mode=update`를 엽니다.
pub const UPDATE_POPUP: &str = "update";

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
/// 업데이트 팝업 크기(DESIGN.md §6-3).
const UPDATE_WIDTH: f64 = 360.0;
const UPDATE_HEIGHT: f64 = 66.0;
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
    // 같은 자리에 뜨므로 업데이트 팝업은 비켜 줍니다. 업데이트는 트레이 메뉴에 남아 있습니다.
    if let Some(update) = app.get_webview_window(UPDATE_POPUP) {
        let _ = update.close();
    }
    if let Err(err) = create(app) {
        tracing::error!(%err, "failed to create popup window");
    }
}

/// 새 버전이 준비됐다고 알리는 팝업을 띄웁니다. 사용자가 팝업의 "업데이트"를 눌러야 설치합니다.
/// 이미 떠 있으면 그대로 둡니다. 트레이에서 직접 누른 결과라 미니 팝업 설정과 관계없이 보여 줍니다.
pub fn show_update(app: &AppHandle) {
    if app.get_webview_window(UPDATE_POPUP).is_some() {
        return;
    }
    if let Err(err) = create_update(app) {
        tracing::error!(%err, "failed to create update popup window");
    }
}

fn create_update(app: &AppHandle) -> tauri::Result<()> {
    let area = primary_work_area(app)?;
    // 알림 토스트나 떠 있는 스크린샷 팝업이 있으면 그 위에 놓습니다.
    let taken = app
        .get_webview_window(POPUP)
        .and_then(|win| window_rect(&win))
        .or_else(|| {
            area.and_then(|area| catchup_platform_win::toast::visible_toast(&area.toast_probes()))
        });
    let size = (UPDATE_WIDTH, UPDATE_HEIGHT);
    open_window(
        app,
        UPDATE_POPUP,
        "popup.html?mode=update",
        size,
        area,
        taken,
    )?;
    Ok(())
}

fn window_rect(win: &WebviewWindow) -> Option<ScreenRect> {
    let position = win.outer_position().ok()?;
    let size = win.outer_size().ok()?;
    Some(ScreenRect {
        left: position.x,
        top: position.y,
        right: position.x + size.width as i32,
        bottom: position.y + size.height as i32,
    })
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
    let area = primary_work_area(app)?;
    let toast =
        area.and_then(|area| catchup_platform_win::toast::visible_toast(&area.toast_probes()));
    let win = open_window(app, POPUP, url, size, area, toast)?;
    if let Some(area) = area {
        watch_toast(app, &win, area, size);
    }
    Ok(())
}

/// 포커스를 뺏지 않는 팝업 창을 작업 영역 오른쪽 아래에 만듭니다. `taken`과 겹치면 그 위에 놓습니다.
fn open_window(
    app: &AppHandle,
    label: &str,
    url: &str,
    size: (f64, f64),
    area: Option<WorkArea>,
    taken: Option<ScreenRect>,
) -> tauri::Result<WebviewWindow> {
    let anchor = area.map(|area| {
        let client = area.anchor(size, taken);
        (client.to_logical::<f64>(area.scale), client)
    });
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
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
    Ok(win)
}

/// 팝업이 떠 있는 동안 Windows 알림 토스트가 나타나거나 크기가 바뀌거나 사라지면 팝업 자리를 다시
/// 맞춥니다. 토스트는 일반 TOPMOST보다 높은 z-band라 위로 올라갈 수 없으므로 비켜 섭니다.
/// 이벤트 훅(폴링 없음)은 메시지 루프가 있는 메인 스레드에 걸고, 팝업이 파괴되면 풉니다.
fn watch_toast(app: &AppHandle, win: &WebviewWindow, area: WorkArea, size: (f64, f64)) {
    let handle = app.clone();
    let queued = app.run_on_main_thread(move || {
        // 메인 스레드라 Tauri 창 조회·이동이 바로 처리됩니다.
        let place = std::rc::Rc::new(move |toast| {
            let Some(win) = handle.get_webview_window(POPUP) else {
                return;
            };
            if let Err(err) = place_client_at(&win, area.anchor(size, toast)) {
                tracing::debug!(%err, "failed to move popup around toast");
            }
        });
        let on_change = std::rc::Rc::clone(&place);
        let watching = catchup_platform_win::toast::watch(Box::new(move |toast| on_change(toast)));
        // 창을 만드는 동안(수백 ms) 토스트가 떴으면 그 이벤트는 훅을 걸기 전에 지나갔습니다.
        // 훅을 건 지금 한 번 더 보고 자리를 맞춥니다.
        let toast = catchup_platform_win::toast::visible_toast(&area.toast_probes());
        tracing::debug!(
            watching,
            toast = toast.is_some(),
            "watching notification toasts for popup"
        );
        place(toast);
    });
    if let Err(err) = queued {
        tracing::warn!(%err, "failed to watch notification toasts");
        return;
    }
    let handle = app.clone();
    win.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed)
            && let Err(err) = handle.run_on_main_thread(catchup_platform_win::toast::unwatch)
        {
            tracing::warn!(%err, "failed to stop watching notification toasts");
        }
    });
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

/// 주 모니터 작업 영역(작업 표시줄 제외, 물리 px)과 배율. 알림 토스트도 주 모니터에 뜹니다.
#[derive(Debug, Clone, Copy)]
struct WorkArea {
    origin: (i32, i32),
    size: (u32, u32),
    scale: f64,
}

/// 주 모니터 작업 영역. 모니터를 못 찾으면 `None`.
fn primary_work_area(app: &AppHandle) -> tauri::Result<Option<WorkArea>> {
    Ok(app.primary_monitor()?.map(|monitor| {
        let area = monitor.work_area();
        WorkArea {
            origin: (area.position.x, area.position.y),
            size: (area.size.width, area.size.height),
            scale: monitor.scale_factor(),
        }
    }))
}

impl WorkArea {
    fn px(&self, logical: f64) -> i32 {
        (logical * self.scale).round() as i32
    }

    fn right(&self) -> i32 {
        self.origin.0 + self.size.0 as i32
    }

    fn bottom(&self) -> i32 {
        self.origin.1 + self.size.1 as i32
    }

    /// 알림 토스트 카드가 있을 법한 화면 좌표. 토스트는 작업 영역 오른쪽 아래에 붙어
    /// 뜨므로(약 364 × 115 이상) 오른쪽 아래 안쪽 몇 군데를 찍어 봅니다.
    fn toast_probes(&self) -> [(i32, i32); 2] {
        [
            (self.right() - self.px(100.0), self.bottom() - self.px(40.0)),
            (self.right() - self.px(250.0), self.bottom() - self.px(60.0)),
        ]
    }

    /// 팝업(논리 크기 `win_size`) 클라이언트 영역의 왼쪽 위 물리 좌표.
    ///
    /// 기본은 작업 영역 오른쪽 아래에서 여백 [`MARGIN`]만큼 띄운 자리입니다. 그 자리가 보이는 알림
    /// 토스트 창과 겹치면 오른쪽 여백은 그대로 두고 토스트 창 바로 위로 올립니다(Windows 11 토스트 창은
    /// 카드 둘레에 투명한 여백이 있어 따로 간격을 두지 않습니다). 작업 영역 위로 넘치지는 않습니다.
    fn anchor(&self, win_size: (f64, f64), toast: Option<ScreenRect>) -> PhysicalPosition<i32> {
        let (w, h) = (self.px(win_size.0), self.px(win_size.1));
        let x = self.right() - w - self.px(MARGIN);
        let mut y = self.bottom() - h - self.px(MARGIN);
        if let Some(t) = toast {
            let overlaps = t.left < x + w && t.right > x && t.top < y + h && t.bottom > y;
            if overlaps {
                y = (t.top - h).max(self.origin.1 + self.px(MARGIN));
            }
        }
        PhysicalPosition::new(x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(origin: (i32, i32), size: (u32, u32), scale: f64) -> WorkArea {
        WorkArea {
            origin,
            size,
            scale,
        }
    }

    fn at(a: &WorkArea, size: (f64, f64), toast: Option<ScreenRect>) -> (i32, i32) {
        let p = a.anchor(size, toast);
        (p.x, p.y)
    }

    #[test]
    fn anchors_above_taskbar_at_100_percent() {
        // 1920×1080, 아래쪽 작업 표시줄 48px
        let a = area((0, 0), (1920, 1032), 1.0);
        assert_eq!(at(&a, (FULL_WIDTH, FULL_HEIGHT), None), (1608, 782));
        assert_eq!(
            at(&a, (COMPACT_WIDTH, COMPACT_HEIGHT), None),
            (1920 - 232 - 12, 1032 - 66 - 12)
        );
    }

    #[test]
    fn scales_size_and_margin_at_150_percent() {
        // 2880×1620, 작업 표시줄 72px
        let a = area((0, 0), (2880, 1548), 1.5);
        assert_eq!(
            at(&a, (FULL_WIDTH, FULL_HEIGHT), None),
            (2880 - 450 - 18, 1548 - 357 - 18)
        );
    }

    #[test]
    fn respects_work_area_offset() {
        // 작업 표시줄이 왼쪽/위에 있으면 작업 영역 원점이 0이 아닙니다.
        let a = area((62, 0), (1858, 1080), 1.0);
        assert_eq!(at(&a, (FULL_WIDTH, FULL_HEIGHT), None), (1608, 830));
    }

    /// 실제로 잰 Windows 11 토스트 창(2560×1440, 100%, 작업 표시줄 48px): 2164,1234 – 2560,1392.
    const MEASURED_TOAST: ScreenRect = ScreenRect {
        left: 2164,
        top: 1234,
        right: 2560,
        bottom: 1392,
    };

    #[test]
    fn moves_above_a_visible_toast_keeping_right_margin() {
        let a = area((0, 0), (2560, 1392), 1.0);
        let (x, y) = at(&a, (COMPACT_WIDTH, COMPACT_HEIGHT), Some(MEASURED_TOAST));
        assert_eq!(x, 2560 - 232 - 12);
        assert_eq!(y, 1234 - 66);
        assert!(y + 66 <= MEASURED_TOAST.top, "popup must not overlap toast");
        let (_, y) = at(&a, (FULL_WIDTH, FULL_HEIGHT), Some(MEASURED_TOAST));
        assert_eq!(y, 1234 - 238);
    }

    #[test]
    fn ignores_toast_that_does_not_overlap() {
        let a = area((0, 0), (2560, 1392), 1.0);
        // 다른 모니터나 화면 왼쪽에 있는 창은 무시합니다.
        let away = ScreenRect {
            left: 0,
            top: 1234,
            right: 396,
            bottom: 1392,
        };
        assert_eq!(
            at(&a, (COMPACT_WIDTH, COMPACT_HEIGHT), Some(away)),
            at(&a, (COMPACT_WIDTH, COMPACT_HEIGHT), None)
        );
    }

    #[test]
    fn never_leaves_the_work_area_for_a_tall_toast() {
        let a = area((0, 0), (1920, 1032), 1.0);
        let tall = ScreenRect {
            left: 1500,
            top: 50,
            right: 1920,
            bottom: 1032,
        };
        assert_eq!(at(&a, (FULL_WIDTH, FULL_HEIGHT), Some(tall)).1, 12);
    }

    #[test]
    fn probes_land_inside_the_measured_toast() {
        let a = area((0, 0), (2560, 1392), 1.0);
        for (x, y) in a.toast_probes() {
            assert!((MEASURED_TOAST.left..MEASURED_TOAST.right).contains(&x));
            assert!((MEASURED_TOAST.top..MEASURED_TOAST.bottom).contains(&y));
        }
    }
}
