//! IPC 커맨드. 이름과 시그니처는 CLAUDE.md §5 표를 따릅니다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use anyhow::Context;
use catchup_core::{
    HotkeyErrorsDto, IndexProgress, OcrInstallProgress, OcrLanguageDto, OcrLineDto, OcrStatsDto,
    OcrWordDto, OrganizeResultDto, OrganizeStatsDto, Page, Settings, ShotDto, ShotRemoved,
    SystemCheckDto, UpdateInfoDto, WatchFolderDto, WebpBatchResultDto, WebpStatsDto, events,
    normalize_path, same_path,
};
use catchup_index::{ConversionStage, Cursor, Index, Shot};
use catchup_platform_win::drag::DragOutcome;
use catchup_platform_win::drag_cover::DragCover;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

use crate::capture_window::PendingFrame;
use crate::drag_cache::DragCache;
use crate::edited_saves::EditedSaves;
use crate::hotkey::HotkeyManager;
use crate::ocr_languages::{self, OcrInstallLock, PackAction, PackOutcome};
use crate::ocr_queue::OcrHandle;
use crate::pipeline::{PipelineHandle, now_ms, to_dto};
use crate::storage::Storage;
use crate::webp_gate::ConversionGate;
use crate::webp_queue::WebpHandle;
use crate::{
    capture_window, clipboard_capture, organizer, settings, storage, tray, updater, window,
};

/// 편집기에서 IPC로 넘기는 PNG의 최대 크기(64 MiB).
const MAX_EDITED_PNG_BYTES: usize = 64 * 1024 * 1024;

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
        .map(|shot| {
            let dto = to_dto(shot);
            ShotDto {
                snippet: result_snippet(shot.ocr_text.as_deref(), &dto.file_name, query),
                ..dto
            }
        })
        .collect())
}

/// 검색 결과 카드의 일치 문구. 이어진 문구 → 단어 하나(긴 단어부터) → 근사 일치 → 파일 이름 순으로 고릅니다.
fn result_snippet(text: Option<&str>, file_name: &str, query: &str) -> Option<String> {
    let mut words: Vec<&str> = query.split_whitespace().collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    text.and_then(|text| {
        catchup_core::snippet(text, query, SNIPPET_CHARS)
            .or_else(|| {
                words
                    .iter()
                    .find_map(|w| catchup_core::snippet(text, w, SNIPPET_CHARS))
            })
            // 근사 검색으로 찾은 결과는 OCR이 읽은 그대로(예: "무랑공서")를 보여 줍니다.
            .or_else(|| catchup_core::fuzzy::fuzzy_snippet(text, query, SNIPPET_CHARS))
    })
    .or_else(|| {
        // 파일 이름으로만 찾은 결과는 이름을 보여 줍니다.
        let lower = file_name.to_lowercase();
        words
            .iter()
            .any(|w| lower.contains(&w.to_lowercase()))
            .then(|| file_name.to_owned())
    })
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
    let drag_dir = storage.drag_dir.clone();
    let copy_webp_as_png = settings::current(&app).copy_webp_as_png;
    let path =
        tauri::async_runtime::spawn_blocking(move || drag_path(&drag_dir, &shot, copy_webp_as_png))
            .await
            .map_err(|e| readable(e.into()))?
            .map_err(readable)?;

    let outcome = drag_files(&app, &window, vec![path])
        .await
        .map_err(readable)?;
    if outcome == DragOutcome::Dropped {
        mark_used(&app, &index, id);
    }
    Ok(())
}

/// 갤러리에서 여러 장을 고른 채 끌 때. 고른 순서대로 한 번에 끌고, 놓으면 모두 사용한 것으로 남깁니다.
/// 파일마다의 규칙(WebP면 PNG 사본)은 [`start_drag`]와 같습니다.
#[tauri::command]
pub async fn start_drag_many(
    app: AppHandle,
    window: WebviewWindow,
    storage: State<'_, Storage>,
    ids: Vec<i64>,
) -> Result<(), String> {
    let index = storage.index.clone();
    let files = shot_files(&app, &storage, ids).await?;
    let paths = files.iter().map(|(_, path)| path.clone()).collect();

    let outcome = drag_files(&app, &window, paths).await.map_err(readable)?;
    if outcome == DragOutcome::Dropped {
        for (id, _) in &files {
            mark_used(&app, &index, *id);
        }
    }
    Ok(())
}

/// 메인 스레드에서 파일을 끌고, 놓거나 취소할 때까지 기다립니다. 갤러리는 화면을 넓게 가리므로 끄는
/// 동안 감추고, 놓은 앱이 앞으로 나왔으면 다시 보이지 않고 그대로 닫습니다.
async fn drag_files(
    app: &AppHandle,
    window: &WebviewWindow,
    paths: Vec<PathBuf>,
) -> anyhow::Result<DragOutcome> {
    let hwnd = window_handle(window)?;
    let from_gallery = window.label() == window::GALLERY;
    let handle = app.clone();
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let cover = from_gallery.then(|| DragCover::start(hwnd));
        let result = catchup_platform_win::drag::start_files_drag(hwnd, &refs);
        if cover.as_ref().is_some_and(|cover| !cover.is_foreground()) {
            window::hide(&handle);
        }
        drop(cover);
        let _ = tx.send(result);
    })?;
    Ok(tauri::async_runtime::spawn_blocking(move || rx.recv()).await???)
}

/// 여러 장을 파일(`CF_HDROP`)로 클립보드에 넣습니다. 끌 때와 같은 파일을 올립니다(WebP면 PNG 사본).
#[tauri::command]
pub async fn copy_shot_files(
    app: AppHandle,
    storage: State<'_, Storage>,
    ids: Vec<i64>,
) -> Result<(), String> {
    let index = storage.index.clone();
    let files = shot_files(&app, &storage, ids).await?;
    let paths = clipboard_paths(&app, &storage, &files).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        catchup_platform_win::clipboard::set_file_drops(&refs).context("클립보드에 넣을 수 없어요")
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    for (id, _) in &files {
        mark_used(&app, &index, *id);
    }
    Ok(())
}

