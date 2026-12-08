//! IPC 커맨드. 이름과 시그니처는 CLAUDE.md §5 표를 따릅니다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use anyhow::Context;
use catchup_core::{
    OcrLanguageDto, Page, Settings, ShotDto, UpdateInfoDto, WatchFolderDto, WebpStatsDto, events,
    normalize_path, same_path,
};
use catchup_index::{Cursor, Index, Shot};
use catchup_platform_win::drag::DragOutcome;
use tauri::{AppHandle, Emitter, State, WebviewWindow};

use crate::drag_cache::DragCache;
use crate::hotkey::HotkeyManager;
use crate::ocr_languages::{self, InstallOutcome, OcrInstallLock};
use crate::ocr_queue::OcrHandle;
use crate::pipeline::{now_ms, to_dto};
use crate::storage::Storage;
use crate::webp_gate::ConversionGate;
use crate::{settings, storage, tray, updater, window};

/// 한 번에 돌려줄 수 있는 최대 개수.
const MAX_LIMIT: u32 = 200;

/// 검색 결과 카드의 OCR 문구 길이(글자). 카드는 한 줄 말줄임이라 일치 부분을 앞쪽에 둡니다.
const SNIPPET_CHARS: usize = 40;

/// 최신순 목록. `cursor`는 이전 페이지의 `nextCursor`(마지막 항목 id)입니다.
#[tauri::command]
pub async fn list_shots(
    storage: State<'_, Storage>,
    cursor: Option<i64>,
    limit: u32,
) -> Result<Page<ShotDto>, String> {
    list_shots_inner(&storage.index, cursor, limit).map_err(readable)
}

fn list_shots_inner(
    index: &Index,
    cursor: Option<i64>,
    limit: u32,
) -> anyhow::Result<Page<ShotDto>> {
    let cursor = match cursor {
        None => None,
        Some(id) => {
            let shot = index
                .get_shot(id)?
                .ok_or_else(|| anyhow::anyhow!("목록이 바뀌었어요. 처음부터 다시 불러와 주세요"))?;
            Some(Cursor::from(&shot))
        }
    };
    let page = index.list_shots(cursor, limit.clamp(1, MAX_LIMIT))?;
    Ok(Page {
        items: page.items.iter().map(to_dto).collect(),
        next_cursor: page.next_cursor.map(|c| c.id),
    })
}

/// OCR 텍스트 검색(DESIGN.md §6-2). 3글자 이상은 관련도순, 1–2글자는 최신순입니다.
/// 각 결과의 `snippet`에 검색어가 들어 있는 줄을 채웁니다.
#[tauri::command]
pub async fn search(
    storage: State<'_, Storage>,
    query: String,
    limit: u32,
) -> Result<Vec<ShotDto>, String> {
    let index = storage.index.clone();
    tauri::async_runtime::spawn_blocking(move || search_inner(&index, &query, limit))
        .await
        .map_err(|e| readable(anyhow::Error::new(e).context("검색하지 못했어요")))?
        .map_err(readable)
}

fn search_inner(index: &Index, query: &str, limit: u32) -> anyhow::Result<Vec<ShotDto>> {
    let shots = index
        .search(query, limit.clamp(1, MAX_LIMIT))
        .context("검색하지 못했어요")?;
    Ok(shots
        .iter()
        .map(|shot| ShotDto {
            snippet: shot
                .ocr_text
                .as_deref()
                .and_then(|text| catchup_core::snippet(text, query, SNIPPET_CHARS)),
            ..to_dto(shot)
        })
        .collect())
}

