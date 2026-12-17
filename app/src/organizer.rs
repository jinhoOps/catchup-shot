//! 스크린샷 날짜 폴더 자동 정리 및 기존 스크린샷 일괄 정리.
//!
//! 연결된 폴더 맨 위(직접 자식)에 있는 스크린샷 파일을 만든 날짜 서식(`yyyy-MM-dd` 등) 하위 폴더로
//! 옮깁니다. 이름이 겹치면 덮어쓰지 않고 ` (2)` 등을 붙여 보존하며, `ConversionGate`로 감시 이벤트를
//! 잠시 붙잡아 DB 행(OCR 텍스트·사용 시각 포함)과 썸네일이 끊기지 않게 유지합니다.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context;
use catchup_core::{OrganizeResultDto, ShotSource, normalize_path, path_key, same_path};
use catchup_index::{Cursor, Index, Shot};
use chrono::{Datelike, Local, TimeZone, Timelike};

use crate::webp_gate::ConversionGate;

const SCAN_PAGE: u32 = 500;
const MAX_COLLISION_ATTEMPTS: u32 = 10_000;
/// 이름을 고른 뒤 그 이름이 먼저 채워졌을 때 다시 고르는 횟수.
const MAX_MOVE_ATTEMPTS: u32 = 5;

/// `path`의 바로 위 부모가 `dir`과 같은 경로인지(대소문자·끝 구분자 무시).
pub fn is_direct_child_of(path: &Path, dir: &Path) -> bool {
    path.parent().is_some_and(|parent| same_path(parent, dir))
}

/// `path`가 `dir`의 엄격한 하위(자기 자신 제외)에 속하는지.
/// `C:\foo2\a.png`가 `C:\foo`와 접두어만으로 겹치지 않도록 구분자 경계를 확인합니다.
pub fn is_under_dir(path: &Path, dir: &Path) -> bool {
    let p = path_key(path);
    let d = path_key(dir);
    if p == d {
        return false;
    }
    if d.ends_with(['\\', '/']) {
        p.starts_with(&d)
    } else {
        p.starts_with(&d) && matches!(p.as_bytes().get(d.len()), Some(b'\\' | b'/'))
    }
}

/// 대상 폴더에 같은 이름이 이미 있으면 덮어쓰지 않고 `이름 (2).확장자` 같은 빈 경로를 돌려줍니다.
pub fn unique_target_path(target_dir: &Path, file_name: &OsStr) -> PathBuf {
    let first = normalize_path(&target_dir.join(file_name));
    if fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let name_path = Path::new(file_name);
    let stem = name_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "screenshot".to_owned());
    let ext = name_path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .filter(|e| !e.is_empty());

    for n in 2..=MAX_COLLISION_ATTEMPTS {
        let candidate_name = match &ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = normalize_path(&target_dir.join(candidate_name));
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    first
}