/// 여러 장을 끌거나 복사할 파일 목록. 사라진 스크린샷이 하나라도 있으면 에러입니다.
async fn shot_files(
    app: &AppHandle,
    storage: &Storage,
    ids: Vec<i64>,
) -> Result<Vec<(i64, PathBuf)>, String> {
    if ids.is_empty() {
        return Err("고른 스크린샷이 없어요".into());
    }
    if ids.len() > MAX_LIMIT as usize {
        return Err(format!("한 번에 {MAX_LIMIT}장까지만 보낼 수 있어요"));
    }
    let index = storage.index.clone();
    let drag_dir = storage.drag_dir.clone();
    let copy_webp_as_png = settings::current(app).copy_webp_as_png;
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Vec<(i64, PathBuf)>> {
        let mut seen = std::collections::HashSet::new();
        ids.into_iter()
            .filter(|id| seen.insert(*id))
            .map(|id| {
                let shot = original_shot(&index, id)?;
                Ok((id, drag_path(&drag_dir, &shot, copy_webp_as_png)?))
            })
            .collect()
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)
}

/// 클립보드(`CF_HDROP`)에 올릴 경로. WebP 자동 변환이 켜져 있으면 PNG 원본은 한 시간 뒤 휴지통으로 가
/// 붙여넣을 때 경로가 사라지므로, 앱 데이터 폴더의 사본을 올립니다([`DragCache::clipboard_copies`]).
/// 변환 대상이 아니거나 변환이 꺼져 있으면 원본 경로 그대로입니다.
async fn clipboard_paths(
    app: &AppHandle,
    storage: &Storage,
    files: &[(i64, PathBuf)],
) -> Result<Vec<PathBuf>, String> {
    let is_png = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if !settings::current(app).webp_opt_in || !files.iter().any(|(_, p)| is_png(p)) {
        return Ok(files.iter().map(|(_, p)| p.clone()).collect());
    }
    let files = files.to_vec();
    let cache = DragCache::new(storage.drag_dir.clone());
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Vec<PathBuf>> {
        // PNG만 사본으로 바꾸고 나머지(이미 WebP·PNG 사본 등)는 그대로 둡니다.
        let png: Vec<(i64, PathBuf)> = files.iter().filter(|(_, p)| is_png(p)).cloned().collect();
        let mut copies = cache.clipboard_copies(&png)?.into_iter();
        Ok(files
            .into_iter()
            .map(|(_, p)| {
                if is_png(&p) {
                    copies.next().unwrap_or(p)
                } else {
                    p
                }
            })
            .collect())
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)
}