/// 카드를 끌기 시작합니다. UI는 마우스 버튼이 눌린 채 포인터가 움직이면 바로 부릅니다.
/// 드래그는 OLE 모달 루프라 메인 스레드에서 돌리고, 이 커맨드는 놓거나 취소될 때까지 기다립니다.
///
/// WebP 스크린샷은 받는 앱(카카오톡, 슬랙 등)이 이미지가 아닌 파일로 보낼 수 있어 PNG 사본을 끕니다
/// ([`DragCache`]). 처음 끌 때 디코딩·인코딩하는 만큼 늦어지고, 다음부터는 사본을 그대로 씁니다.
#[tauri::command]
pub async fn start_drag(
    app: AppHandle,
    window: WebviewWindow,
    storage: State<'_, Storage>,
    id: i64,
) -> Result<(), String> {
    let index = storage.index.clone();
    let shot = original_shot(&index, id).map_err(readable)?;
    let hwnd = window_handle(&window).map_err(readable)?;
    let drag_dir = storage.drag_dir.clone();
    let path = tauri::async_runtime::spawn_blocking(move || drag_path(&drag_dir, &shot))
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(readable)?;

    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(catchup_platform_win::drag::start_file_drag(hwnd, &path));
    })
    .map_err(|e| readable(e.into()))?;
    let outcome = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(e.into()))?;

    if outcome == DragOutcome::Dropped {
        mark_used(&app, &index, id);
    }
    Ok(())
}

/// 원본을 PNG로 클립보드에 넣습니다. 앱마다 읽는 형식이 달라 PNG와 DIB를 함께 올립니다.
#[tauri::command]
pub async fn copy_png(app: AppHandle, storage: State<'_, Storage>, id: i64) -> Result<(), String> {
    let index = storage.index.clone();
    let path = original_path(&index, id).map_err(readable)?;
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        let image = catchup_imaging::clipboard_image(&path).context("이미지를 읽을 수 없어요")?;
        catchup_platform_win::clipboard::set_image(
            &image.png,
            image.width,
            image.height,
            &image.rgba,
        )
        .context("클립보드에 넣을 수 없어요")
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    mark_used(&app, &index, id);
    Ok(())
}

/// 탐색기에서 원본을 선택한 채로 폴더를 엽니다.
#[tauri::command]
pub async fn reveal(app: AppHandle, storage: State<'_, Storage>, id: i64) -> Result<(), String> {
    let index = storage.index.clone();
    let path = original_path(&index, id).map_err(readable)?;
    tauri::async_runtime::spawn_blocking(move || catchup_platform_win::shell::reveal(&path))
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(anyhow::Error::new(e).context("폴더를 열 수 없어요")))?;
    mark_used(&app, &index, id);
    Ok(())
}

/// 원본 파일 경로. 행이 없거나 파일이 지워졌으면 사람이 읽을 수 있는 에러를 냅니다.
fn original_path(index: &Index, id: i64) -> anyhow::Result<PathBuf> {
    Ok(original_shot(index, id)?.path)
}

/// 원본 파일이 있는 스크린샷 행.
fn original_shot(index: &Index, id: i64) -> anyhow::Result<Shot> {
    let shot = index
        .get_shot(id)?
        .ok_or_else(|| anyhow::anyhow!("목록에서 사라진 스크린샷이에요"))?;
    anyhow::ensure!(shot.path.is_file(), "원본을 찾을 수 없어요");
    Ok(shot)
}

/// 끌 파일. WebP면 PNG 사본, 아니면 원본 그대로.
fn drag_path(drag_dir: &Path, shot: &Shot) -> anyhow::Result<PathBuf> {
    let is_webp = shot.format.as_deref() == Some("webp")
        || shot
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("webp"));
    if !is_webp {
        return Ok(shot.path.clone());
    }
    let started = std::time::Instant::now();
    let png = DragCache::new(drag_dir.to_path_buf()).png_for(shot.id, &shot.path)?;
    tracing::debug!(id = shot.id, elapsed = ?started.elapsed(), "drag PNG ready");
    Ok(png)
}

/// 사용 시각을 남기고(새 항목 배지가 사라짐) UI와 트레이에 알립니다. 실패해도 사용자 동작은 성공으로 둡니다.
fn mark_used(app: &AppHandle, index: &Index, id: i64) {
    let result = index
        .mark_used(id, now_ms())
        .and_then(|_| index.get_shot(id));
    match result {
        Ok(Some(shot)) => {
            let _ = app.emit(events::SHOT_UPDATED, to_dto(&shot));
        }
        Ok(None) => {}
        Err(err) => tracing::warn!(%err, "failed to mark shot used"),
    }
    tray::acknowledge(app);
}

#[cfg(windows)]
fn window_handle(window: &WebviewWindow) -> anyhow::Result<isize> {
    Ok(window.hwnd().context("창 핸들을 얻을 수 없어요")?.0 as isize)
}

