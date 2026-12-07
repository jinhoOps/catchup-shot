//! IPC 커맨드. 이름과 시그니처는 CLAUDE.md §5 표를 따릅니다.

use catchup_core::{Page, ShotDto};
use catchup_index::{Cursor, Index};
use tauri::{AppHandle, State};

use crate::pipeline::to_dto;
use crate::storage::Storage;
use crate::window;

/// 한 번에 돌려줄 수 있는 최대 개수.
const MAX_LIMIT: u32 = 200;

/// 최신순 목록. `cursor`는 이전 페이지의 `nextCursor`(마지막 항목 id)입니다.
#[tauri::command]
pub async fn list_shots(
    storage: State<'_, Storage>,
    cursor: Option<i64>,
    limit: u32,
) -> Result<Page<ShotDto>, String> {
    list_shots_inner(&storage.index, cursor, limit).map_err(|e| format!("{e:#}"))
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

/// Esc를 누르면 UI가 호출합니다.
#[tauri::command]
pub fn hide_gallery(app: AppHandle) {
    window::hide(&app);
}

#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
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
    fn vanished_cursor_is_a_readable_error() {
        let index = Index::open_in_memory().unwrap();
        let err = list_shots_inner(&index, Some(42), 10).unwrap_err();
        assert!(err.to_string().contains("처음부터"));
    }
}