/// 원본을 클립보드에 넣습니다. WebP는 설정(`copy_webp_as_png`)에 따라 PNG 변환 또는 파일 드롭으로 올립니다.
#[tauri::command]
pub async fn copy_png(app: AppHandle, storage: State<'_, Storage>, id: i64) -> Result<(), String> {
    let index = storage.index.clone();
    let shot = original_shot(&index, id).map_err(readable)?;
    let is_webp = is_webp_shot(&shot);
    let path = shot.path;
    let copy_webp_as_png = settings::current(&app).copy_webp_as_png;
    tauri::async_runtime::spawn_blocking(move || {
        copy_shot_to_clipboard(&path, is_webp, copy_webp_as_png)
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    mark_used(&app, &index, id);
    Ok(())
}

/// 원본 파일(`CF_HDROP`)을 그대로 클립보드에 넣습니다.
#[tauri::command]
pub async fn copy_original(
    app: AppHandle,
    storage: State<'_, Storage>,
    id: i64,
) -> Result<(), String> {
    let index = storage.index.clone();
    let path = original_path(&index, id).map_err(readable)?;
    let path = clipboard_paths(&app, &storage, &[(id, path)])
        .await?
        .remove(0);
    tauri::async_runtime::spawn_blocking(move || {
        catchup_platform_win::clipboard::set_file_drop(&path).context("클립보드에 넣을 수 없어요")
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    mark_used(&app, &index, id);
    Ok(())
}

/// 선택한 OCR 글자 등 유니코드 텍스트를 클립보드에 넣습니다.
#[tauri::command]
pub async fn copy_text(text: String) -> Result<(), String> {
    if text.is_empty() {
        return Err("복사할 글자가 없어요".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        catchup_platform_win::clipboard::set_text(&text).context("클립보드에 넣을 수 없어요")
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    Ok(())
}

/// 스크린샷의 글자 전체를 편집 창에 보이는 그대로 클립보드에 넣습니다.
///
/// 색인 글자(`ocr_text`)는 검색이 잘 되도록 언어 엔진마다 그림 전체를 읽은 결과를 모두 합친 것이라,
/// 한국어 줄을 일본어·중국어 엔진이 잘못 읽은 줄까지 들어 있습니다. 그래서 편집 창과 같이 다시 읽고
/// 같은 자리를 겹쳐 읽은 줄은 하나만 남깁니다.
#[tauri::command]
pub async fn copy_shot_text(storage: State<'_, Storage>, id: i64) -> Result<(), String> {
    let lines = read_layout(&storage, id).await?;
    let text = layout_text(&lines);
    if text.is_empty() {
        return Err("이 스크린샷에서 읽은 글자가 없어요".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        catchup_platform_win::clipboard::set_text(&text).context("클립보드에 넣을 수 없어요")
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)
}

/// 편집 창의 "전체 복사"와 같은 모양: 읽기 순서대로 한 줄씩, 빈 줄은 뺍니다.
fn layout_text(lines: &[catchup_ocr::OcrLine]) -> String {
    lines
        .iter()
        .map(|line| line.text.trim())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 전역 단축키로 가장 최근 스크린샷을 클립보드에 넣고 현재 활성 창에 `Ctrl+V`를 보냅니다.
pub fn paste_latest_shot(app: &AppHandle) {
    let storage = app.state::<Storage>();
    let page = match storage.index.list_shots(None, 1) {
        Ok(page) => page,
        Err(err) => {
            tracing::warn!(%err, "paste_latest_shot: cannot list latest shot");
            return;
        }
    };
    let Some(shot) = page.items.into_iter().next() else {
        tracing::debug!("paste_latest_shot: no screenshot to paste");
        return;
    };
    if !shot.path.is_file() {
        tracing::debug!(id = shot.id, "paste_latest_shot: original file missing");
        return;
    }
    let copy_webp_as_png = settings::current(app).copy_webp_as_png;
    let is_webp = is_webp_shot(&shot);
    if let Err(err) = copy_shot_to_clipboard(&shot.path, is_webp, copy_webp_as_png) {
        tracing::warn!(id = shot.id, %err, "paste_latest_shot: clipboard failed");
        return;
    }
    if let Err(err) = catchup_platform_win::keyboard::paste_shortcut() {
        tracing::warn!(id = shot.id, %err, "paste_latest_shot: SendInput failed");
        return;
    }
    mark_used(app, &storage.index, shot.id);
}

fn copy_shot_to_clipboard(
    path: &Path,
    is_webp: bool,
    copy_webp_as_png: bool,
) -> anyhow::Result<()> {
    if is_webp && !copy_webp_as_png {
        catchup_platform_win::clipboard::set_file_drop(path)
            .context("클립보드에 넣을 수 없어요")?;
        return Ok(());
    }
    let image = catchup_imaging::clipboard_image(path).context("이미지를 읽을 수 없어요")?;
    catchup_platform_win::clipboard::set_image(&image.png, image.width, image.height, &image.rgba)
        .context("클립보드에 넣을 수 없어요")?;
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

/// 고른 스크린샷의 원본을 휴지통으로 보내고 목록에서 뺍니다(바로 지우지 않으므로 휴지통에서 되살릴 수 있음).
/// 하나라도 못 보냈으면 나머지는 처리하고 몇 장이 남았는지 에러로 알립니다.
#[tauri::command]
pub async fn trash_shots(
    app: AppHandle,
    storage: State<'_, Storage>,
    gate: State<'_, Arc<ConversionGate>>,
    ids: Vec<i64>,
) -> Result<(), String> {
    if ids.is_empty() {
        return Err("고른 스크린샷이 없어요".into());
    }
    if ids.len() > MAX_LIMIT as usize {
        return Err(format!("한 번에 {MAX_LIMIT}장까지만 옮길 수 있어요"));
    }
    let index = storage.index.clone();
    let gate = Arc::clone(&gate);
    let failed = tauri::async_runtime::spawn_blocking(move || {
        trash_shots_with(
            &index,
            &gate,
            &ids,
            |path| trash::delete(path).map_err(anyhow::Error::new),
            |id| {
                let _ = app.emit(events::SHOT_REMOVED, ShotRemoved { id });
            },
        )
    })
    .await
    .map_err(|e| readable(e.into()))?;
    match failed {
        0 => Ok(()),
        n => Err(format!(
            "{n}장은 휴지통으로 옮기지 못했어요. 다른 프로그램이 쓰고 있거나 WebP로 바꾸는 중일 수 있어요"
        )),
    }
}

/// [`trash_shots`]의 본체. 휴지통으로 보낸 장은 색인 행과 썸네일을 지우고 `removed`로 알립니다.
/// WebP 변환이 잡고 있는 파일과 휴지통이 거절한 파일은 건드리지 않고 남깁니다. 못 옮긴 장 수를 돌려줍니다.
fn trash_shots_with(
    index: &Index,
    gate: &ConversionGate,
    ids: &[i64],
    trash: impl Fn(&Path) -> anyhow::Result<()>,
    removed: impl Fn(i64),
) -> usize {
    let mut failed = 0;
    let mut seen = std::collections::HashSet::new();
    for &id in ids.iter().filter(|id| seen.insert(**id)) {
        let shot = match index.get_shot(id) {
            Ok(Some(shot)) => shot,
            Ok(None) => continue,
            Err(err) => {
                tracing::warn!(id, %err, "cannot read shot to trash");
                failed += 1;
                continue;
            }
        };
        if gate.is_held(&shot.path) {
            failed += 1;
            continue;
        }
        // 이미 사라진 파일이면 휴지통은 건너뛰고 남은 행만 정리합니다.
        if shot.path.exists()
            && let Err(err) = trash(&shot.path)
        {
            tracing::warn!(id, %err, "cannot move shot to the recycle bin");
            failed += 1;
            continue;
        }
        if let Err(err) = index.remove_by_path(&shot.path) {
            tracing::warn!(id, %err, "trashed shot but cannot remove its row");
        }
        if let Some(thumb) = &shot.thumb_path {
            let _ = std::fs::remove_file(thumb); // 앱 캐시라 지워도 됩니다(원본 아님).
        }
        removed(id);
    }
    failed
}

/// 편집·복사에 쓸 수 있는 원본 이미지 경로. 행이 없거나 파일이 사라졌으면 사람이 읽을 수 있는 에러를 냅니다.
fn original_path(index: &Index, id: i64) -> anyhow::Result<PathBuf> {
    Ok(original_shot(index, id)?.path)
}

/// 원본 파일이 있거나 WebP 변환이 확정된 스크린샷 행.
fn original_shot(index: &Index, id: i64) -> anyhow::Result<Shot> {
    let mut shot = index
        .get_shot(id)?
        .ok_or_else(|| anyhow::anyhow!("목록에서 사라진 스크린샷이에요"))?;
    if shot.path.is_file() {
        return Ok(shot);
    }

    // WebP 확정 후 원본을 치우고 shots 경로를 갱신하기 전의 짧은 구간에는
    // PNG 경로가 먼저 사라집니다. 저널이 committed면 검증된 WebP를 대신 엽니다.
    let source_path = shot.path.clone();
    if let Some(conversion) = index.open_conversions()?.into_iter().find(|conversion| {
        conversion.shot_id == id
            && conversion.source_path == source_path
            && conversion.stage == ConversionStage::Committed
            && conversion.target_path.is_file()
    }) {
        shot.path = conversion.target_path;
        shot.format = Some("webp".to_owned());
        shot.bytes = conversion.after_bytes.or(shot.bytes);
        return Ok(shot);
    }

    // 저널을 읽는 동안 변환이 끝났을 수도 있으므로 색인 경로를 한 번 더 확인합니다.
    if let Some(latest) = index.get_shot(id)?
        && latest.path.is_file()
    {
        return Ok(latest);
    }
    anyhow::bail!("원본을 찾을 수 없어요")
}

fn is_webp_shot(shot: &Shot) -> bool {
    shot.format.as_deref() == Some("webp")
        || shot
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("webp"))
}

/// 끌 파일. `copy_webp_as_png`가 켜진 WebP면 PNG 사본, 아니면 원본 그대로.
fn drag_path(drag_dir: &Path, shot: &Shot, copy_webp_as_png: bool) -> anyhow::Result<PathBuf> {
    if !copy_webp_as_png || !is_webp_shot(shot) {
        return Ok(shot.path.clone());
    }
    let started = std::time::Instant::now();
    let png = DragCache::new(drag_dir.to_path_buf()).png_for(shot.id, &shot.path)?;
    tracing::debug!(id = shot.id, elapsed = ?started.elapsed(), "drag PNG ready");
    Ok(png)
}

/// 사용 시각을 남기고(그 장의 새 항목 배지가 사라지고, 알림 대상 새 장을 모두 쓰면 트레이 알림도 해제) UI와 트레이에 알립니다. 실패해도 사용자 동작은 성공으로 둡니다.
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
    tray::used(app, id);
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

/// 설정 창의 OCR 색인 통계: 전체, 읽음, 대기 중인 장 수.
#[tauri::command]
pub async fn get_ocr_stats(storage: State<'_, Storage>) -> Result<OcrStatsDto, String> {
    let stats = storage
        .index
        .ocr_stats()
        .context("글자 읽기 통계를 읽지 못했어요")
        .map_err(readable)?;
    let clamp = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
    Ok(OcrStatsDto {
        total: clamp(stats.total),
        done: clamp(stats.done),
        pending: clamp(stats.pending),
    })
}

/// 지금 진행 중인 OCR 진행률. 새로 만든 갤러리 창이 다음 `index:progress` 이벤트를 기다리지 않고
/// 바로 "글자 읽는 중"을 보이도록 마지막 값을 돌려줍니다. 읽는 중이 아니면 `None`.
#[tauri::command]
pub fn get_index_progress(app: AppHandle) -> Option<IndexProgress> {
    tray::last_progress(&app)
}

/// 갤러리 헤더의 설정 버튼.
///
/// Windows에서 동기 커맨드 안의 `WebviewWindowBuilder::build()`는 WebView2 콜백 재진입으로
/// 교착 상태에 빠지므로(`wry#583`) `async` 커맨드로 두고 창 생성도 워커 스레드로 넘깁니다.
#[tauri::command]
pub async fn open_settings(app: AppHandle) {
    crate::settings_window::open(&app);
}

/// 간단 스크린샷 편집 창을 엽니다.
#[tauri::command]
pub async fn open_editor(app: AppHandle, id: i64) {
    crate::editor_window::open(&app, id);
}

/// 편집 창에서 스크린샷 한 건의 메타데이터를 가져옵니다.
#[tauri::command]
pub async fn get_shot(storage: State<'_, Storage>, id: i64) -> Result<ShotDto, String> {
    let shot = original_shot(&storage.index, id).map_err(readable)?;
    Ok(to_dto(&shot))
}

/// 편집 창에서 원본 이미지 바이트(PNG/JPG/WebP)를 그대로 읽어 갑니다.
#[tauri::command]
pub async fn get_shot_image(
    storage: State<'_, Storage>,
    id: i64,
) -> Result<tauri::ipc::Response, String> {
    let index = storage.index.clone();
    let path = original_path(&index, id).map_err(readable)?;
    let first_path = path.clone();
    let first_read = tauri::async_runtime::spawn_blocking(move || {
        std::fs::read(&first_path).context("원본 이미지를 읽을 수 없어요")
    })
    .await
    .map_err(|e| readable(e.into()))?;
    let bytes = match first_read {
        Ok(bytes) => bytes,
        Err(first_error) => {
            // 경로 확인 직후 변환기가 PNG를 치웠다면 새 색인 경로나 committed WebP로 한 번 재시도합니다.
            let latest_path = original_path(&index, id).map_err(readable)?;
            if latest_path == path {
                return Err(readable(first_error));
            }
            tauri::async_runtime::spawn_blocking(move || {
                std::fs::read(&latest_path).context("원본 이미지를 읽을 수 없어요")
            })
            .await
            .map_err(|e| readable(e.into()))?
            .map_err(readable)?
        }
    };
    Ok(tauri::ipc::Response::new(bytes))
}

/// 편집 창에서 글자를 선택·복사할 수 있도록 스크린샷에서 단어 좌표 포함 OCR 결과를 읽습니다.
#[tauri::command]
pub async fn recognize_shot_text(
    storage: State<'_, Storage>,
    id: i64,
) -> Result<Vec<OcrLineDto>, String> {
    let lines = read_layout(&storage, id).await?;
    Ok(lines
        .into_iter()
        .map(|line| OcrLineDto {
            text: line.text,
            words: line
                .words
                .into_iter()
                .map(|w| OcrWordDto {
                    text: w.text,
                    x: w.x,
                    y: w.y,
                    width: w.width,
                    height: w.height,
                })
                .collect(),
        })
        .collect())
}

/// 원본을 다시 읽어 단어 좌표가 있는 줄 목록을 얻습니다. 언어 엔진 여럿이 같은 자리를 읽은 줄은 하나만 남깁니다.
///
/// WinRT OCR은 MTA 스레드가 필요해서 전용 스레드에서 읽습니다.
async fn read_layout(storage: &Storage, id: i64) -> Result<Vec<catchup_ocr::OcrLine>, String> {
    let path = original_path(&storage.index, id).map_err(readable)?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("catchup-ocr-select".into())
        .spawn(move || {
            let _ = tx.send(catchup_ocr::recognize_layout(&path));
        })
        .map_err(|e| readable(e.into()))?;
    tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(anyhow::Error::new(e).context("글자를 읽지 못했어요")))
}

/// 편집 창이 보낸 PNG 바이트를 꺼냅니다.
///
/// 보통은 raw 본문으로 오지만, WebView에서 IPC 사용자 프로토콜(`fetch`)이 한 번이라도 실패하면
/// Tauri가 그 창을 `postMessage`로 전환하고 바이트를 JSON 숫자 배열로 보냅니다. 두 형태 모두 받습니다.
fn extract_raw_png_body(body: &tauri::ipc::InvokeBody) -> anyhow::Result<Vec<u8>> {
    let bytes = match body {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes.clone(),
        tauri::ipc::InvokeBody::Json(serde_json::Value::Array(items)) => {
            anyhow::ensure!(
                items.len() <= MAX_EDITED_PNG_BYTES,
                "이미지 파일이 너무 큽니다"
            );
            items
                .iter()
                .map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| anyhow::anyhow!("이미지 데이터 형식이 올바르지 않아요"))?
        }
        tauri::ipc::InvokeBody::Json(_) => anyhow::bail!("이미지 데이터 형식이 올바르지 않아요"),
    };
    anyhow::ensure!(!bytes.is_empty(), "이미지 데이터가 비어 있어요");
    anyhow::ensure!(
        bytes.len() <= MAX_EDITED_PNG_BYTES,
        "이미지 파일이 너무 큽니다"
    );
    Ok(bytes)
}

fn extract_raw_png(request: &tauri::ipc::Request<'_>) -> anyhow::Result<Vec<u8>> {
    extract_raw_png_body(request.body())
}

/// 편집한 PNG를 연결된 기본 스크린샷 폴더 아래 `Catchup` 폴더에 새 파일로 저장합니다.
///
/// 원본은 건드리지 않으며, 저장 폴더가 감시 목록에 없으면 파이프라인을 재설정해 갤러리·OCR·WebP 대상에 포함합니다.
#[tauri::command]
pub async fn save_edited_image(
    app: AppHandle,
    request: tauri::ipc::Request<'_>,
) -> Result<String, String> {
    let bytes = extract_raw_png(&request).map_err(readable)?;
    let current_settings = settings::current(&app);
    let out_dir = storage::edited_output_folder(&app, &current_settings).map_err(readable)?;
    let folders = storage::watch_folders(&app, &current_settings).map_err(readable)?;
    app.state::<PipelineHandle>().reconfigure(
        folders,
        Some(out_dir.clone()),
        settings::watch_config(&current_settings),
    );

    let saved = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<PathBuf> {
        let stem = clipboard_capture::edited_stem_now();
        clipboard_capture::save_edited_png_bytes(&out_dir, &stem, &bytes)
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    app.state::<EditedSaves>().record(&saved);

    let name = saved
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| saved.to_string_lossy().into_owned());
    Ok(name)
}

/// 편집한 PNG를 사용자가 고른 경로에 저장합니다. 대화 상자를 취소하면 `None`.
///
/// 선택 헤더 `x-shot-id`가 있으면 원본 폴더와 `<원본이름>_edited.png`를 기본값으로 제안합니다.
#[tauri::command]
pub async fn save_edited_image_as(
    app: AppHandle,
    window: WebviewWindow,
    storage: State<'_, Storage>,
    request: tauri::ipc::Request<'_>,
) -> Result<Option<String>, String> {
    let bytes = extract_raw_png(&request).map_err(readable)?;
    clipboard_capture::validate_edited_png(&bytes).map_err(readable)?;

    let shot_id = request
        .headers()
        .get("x-shot-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<i64>().ok());
    let (default_dir, default_name) = save_as_defaults(&app, &storage, shot_id);

    let hwnd = window_handle(&window).map_err(readable)?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("catchup-save-dialog".into())
        .spawn(move || {
            let _ = tx.send(catchup_platform_win::dialog::save_png(
                hwnd,
                default_dir.as_deref(),
                &default_name,
            ));
        })
        .map_err(|e| readable(e.into()))?;

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(anyhow::Error::new(e).context("저장 창을 열 수 없어요")))?;

    let Some(target) = picked else {
        return Ok(None);
    };
    let normalized = normalize_path(&target);
    let save_target = normalized.clone();
    tauri::async_runtime::spawn_blocking(move || {
        clipboard_capture::save_edited_png_bytes_to_path(&save_target, &bytes)
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;

    let saves = app.state::<EditedSaves>();
    saves.record(&normalized);
    saves.allow_reveal(&normalized);
    Ok(Some(normalized.to_string_lossy().into_owned()))
}

fn save_as_defaults(
    app: &AppHandle,
    storage: &Storage,
    shot_id: Option<i64>,
) -> (Option<PathBuf>, String) {
    let fallback_name = format!("{}.png", clipboard_capture::edited_stem_now());
    let current_settings = settings::current(app);
    let fallback_dir = storage::edited_output_folder(app, &current_settings).ok();
    let Some(id) = shot_id else {
        return (fallback_dir, fallback_name);
    };
    let Ok(shot) = original_shot(&storage.index, id) else {
        return (fallback_dir, fallback_name);
    };
    let shot_path = Path::new(&shot.path);
    let dir = shot_path
        .parent()
        .filter(|p| p.is_dir())
        .map(Path::to_path_buf)
        .or(fallback_dir);
    let name = shot_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|stem| format!("{stem}_edited.png"))
        .unwrap_or(fallback_name);
    (dir, name)
}

/// `save_edited_image_as`로 저장한 파일을 탐색기에서 선택한 채로 엽니다.
#[tauri::command]
pub async fn reveal_edited_path(app: AppHandle, path: String) -> Result<(), String> {
    let target = validate_reveal_edited_path(&app.state::<EditedSaves>(), Path::new(&path))
        .map_err(readable)?;
    tauri::async_runtime::spawn_blocking(move || catchup_platform_win::shell::reveal(&target))
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(anyhow::Error::new(e).context("폴더를 열 수 없어요")))
}

fn validate_reveal_edited_path(saves: &EditedSaves, path: &Path) -> anyhow::Result<PathBuf> {
    let normalized = normalize_path(path);
    anyhow::ensure!(
        saves.is_reveal_allowed(&normalized),
        "저장한 파일 경로를 열 수 없어요"
    );
    anyhow::ensure!(normalized.is_file(), "저장한 파일을 찾을 수 없어요");
    Ok(normalized)
}

/// 편집 창이 저장한 파일(`save_edited_image`가 돌려준 이름)을 탐색기에서 선택한 채로 엽니다.
/// `Catchup` 저장 폴더 바로 아래 파일만 엽니다.
#[tauri::command]
pub async fn reveal_edited(app: AppHandle, name: String) -> Result<(), String> {
    let current_settings = settings::current(&app);
    let out_dir = storage::edited_output_folder(&app, &current_settings).map_err(readable)?;
    let path = edited_file(&out_dir, &name).map_err(readable)?;
    tauri::async_runtime::spawn_blocking(move || catchup_platform_win::shell::reveal(&path))
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(|e| readable(anyhow::Error::new(e).context("폴더를 열 수 없어요")))
}

/// `out_dir` 바로 아래의 파일 `name`. 경로 구분자나 `..`가 섞인 이름은 받지 않습니다.
fn edited_file(out_dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let plain = Path::new(name).file_name().is_some_and(|n| n == name);
    anyhow::ensure!(plain && name != "..", "저장한 파일 이름이 잘못됐어요");
    let path = out_dir.join(name);
    anyhow::ensure!(path.is_file(), "저장한 파일을 찾을 수 없어요");
    Ok(path)
}

/// 편집한 PNG를 파일 저장 없이 바로 클립보드에 넣습니다(`Catchup.Owned` 표식 포함).
#[tauri::command]
pub async fn copy_edited_image(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let bytes = extract_raw_png(&request).map_err(readable)?;
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .context("유효한 PNG 이미지가 아닙니다")?;
        let rgba = img.to_rgba8();
        catchup_platform_win::clipboard::set_image(
            &bytes,
            rgba.width(),
            rgba.height(),
            rgba.as_raw(),
        )
        .context("클립보드에 넣을 수 없어요")
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    Ok(())
}

/// 영역 캡처 창이 덮을 얼린 화면. 앞 8바이트는 너비·높이(u32 LE), 나머지는 RGBA입니다.
///
/// 한 번만 가져갈 수 있습니다. PNG로 압축하면 4K에서 수백 ms가 걸려 그대로 넘깁니다.
#[tauri::command]
pub async fn get_capture_frame(
    frame: State<'_, PendingFrame>,
) -> Result<tauri::ipc::Response, String> {
    let shot = frame.take().ok_or("찍어 둔 화면이 없어요")?;
    let mut bytes = Vec::with_capacity(8 + shot.rgba.len());
    bytes.extend_from_slice(&shot.width.to_le_bytes());
    bytes.extend_from_slice(&shot.height.to_le_bytes());
    bytes.extend_from_slice(&shot.rgba);
    Ok(tauri::ipc::Response::new(bytes))
}

/// 영역 캡처 창이 얼린 화면을 다 그렸을 때 부릅니다. 창을 보이고 포커스를 가져옵니다.
#[tauri::command]
pub async fn show_capture(window: WebviewWindow) -> Result<(), String> {
    capture_window::show(&window).map_err(|e| readable(e.into()))
}

/// 영역 캡처 PNG를 Windows 기본 스크린샷 폴더(`사진\Screenshots`)에 새 파일로 저장합니다.
///
/// 편집 창 저장처럼 사용자가 직접 저장한 파일이라 새 스크린샷으로 알리지는 않습니다.
#[tauri::command]
pub async fn save_capture(
    app: AppHandle,
    request: tauri::ipc::Request<'_>,
) -> Result<String, String> {
    let bytes = extract_raw_png(&request).map_err(readable)?;
    let dir = storage::default_watch_folder(&app).map_err(readable)?;
    let saved = tauri::async_runtime::spawn_blocking(move || {
        let stem = clipboard_capture::capture_stem_now();
        clipboard_capture::save_edited_png_bytes(&dir, &stem, &bytes)
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    app.state::<EditedSaves>().record(&saved);
    Ok(saved
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default())
}

/// Esc를 누르면 UI가 호출합니다.
#[tauri::command]
pub fn hide_gallery(app: AppHandle) {
    window::hide(&app);
}

/// 지금 실행 중인 Catchup 버전.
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
/// 편집 창이 열려 있거나 일괄 작업 중이면 설치하지 않고 이유를 에러로 돌려줍니다.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    updater::install_by_user(&app).await.map_err(readable)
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

/// Windows 시스템 옵션 점검(PrtSc 캡처 도구, 알림). 읽기 전용이고 못 읽으면 `unknown`입니다.
#[tauri::command]
pub async fn get_system_checks() -> Result<SystemCheckDto, String> {
    tauri::async_runtime::spawn_blocking(catchup_platform_win::system_check::run)
        .await
        .map_err(|e| readable(e.into()))
}

/// 허용 목록에 있는 `ms-settings:` 화면 하나를 Windows 설정 앱에서 엽니다.
#[tauri::command]
pub async fn open_system_settings(page: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        catchup_platform_win::system_check::open_settings(&page)
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(|e| readable(anyhow::Error::new(e).context("Windows 설정을 열지 못했어요")))
}

/// 설정 창 고급 섹션에 보여 줄 OCR 언어 설치 여부.
#[tauri::command]
pub async fn get_ocr_languages() -> Result<Vec<OcrLanguageDto>, String> {
    tauri::async_runtime::spawn_blocking(ocr_languages::list)
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(readable)
}

async fn run_ocr_language_pack(
    app: &AppHandle,
    ocr: &OcrHandle,
    lock: &OcrInstallLock,
    action: PackAction,
    tag: String,
) -> Result<(), String> {
    let _guard = lock.try_acquire().map_err(readable)?;
    let _job = crate::updater::job();
    match action {
        PackAction::Remove => {
            let check_tag = tag.clone();
            tauri::async_runtime::spawn_blocking(move || {
                ocr_languages::ensure_removable(&check_tag)
            })
            .await
            .map_err(|e| readable(e.into()))?
            .map_err(readable)?;
        }
        PackAction::Install => {
            if ocr_languages::capability_name(&tag).is_none() {
                return Err("추가할 수 없는 OCR 언어예요".into());
            }
        }
    }

    let _ = app.emit(
        events::OCR_INSTALL_PROGRESS,
        OcrInstallProgress {
            tag: tag.clone(),
            percent: None,
        },
    );
    let tag_for_run = tag;
    let app_for_emit = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let mut emit_progress = |percent: u8| {
            let _ = app_for_emit.emit(
                events::OCR_INSTALL_PROGRESS,
                OcrInstallProgress {
                    tag: tag_for_run.clone(),
                    percent: Some(percent),
                },
            );
        };
        ocr_languages::run_with_progress(
            action,
            &tag_for_run,
            &mut emit_progress,
            catchup_platform_win::shell::run_elevated_with_pipe,
        )
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;

    if outcome == PackOutcome::Done {
        let ocr = ocr.clone();
        tauri::async_runtime::spawn_blocking(move || ocr.reload_and_requeue())
            .await
            .map_err(|e| readable(e.into()))?
            .map_err(readable)?;
    }
    Ok(())
}

/// 부족한 OCR 언어 팩을 관리자 권한으로 설치하고 진행률(`ocr-install:progress`)을 보냅니다.
/// 설치에 성공하면 기존 스크린샷을 다시 읽게 하며, 사용자가 UAC 창에서 취소하면 오류 없이 돌아옵니다.
#[tauri::command]
pub async fn install_ocr_language(
    app: AppHandle,
    ocr: State<'_, OcrHandle>,
    lock: State<'_, OcrInstallLock>,
    tag: String,
) -> Result<(), String> {
    run_ocr_language_pack(&app, ocr.inner(), lock.inner(), PackAction::Install, tag).await
}

/// 설치된 OCR 언어 팩을 관리자 권한으로 삭제하고 진행률(`ocr-install:progress`)을 보냅니다.
///
/// Windows 표시 언어(주 언어)와 마지막 남은 언어는 거부합니다. 사용자가 UAC 창에서 취소하면 오류 없이 돌아오고,
/// 삭제에 성공하면 OCR 엔진을 다시 불러와 기존 스크린샷을 다시 읽습니다.
#[tauri::command]
pub async fn remove_ocr_language(
    app: AppHandle,
    ocr: State<'_, OcrHandle>,
    lock: State<'_, OcrInstallLock>,
    tag: String,
) -> Result<(), String> {
    run_ocr_language_pack(&app, ocr.inner(), lock.inner(), PackAction::Remove, tag).await
}

/// 시작 시(또는 재등록 시) 전역 단축키 등록 오류.
#[tauri::command]
pub fn get_hotkey_errors(hotkey: State<'_, HotkeyManager>) -> HotkeyErrorsDto {
    hotkey.errors()
}

/// 폴더 맨 위에 남아 아직 날짜 폴더로 정리되지 않은 스크린샷 수.
#[tauri::command]
pub async fn get_organize_stats(
    app: AppHandle,
    storage: State<'_, Storage>,
) -> Result<OrganizeStatsDto, String> {
    let current = settings::current(&app);
    let user_folders = storage::watch_folders(&app, &current).map_err(readable)?;
    let implicit = storage::implicit_watch_folder(&app, &current).map_err(readable)?;
    let index = storage.index.clone();
    let unorganized = tauri::async_runtime::spawn_blocking(move || {
        organizer::count_unorganized(&index, &user_folders, implicit.as_deref())
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)?;
    Ok(OrganizeStatsDto { unorganized })
}

/// 폴더 맨 위에 남아 있는 기존 스크린샷을 날짜 형식 하위 폴더로 옮깁니다.
#[tauri::command]
pub async fn organize_existing_shots(
    app: AppHandle,
    storage: State<'_, Storage>,
    gate: State<'_, Arc<ConversionGate>>,
) -> Result<OrganizeResultDto, String> {
    let _job = crate::updater::job();
    let mut current = settings::current(&app);
    // 하위 폴더 감시가 꺼져 있으면 옮긴 스크린샷이 갤러리에서 빠지지 않게 먼저 켭니다.
    if !current.watch_subfolders && !current.organize_by_date {
        current.watch_subfolders = true;
        current = settings::update(&app, current).map_err(readable)?;
    }
    let user_folders = storage::watch_folders(&app, &current).map_err(readable)?;
    let implicit = storage::implicit_watch_folder(&app, &current).map_err(readable)?;
    let format = current.date_folder_format.clone();
    let index = storage.index.clone();
    let gate = gate.inner().clone();
    let app_for_emit = app.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let on_release = || {
            if let Some(pipeline) = app_for_emit.try_state::<PipelineHandle>() {
                pipeline.flush_parked();
            }
        };
        organizer::organize_existing(
            &index,
            &gate,
            &user_folders,
            implicit.as_deref(),
            &format,
            |shot| {
                let _ = app_for_emit.emit(events::SHOT_UPDATED, to_dto(shot));
            },
            &on_release,
        )
    })
    .await
    .map_err(|e| readable(e.into()))?
    .map_err(readable)
}

/// 이미 있는 PNG 스크린샷을 지금 한꺼번에 무손실 WebP로 바꿉니다.
#[tauri::command]
pub async fn convert_existing_webp(
    app: AppHandle,
    webp: State<'_, WebpHandle>,
) -> Result<WebpBatchResultDto, String> {
    let _job = crate::updater::job();
    let include_pending_ocr = !settings::current(&app).ocr_enabled;
    let handle = webp.inner().clone();
    tauri::async_runtime::spawn_blocking(move || handle.convert_existing(include_pending_ocr))
        .await
        .map_err(|e| readable(e.into()))?
        .map_err(readable)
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
///
/// 디버그 빌드는 레지스트리를 건드리지 않습니다. 개발 빌드 경로가 등록되면 로그인할 때마다
/// 콘솔 창이 붙은 개발 빌드가 설치된 앱 대신 실행되기 때문입니다.
#[tauri::command]
pub async fn set_launch_at_login(on: bool) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Err("개발 빌드에서는 자동 실행을 바꾸지 않아요".into());
    }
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
    fn layout_text_joins_lines_in_order_without_blanks() {
        let line = |text: &str| catchup_ocr::OcrLine {
            text: text.to_owned(),
            words: Vec::new(),
        };
        assert_eq!(
            layout_text(&[line(" 결제 완료 "), line(""), line("주문 번호 1234")]),
            "결제 완료\n주문 번호 1234"
        );
        assert_eq!(layout_text(&[line("  ")]), "");
        assert_eq!(layout_text(&[]), "");
    }

    #[test]
    fn trash_keeps_files_and_rows_it_could_not_move() {
        let tmp = tempfile::tempdir().unwrap();
        let root = normalize_path(tmp.path());
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let index = Index::open_in_memory().unwrap();
        let add = |name: &str| {
            let path = root.join(name);
            std::fs::write(&path, b"png").unwrap();
            let shot = index
                .insert_shot(&NewShot::new(path.clone(), ShotSource::File, 1))
                .unwrap();
            let thumb = root.join(format!("{name}.thumb"));
            std::fs::write(&thumb, b"t").unwrap();
            index.set_thumb(shot.id, &thumb).unwrap();
            (shot.id, path, thumb)
        };
        let (ok, ok_path, ok_thumb) = add("ok.png");
        let (locked, locked_path, _) = add("locked.png");
        let (held, held_path, _) = add("held.png");
        let (gone, gone_path, _) = add("gone.png");
        std::fs::remove_file(&gone_path).unwrap();

        let gate = ConversionGate::default();
        let noop = || {};
        let _hold = gate.hold(&[held_path.as_path()], &noop);
        let removed = std::sync::Mutex::new(Vec::new());
        let failed = trash_shots_with(
            &index,
            &gate,
            &[ok, ok, locked, held, gone, 9999],
            |path| {
                anyhow::ensure!(!path.ends_with("locked.png"), "file is in use");
                std::fs::rename(path, bin.join(path.file_name().unwrap()))?;
                Ok(())
            },
            |id| removed.lock().unwrap().push(id),
        );

        assert_eq!(failed, 2);
        assert_eq!(*removed.lock().unwrap(), vec![ok, gone]);
        // 휴지통으로 간 장: 원본은 휴지통에, 행과 썸네일은 사라짐
        assert!(!ok_path.exists() && bin.join("ok.png").is_file());
        assert!(!ok_thumb.exists());
        assert!(index.get_shot(ok).unwrap().is_none());
        assert!(index.get_shot(gone).unwrap().is_none());
        // 못 옮긴 장: 원본과 행이 그대로
        for (id, path) in [(locked, &locked_path), (held, &held_path)] {
            assert!(path.is_file());
            assert!(index.get_shot(id).unwrap().is_some());
        }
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

        // 단어가 떨어져 있으면 긴 단어가 든 줄, 파일 이름으로 찾았으면 파일 이름
        let found = search_inner(&index, "Thank complete", 10).unwrap();
        assert_eq!(found[0].id, en);
        assert_eq!(found[0].snippet.as_deref(), Some("Payment COMPLETE"));
        let found = search_inner(&index, "none.png", 10).unwrap();
        assert_eq!(found[0].snippet.as_deref(), Some("none.png"));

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

    #[test]
    fn extract_raw_png_rejects_json_empty_and_oversized() {
        use tauri::ipc::InvokeBody;

        assert!(extract_raw_png_body(&InvokeBody::Json(serde_json::json!({}))).is_err());
        assert!(extract_raw_png_body(&InvokeBody::Raw(Vec::new())).is_err());
        assert!(
            extract_raw_png_body(&InvokeBody::Raw(vec![0u8; MAX_EDITED_PNG_BYTES + 1])).is_err()
        );
        assert_eq!(
            extract_raw_png_body(&InvokeBody::Raw(vec![1, 2, 3])).unwrap(),
            vec![1, 2, 3]
        );
    }

    /// IPC가 `postMessage`로 내려가면 바이트가 JSON 숫자 배열로 옵니다.
    #[test]
    fn extract_raw_png_accepts_postmessage_number_array() {
        use tauri::ipc::InvokeBody;

        assert_eq!(
            extract_raw_png_body(&InvokeBody::Json(serde_json::json!([137, 80, 78, 71]))).unwrap(),
            vec![137, 80, 78, 71]
        );
        assert!(extract_raw_png_body(&InvokeBody::Json(serde_json::json!([]))).is_err());
        assert!(extract_raw_png_body(&InvokeBody::Json(serde_json::json!([1, 256]))).is_err());
        assert!(extract_raw_png_body(&InvokeBody::Json(serde_json::json!([1, -1]))).is_err());
        assert!(extract_raw_png_body(&InvokeBody::Json(serde_json::json!(["1"]))).is_err());
    }

    #[test]
    fn reveal_edited_path_rejects_unallowed_or_missing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let existing = tmp.path().join("shot.png");
        std::fs::write(&existing, b"png").unwrap();

        let saves = EditedSaves::default();
        assert!(validate_reveal_edited_path(&saves, &existing).is_err());

        saves.allow_reveal(&existing);
        assert_eq!(
            validate_reveal_edited_path(&saves, &existing).unwrap(),
            catchup_core::normalize_path(&existing)
        );

        let missing = tmp.path().join("missing.png");
        saves.allow_reveal(&missing);
        assert!(validate_reveal_edited_path(&saves, &missing).is_err());
    }
}