#[cfg(not(windows))]
fn window_handle(_window: &WebviewWindow) -> anyhow::Result<isize> {
    anyhow::bail!("이 OS에서는 지원하지 않습니다")
}

fn readable(err: anyhow::Error) -> String {
    format!("{err:#}")
}

/// 설정 창의 WebP 통계: 바꾼 장 수, 줄인 바이트, 아직 바꾸지 않은 PNG 장 수.
#[tauri::command]
pub async fn get_webp_stats(
    storage: State<'_, Storage>,
    gate: State<'_, Arc<ConversionGate>>,
) -> Result<WebpStatsDto, String> {
    let stats = storage
        .index
        .webp_stats(&gate.watched_folders())
        .context("WebP 통계를 읽지 못했어요")
        .map_err(readable)?;
    let clamp = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
    Ok(WebpStatsDto {
        converted: clamp(stats.converted),
        saved_bytes: stats.saved_bytes,
        pending: clamp(stats.pending),
    })
}

/// 갤러리 헤더의 설정 버튼.
#[tauri::command]
pub fn open_settings(app: AppHandle) {
    crate::settings_window::open(&app);
}

/// Esc를 누르면 UI가 호출합니다.
#[tauri::command]
pub fn hide_gallery(app: AppHandle) {
    window::hide(&app);
}

/// 지금 실행 중인 Catchup 버전(`0.1.0`).
#[tauri::command]
pub fn get_app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// 서버에 새 버전이 있는지 확인합니다(설정 창의 "업데이트 확인"). 없으면 `None`.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfoDto>, String> {
    updater::check(&app).await.map_err(readable)
}

/// 이미 찾아 둔 새 버전(시작할 때 자동 확인한 결과 등). 네트워크를 쓰지 않습니다.
#[tauri::command]
pub fn get_pending_update(app: AppHandle) -> Option<UpdateInfoDto> {
    updater::pending(&app)
}

/// 새 버전을 내려받아 설치합니다. Windows에서는 설치 프로그램을 띄우고 앱이 끝나므로 성공하면 돌아오지 않습니다.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    updater::install(&app).await.map_err(readable)
}

/// 지금 설정.
#[tauri::command]
pub fn get_settings(app: AppHandle) -> Settings {
    settings::current(&app)
}

/// 설정을 검증·저장하고 바로 반영합니다. 실제로 저장한 값(정규화된 감시 폴더 포함)을 돌려줍니다.
#[tauri::command]
pub async fn set_settings(app: AppHandle, settings: Settings) -> Result<Settings, String> {
    settings::update(&app, settings).map_err(readable)
}

/// 온보딩에서 허용하는 유일한 외부 링크.
pub const ALLOWED_REPO_URL: &str = "https://github.com/jinhoOps/catchup-shot";

fn validate_open_url(url: &str) -> anyhow::Result<&'static str> {
    anyhow::ensure!(url == ALLOWED_REPO_URL, "허용되지 않은 주소예요");
    Ok(ALLOWED_REPO_URL)
}

/// 허용된 프로젝트 저장소 링크만 기본 브라우저로 엽니다.
#[tauri::command]
pub async fn open_url(url: String) -> Result<(), String> {
    let allowed = validate_open_url(&url).map_err(readable)?;
    tauri::async_runtime::spawn_blocking(move || catchup_platform_win::shell::open_url(allowed))
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(anyhow::Error::new(e).context("링크를 열지 못했어요")))
}

/// 설정 창 고급 섹션에 보여 줄 OCR 언어 설치 여부.
#[tauri::command]
pub async fn get_ocr_languages() -> Result<Vec<OcrLanguageDto>, String> {
    tauri::async_runtime::spawn_blocking(ocr_languages::list)
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(readable)
}

/// 부족한 OCR 언어 팩을 관리자 권한으로 설치하고, 성공하면 기존 스크린샷을 다시 읽게 합니다.
/// 사용자가 UAC 창에서 취소하면 오류 없이 돌아옵니다.
#[tauri::command]
pub async fn install_ocr_language(
    ocr: State<'_, OcrHandle>,
    lock: State<'_, OcrInstallLock>,
    tag: String,
) -> Result<(), String> {
    let guard = lock.try_acquire().map_err(readable)?;
    let tag_for_install = tag.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        ocr_languages::install_with(&tag_for_install, catchup_platform_win::shell::run_elevated)
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;

    if outcome == InstallOutcome::Installed {
        let ocr = ocr.inner().clone();
        tauri::async_runtime::spawn_blocking(move || ocr.reload_and_requeue())
            .await
            .map_err(|e| readable(e.into()))?
            .map_err(readable)?;
    }
    Ok(())
}