/// `src`를 `dst`로 옮기되 `dst`에 이미 무언가 있으면 절대 덮어쓰지 않고 `AlreadyExists`로 실패합니다.
///
/// `fs::rename`은 Windows에서 대상을 덮어쓰므로 쓰지 않습니다. 하드 링크는 대상이 있으면 실패하므로
/// 원자적인 no-clobber가 됩니다. 하드 링크가 없는 파일 시스템(FAT/exFAT)에서만 존재 확인 후 `rename`합니다.
fn move_no_clobber(src: &Path, dst: &Path) -> io::Result<()> {
    match fs::hard_link(src, dst) {
        Ok(()) => {
            if let Err(err) = fs::remove_file(src) {
                // 원본을 놓지 못했으면(다른 프로그램이 열고 있음) 방금 만든 링크만 걷고 원래대로 둡니다.
                let _ = fs::remove_file(dst);
                return Err(err);
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => {
            if fs::symlink_metadata(dst).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(src, dst)
        }
    }
}

/// `src` 파일을 `root_folder` 아래 날짜 형식 하위 폴더로 옮기고 이동한 정규화 경로를 돌려줍니다.
pub fn move_into_date_folder(
    src: &Path,
    root_folder: &Path,
    created_at_ms: i64,
    format: &str,
    gate: &ConversionGate,
    on_release: &dyn Fn(),
) -> anyhow::Result<PathBuf> {
    let file_name = src.file_name().context("파일 이름이 없어요")?;
    let dt = Local
        .timestamp_millis_opt(created_at_ms)
        .single()
        .unwrap_or_else(Local::now);
    let subpath = catchup_core::format_date_subpath(
        format,
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
    )
    .map_err(anyhow::Error::msg)?;
    let target_dir = normalize_path(&root_folder.join(subpath));
    fs::create_dir_all(&target_dir).context("날짜 폴더를 만들 수 없어요")?;
    // 이름을 고른 뒤 옮기기 전에 같은 이름이 생길 수 있으므로, 덮어쓰지 않는 이동이 실패하면 다음 이름으로.
    for _ in 0..MAX_MOVE_ATTEMPTS {
        let dst = unique_target_path(&target_dir, file_name);
        let _hold = gate.hold(&[src, &dst], on_release);
        match move_no_clobber(src, &dst) {
            Ok(()) => return Ok(dst),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(anyhow::Error::new(err)
                    .context(format!("파일을 옮기지 못했어요: {}", src.display())));
            }
        }
    }
    anyhow::bail!("날짜 폴더에 같은 이름이 너무 많아 옮기지 못했어요")
}

fn find_unorganized(
    index: &Index,
    user_folders: &[PathBuf],
    implicit_folder: Option<&Path>,
) -> anyhow::Result<Vec<(Shot, PathBuf)>> {
    let mut out = Vec::new();
    let mut cursor: Option<Cursor> = None;
    loop {
        let page = index.list_shots(cursor, SCAN_PAGE)?;
        for shot in page.items {
            if shot.source != ShotSource::File {
                continue;
            }
            if implicit_folder
                .is_some_and(|imp| same_path(&shot.path, imp) || is_under_dir(&shot.path, imp))
            {
                continue;
            }
            let Some(root) = user_folders
                .iter()
                .find(|dir| is_direct_child_of(&shot.path, dir))
            else {
                continue;
            };
            if shot.path.is_file() {
                out.push((shot, root.clone()));
            }
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    Ok(out)
}

/// 연결된 폴더 맨 위(하위 폴더 바깥)에 정리되지 않고 남은 스크린샷 수를 셉니다.
pub fn count_unorganized(
    index: &Index,
    user_folders: &[PathBuf],
    implicit_folder: Option<&Path>,
) -> anyhow::Result<u32> {
    let found = find_unorganized(index, user_folders, implicit_folder)?;
    Ok(u32::try_from(found.len()).unwrap_or(u32::MAX))
}

/// 한 장을 날짜 폴더로 옮기고 DB 경로를 바꿉니다. 옮겼으면 `true`, 실패하면(원본은 그대로) `false`.
fn move_and_rename(
    index: &Index,
    gate: &ConversionGate,
    shot: &Shot,
    root: &Path,
    format: &str,
    on_updated: &mut impl FnMut(&Shot),
    on_release: &dyn Fn(),
) -> bool {
    let dst =
        match move_into_date_folder(&shot.path, root, shot.created_at, format, gate, on_release) {
            Ok(dst) => dst,
            Err(err) => {
                tracing::warn!(
                    id = shot.id,
                    "failed to move screenshot to date folder: {err:#}"
                );
                return false;
            }
        };
    match index.rename_path(&shot.path, &dst) {
        Ok(_) => {
            if let Ok(Some(updated)) = index.find_by_path(&dst) {
                on_updated(&updated);
            }
            true
        }
        Err(err) => {
            tracing::warn!(id = shot.id, %err, "failed to update organized screenshot path in db");
            false
        }
    }
}

/// 폴더 맨 위에 남은 스크린샷들을 날짜 하위 폴더로 한꺼번에 옮기고 DB 경로를 갱신합니다.
pub fn organize_existing(
    index: &Index,
    gate: &ConversionGate,
    user_folders: &[PathBuf],
    implicit_folder: Option<&Path>,
    format: &str,
    mut on_updated: impl FnMut(&Shot),
    on_release: &dyn Fn(),
) -> anyhow::Result<OrganizeResultDto> {
    let canon = catchup_core::validate_date_folder_format(format).map_err(anyhow::Error::msg)?;
    let targets = find_unorganized(index, user_folders, implicit_folder)?;
    let mut moved = 0u32;
    let mut failed = 0u32;

    for (shot, root) in targets {
        if gate.is_held(&shot.path) {
            failed = failed.saturating_add(1);
            continue;
        }
        if move_and_rename(
            index,
            gate,
            &shot,
            &root,
            &canon,
            &mut on_updated,
            on_release,
        ) {
            moved = moved.saturating_add(1);
        } else {
            failed = failed.saturating_add(1);
        }
    }

    Ok(OrganizeResultDto { moved, failed })
}

/// 지연 정리 한 회차의 결과.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DueOutcome {
    /// 옮긴 장 수.
    pub moved: u32,
    /// 다음에 다시 봐야 할 시각(ms). 아직 어린 장의 마감, 또는 건너뛴/실패한 장의 재시도 시각. 없으면 `None`.
    pub next_at: Option<i64>,
}

/// 건너뛴(WebP 변환 중) 장을 다시 보는 간격.
const HELD_RETRY_MS: i64 = 60 * 1000;
/// 옮기기에 실패한 장을 다시 시도하는 간격.
const FAIL_RETRY_MS: i64 = 10 * 60 * 1000;

/// 폴더 맨 위에 있고 만든 지 `min_age_ms`가 지난 스크린샷만 날짜 폴더로 옮깁니다(지연 정리).
///
/// 숨긴 행, Catchup 암시 폴더 아래 장, 이미 하위 폴더에 있는 장은 대상이 아닙니다. WebP 변환 중인
/// (`gate`가 잡은) 장은 건너뛰고 [`DueOutcome::next_at`]에 재시도 시각을 남깁니다.
#[allow(clippy::too_many_arguments)]
pub fn organize_due(
    index: &Index,
    gate: &ConversionGate,
    user_folders: &[PathBuf],
    implicit_folder: Option<&Path>,
    format: &str,
    min_age_ms: i64,
    now: i64,
    mut on_updated: impl FnMut(&Shot),
    on_release: &dyn Fn(),
) -> anyhow::Result<DueOutcome> {
    let canon = catchup_core::validate_date_folder_format(format).map_err(anyhow::Error::msg)?;
    let mut out = DueOutcome::default();
    let mut note = |at: i64| out.next_at = Some(out.next_at.map_or(at, |cur| cur.min(at)));
    let mut moved = 0u32;
    for (shot, root) in find_unorganized(index, user_folders, implicit_folder)? {
        if shot.hidden {
            continue;
        }
        let due_at = shot.created_at.saturating_add(min_age_ms);
        if due_at > now {
            note(due_at);
            continue;
        }
        if gate.is_held(&shot.path) {
            note(now.saturating_add(HELD_RETRY_MS));
            continue;
        }
        if move_and_rename(
            index,
            gate,
            &shot,
            &root,
            &canon,
            &mut on_updated,
            on_release,
        ) {
            moved = moved.saturating_add(1);
        } else {
            note(now.saturating_add(FAIL_RETRY_MS));
        }
    }
    out.moved = moved;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use catchup_index::{NewShot, OcrStatus};

    use super::*;

    #[test]
    fn move_no_clobber_never_replaces_an_existing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.png");
        let dst = tmp.path().join("b.png");
        fs::write(&src, b"new").unwrap();
        fs::write(&dst, b"old").unwrap();

        let err = move_no_clobber(&src, &dst).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&src).unwrap(), b"new");
        assert_eq!(fs::read(&dst).unwrap(), b"old");

        fs::remove_file(&dst).unwrap();
        move_no_clobber(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"new");
    }

    #[test]
    fn direct_child_and_under_dir_checks_respect_boundaries() {
        let root = normalize_path(Path::new("/shots"));
        let sibling = normalize_path(Path::new("/shots2"));
        assert!(is_direct_child_of(&root.join("a.png"), &root));
        assert!(!is_direct_child_of(
            &root.join("2026-12-08").join("a.png"),
            &root
        ));
        assert!(is_under_dir(&root.join("a.png"), &root));
        assert!(is_under_dir(&root.join("2026-12-08").join("a.png"), &root));
        assert!(!is_under_dir(&root, &root));
        assert!(!is_under_dir(&sibling.join("a.png"), &root));
    }

    #[test]
    fn move_and_organize_existing_respects_collisions_subfolders_and_catchup_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let shots = normalize_path(&tmp.path().join("Screenshots"));
        let catchup_dir = normalize_path(&shots.join("Catchup"));
        let already_sub = normalize_path(&shots.join("2026-01-01"));
        fs::create_dir_all(&shots).unwrap();
        fs::create_dir_all(&catchup_dir).unwrap();
        fs::create_dir_all(&already_sub).unwrap();

        let ts = Local
            .with_ymd_and_hms(2026, 12, 8, 10, 30, 0)
            .single()
            .unwrap()
            .timestamp_millis();

        // 대상 날짜 폴더에 같은 이름이 이미 있어서 (2)로 피해 가야 하는 파일
        let existing_date_dir = shots.join("2026-12-08");
        fs::create_dir_all(&existing_date_dir).unwrap();
        fs::write(existing_date_dir.join("dup.png"), b"old").unwrap();

        let root_file = shots.join("dup.png");
        fs::write(&root_file, b"new").unwrap();
        let sub_file = already_sub.join("in_sub.png");
        fs::write(&sub_file, b"sub").unwrap();
        let catchup_file = catchup_dir.join("Edited.png");
        fs::write(&catchup_file, b"edit").unwrap();

        let index = Index::open_in_memory().unwrap();
        let inserted_root = index
            .insert_shot(&NewShot::new(root_file.clone(), ShotSource::File, ts))
            .unwrap();
        index
            .set_ocr(inserted_root.id, OcrStatus::Done, Some("보존될 글자"))
            .unwrap();
        index
            .insert_shot(&NewShot::new(sub_file.clone(), ShotSource::File, ts))
            .unwrap();
        index
            .insert_shot(&NewShot::new(catchup_file.clone(), ShotSource::File, ts))
            .unwrap();

        assert_eq!(
            count_unorganized(&index, std::slice::from_ref(&shots), Some(&catchup_dir)).unwrap(),
            1
        );

        let gate = ConversionGate::default();
        let mut updated_paths = Vec::new();
        let res = organize_existing(
            &index,
            &gate,
            std::slice::from_ref(&shots),
            Some(&catchup_dir),
            "yyyy-MM-dd",
            |s| updated_paths.push(s.path.clone()),
            &|| {},
        )
        .unwrap();

        assert_eq!(res.moved, 1);
        assert_eq!(res.failed, 0);
        let expected_dst = normalize_path(&existing_date_dir.join("dup (2).png"));
        assert!(!root_file.exists());
        assert!(expected_dst.is_file());
        assert_eq!(fs::read(existing_date_dir.join("dup.png")).unwrap(), b"old");
        assert!(sub_file.is_file());
        assert!(catchup_file.is_file());
        assert_eq!(updated_paths, vec![expected_dst.clone()]);

        let row = index.find_by_path(&expected_dst).unwrap().unwrap();
        assert_eq!(row.id, inserted_root.id);
        assert_eq!(row.ocr_text.as_deref(), Some("보존될 글자"));
        assert_eq!(
            count_unorganized(&index, std::slice::from_ref(&shots), Some(&catchup_dir)).unwrap(),
            0
        );
    }
}
