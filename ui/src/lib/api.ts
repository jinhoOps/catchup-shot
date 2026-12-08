import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { Page, Settings, ShotDto, WatchFolder, WebpStats } from "./types";

export const listShots = (cursor: number | null, limit: number) =>
  invoke<Page<ShotDto>>("list_shots", { cursor, limit });

export const hideGallery = () => invoke<void>("hide_gallery");

/** 썸네일 파일 경로를 asset 프로토콜 URL로 바꿉니다(scope는 썸네일 폴더로 제한됨). */
export const thumbUrl = (path: string) => convertFileSrc(path);

/** 카드를 끌기 시작할 때(버튼이 눌린 채로) 호출합니다. 놓거나 취소하면 돌아옵니다. */
export const startDrag = (id: number) => invoke<void>("start_drag", { id });

/** 원본을 PNG로 클립보드에 복사합니다. */
export const copyPng = (id: number) => invoke<void>("copy_png", { id });

/** 탐색기에서 원본 파일을 선택한 채로 폴더를 엽니다. */
export const reveal = (id: number) => invoke<void>("reveal", { id });

/** 설정 창을 엽니다(트레이 메뉴 "설정…"과 같음). */
export const openSettings = () => invoke<void>("open_settings");

/** 허용된 프로젝트 저장소 링크만 기본 브라우저로 엽니다. */
export const openUrl = (url: string) => invoke<void>("open_url", { url });

export const getSettings = () => invoke<Settings>("get_settings");

/** 저장하고 바로 적용합니다(감시 폴더·단축키·클립보드 캡처 변경 포함). 저장된 설정을 돌려줍니다. */
export const setSettings = (settings: Settings) => invoke<Settings>("set_settings", { settings });

/** 시작 시(또는 재등록 시) 남은 전역 단축키 오류. 정상이면 null. */
export const getHotkeyError = () => invoke<string | null>("get_hotkey_error");

/** 새 단축키를 녹화하는 동안 기존 전역 단축키를 잠시 끕니다. */
export const setHotkeySuspended = (suspended: boolean) =>
  invoke<void>("set_hotkey_suspended", { suspended });

/** 폴더 선택 대화 상자. 취소하면 null. */
export const pickFolder = () => invoke<string | null>("pick_folder");

/** 로그인할 때 실행 (HKCU Run 키). 설정 파일이 아니라 OS 상태를 읽고 씁니다. */
export const getLaunchAtLogin = () => invoke<boolean>("get_launch_at_login");
export const setLaunchAtLogin = (on: boolean) => invoke<void>("set_launch_at_login", { on });

/** 실제로 감시 중인 폴더와 상태(설정이 비어 있으면 기본 Screenshots 폴더 하나). */
export const getWatchFolders = () => invoke<WatchFolder[]>("get_watch_folders");

/** WebP 변환 통계(설정 창). */
export const getWebpStats = () => invoke<WebpStats>("get_webp_stats");

/** OCR 텍스트 검색. 결과는 최신순이고 각 항목에 snippet이 채워집니다. */
export const search = (query: string, limit: number) => invoke<ShotDto[]>("search", { query, limit });