/// 시작 시(또는 재등록 시) 전역 단축키 등록 오류. 정상이면 `None`.
#[tauri::command]
pub fn get_hotkey_error(hotkey: State<'_, HotkeyManager>) -> Option<String> {
    hotkey.error()
}

/// 설정 창에서 새 단축키를 녹화하는 동안 기존 전역 단축키가 발동하지 않도록 잠시 끕니다.
#[tauri::command]
pub fn set_hotkey_suspended(hotkey: State<'_, HotkeyManager>, suspended: bool) {
    if suspended {
        hotkey.suspend();
    } else {
        hotkey.resume();
    }
}

/// 실제로 감시하는 폴더 목록과 각 폴더의 상태.
#[tauri::command]
pub async fn get_watch_folders(app: AppHandle) -> Result<Vec<WatchFolderDto>, String> {
    let default = storage::default_watch_folder(&app).ok();
    let folders = storage::watch_folders(&app, &settings::current(&app)).map_err(readable)?;
    Ok(folders
        .iter()
        .map(|f| watch_folder_dto(f, default.as_deref()))
        .collect())
}

fn watch_folder_dto(folder: &Path, default: Option<&Path>) -> WatchFolderDto {
    WatchFolderDto {
        path: folder.to_string_lossy().into_owned(),
        is_default: default.is_some_and(|d| same_path(d, folder)),
        // 폴더가 있고 목록을 읽을 수 있어야 감시할 수 있습니다.
        accessible: std::fs::read_dir(folder).is_ok(),
    }
}

/// 폴더 선택 대화 상자를 호출한 창 위에 띄웁니다. 취소하면 `None`.
/// 대화 상자는 COM STA로 초기화한 전용 스레드에서 돌아 메인 스레드를 막지 않습니다.
#[tauri::command]
pub async fn pick_folder(window: WebviewWindow) -> Result<Option<String>, String> {
    let hwnd = window_handle(&window).map_err(readable)?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("catchup-folder-dialog".into())
        .spawn(move || {
            let _ = tx.send(catchup_platform_win::dialog::pick_folder(hwnd));
        })
        .map_err(|e| readable(e.into()))?;
    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(anyhow::Error::new(e).context("폴더 선택 창을 열 수 없어요")))?;
    Ok(picked.map(|p| normalize_path(&p).to_string_lossy().into_owned()))
}

/// 로그인할 때 Catchup을 자동으로 실행하는지.
#[tauri::command]
pub async fn get_launch_at_login() -> Result<bool, String> {
    catchup_platform_win::autostart::is_enabled()
        .map_err(|e| readable(anyhow::Error::new(e).context("자동 실행 설정을 읽을 수 없어요")))
}

/// 로그인할 때 자동 실행을 켜거나 끕니다. 켜면 지금 실행 중인 exe 경로를 등록합니다.
#[tauri::command]
pub async fn set_launch_at_login(on: bool) -> Result<(), String> {
    let result = if on {
        std::env::current_exe()
            .context("실행 파일 위치를 알 수 없어요")
            .and_then(|exe| {
                catchup_platform_win::autostart::enable(&normalize_path(&exe))
                    .context("자동 실행을 켤 수 없어요")
            })
    } else {
        catchup_platform_win::autostart::disable().context("자동 실행을 끌 수 없어요")
    };
    result.map_err(readable)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use catchup_core::ShotSource;
    use catchup_index::NewShot;

    use super::*;

    #[test]
    fn id_cursor_pages_through_everything_once() {
        let index = Index::open_in_memory().unwrap();
        for i in 0..7 {
            // 같은 시각이 섞여 있어도 빠지거나 겹치지 않아야 합니다.
            let new = NewShot::new(
                PathBuf::from(format!("/s/{i}.png")),
                ShotSource::File,
                i / 2,
            );
            index.insert_shot(&new).unwrap();
        }
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let page = list_shots_inner(&index, cursor, 3).unwrap();
            seen.extend(page.items.iter().map(|s| s.id));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        let mut unique = seen.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(seen.len(), 7);
        assert_eq!(unique.len(), 7);
    }

    #[test]
    fn original_path_reports_missing_row_and_missing_file() {
        let index = Index::open_in_memory().unwrap();
        let err = original_path(&index, 7).unwrap_err();
        assert!(err.to_string().contains("사라진"));

        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("gone.png");
        let shot = index
            .insert_shot(&NewShot::new(gone.clone(), ShotSource::File, 1))
            .unwrap();
        let err = original_path(&index, shot.id).unwrap_err();
        assert!(err.to_string().contains("원본을 찾을 수 없어요"));

        std::fs::write(&gone, b"x").unwrap();
        assert_eq!(original_path(&index, shot.id).unwrap(), gone);
    }

    #[test]
    fn watch_folder_dto_marks_default_and_accessibility() {
        let tmp = tempfile::tempdir().unwrap();
        let here = tmp.path().join("Shots");
        std::fs::create_dir_all(&here).unwrap();
        let gone = tmp.path().join("gone");

        let upper = PathBuf::from(here.to_string_lossy().to_uppercase());
        let dto = watch_folder_dto(&here, Some(&upper));
        assert!(dto.is_default);
        assert!(dto.accessible);

        let dto = watch_folder_dto(&gone, Some(&here));
        assert!(!dto.is_default);
        assert!(!dto.accessible);

        assert!(!watch_folder_dto(&here, None).is_default);
    }

    #[test]
    fn search_fills_snippets_and_ranks() {
        let index = Index::open_in_memory().unwrap();
        let add = |name: &str, at: i64, text: &str| {
            let shot = index
                .insert_shot(&NewShot::new(
                    PathBuf::from(format!("/s/{name}")),
                    ShotSource::File,
                    at,
                ))
                .unwrap();
            index
                .set_ocr(shot.id, catchup_index::OcrStatus::Done, Some(text))
                .unwrap();
            shot.id
        };
        let ko = add(
            "ko.png",
            1,
            "주문 내역
결제 완료되었습니다",
        );
        let ja = add("ja.png", 2, "お支払いが完了しました");
        let en = add(
            "en.png",
            3,
            "Payment COMPLETE
Thank you",
        );
        add("none.png", 4, "nothing here");

        let found = search_inner(&index, "결제 완료", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, ko);
        assert_eq!(found[0].snippet.as_deref(), Some("결제 완료되었습니다"));

        let found = search_inner(&index, "完了", 10).unwrap(); // 2글자: LIKE
        assert_eq!(found[0].id, ja);
        assert_eq!(found[0].snippet.as_deref(), Some("お支払いが完了しました"));

        let found = search_inner(&index, "complete", 10).unwrap();
        assert_eq!(found[0].id, en);
        assert_eq!(found[0].snippet.as_deref(), Some("Payment COMPLETE"));
        assert_eq!(found[0].file_name, "en.png");

        assert!(search_inner(&index, "   ", 10).unwrap().is_empty());
        // limit 0은 1로 올립니다.
        assert_eq!(search_inner(&index, "e", 0).unwrap().len(), 1);
    }

    #[test]
    fn vanished_cursor_is_a_readable_error() {
        let index = Index::open_in_memory().unwrap();
        let err = list_shots_inner(&index, Some(42), 10).unwrap_err();
        assert!(err.to_string().contains("처음부터"));
    }

    #[test]
    fn open_url_allows_only_the_project_repo() {
        assert_eq!(
            validate_open_url("https://github.com/jinhoOps/catchup-shot").unwrap(),
            ALLOWED_REPO_URL
        );
        for bad in [
            "",
            "http://github.com/jinhoOps/catchup-shot",
            "https://github.com/jinhoOps/catchup-shot/",
            "https://github.com/jinhoOps/catchup-shot?x=1",
            "https://github.com/other/repo",
            "https://example.com",
            "file:///C:/Windows/System32/calc.exe",
        ] {
            assert!(validate_open_url(bad).is_err(), "{bad:?}");
        }
    }
}
