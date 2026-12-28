import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { HotkeyErrors, IndexProgress, OcrLine, Page, Settings, ShotDto, WatchFolder, WebpStats } from "./types";

export const listShots = (cursor: number | null, limit: number) =>
  invoke<Page<ShotDto>>("list_shots", { cursor, limit });

/** 진행 중인 OCR 진행률(읽는 중이 아니면 null). 창을 새로 만들었을 때 첫 표시용. */
export const getIndexProgress = () => invoke<IndexProgress | null>("get_index_progress");

export const hideGallery = () => invoke<void>("hide_gallery");

/** 썸네일 파일 경로를 asset 프로토콜 URL로 바꿉니다(scope는 썸네일 폴더로 제한됨). */
/** `rev`(ShotDto.contentRev)를 쿼리로 붙여, 같은 경로의 썸네일이 새로 만들어지면 WebView가 다시 읽게 합니다. */
export const thumbUrl = (path: string, rev = 0) => `${convertFileSrc(path)}?v=${rev}`;

/** 카드를 끌기 시작할 때(버튼이 눌린 채로) 호출합니다. 놓거나 취소하면 돌아옵니다. */
export const startDrag = (id: number) => invoke<void>("start_drag", { id });
/** 여러 장을 한 번에 끕니다. 놓거나 취소할 때까지 기다립니다. */
export const startDragMany = (ids: number[]) => invoke<void>("start_drag_many", { ids });
/** 여러 장을 파일로 클립보드에 넣습니다(탐색기·메신저에 붙여 넣기). */
export const copyShotFiles = (ids: number[]) => invoke<void>("copy_shot_files", { ids });

/** 원본을 PNG로 클립보드에 복사합니다. */
export const copyPng = (id: number) => invoke<void>("copy_png", { id });

/** 원본 파일을 그대로 클립보드에 복사합니다. */
export const copyOriginal = (id: number) => invoke<void>("copy_original", { id });

/** 선택한 텍스트를 클립보드에 복사합니다. */
export const copyText = (text: string) => invoke<void>("copy_text", { text });

/** 편집 창에 보이는 그대로 OCR 글자 전체를 클립보드에 복사합니다. */
export const copyShotText = (id: number) => invoke<void>("copy_shot_text", { id });

/** 탐색기에서 원본 파일을 선택한 채로 폴더를 엽니다. */
export const reveal = (id: number) => invoke<void>("reveal", { id });

/** 원본을 휴지통으로 보내고 목록에서 뺍니다(휴지통에서 되살릴 수 있음). 최대 200장. */
export const trashShots = (ids: number[]) => invoke<void>("trash_shots", { ids });

/** 편집 창 텍스트 선택용 OCR 단어 좌표 목록을 읽습니다. */
export const recognizeShotText = (id: number) => invoke<OcrLine[]>("recognize_shot_text", { id });

/** 설정 창을 엽니다(트레이 메뉴 "설정…"과 같음). */
export const openSettings = () => invoke<void>("open_settings");

/** 간단 스크린샷 편집 창을 엽니다. */
export const openEditor = (id: number) => invoke<void>("open_editor", { id });

/** 편집 창에서 스크린샷 한 건의 메타데이터를 가져옵니다. */
export const getShot = (id: number) => invoke<ShotDto>("get_shot", { id });

/**
 * raw IPC 응답을 바이트로 맞춥니다. 보통은 `ArrayBuffer`지만, WebView에서 IPC `fetch`가 한 번이라도
 * 실패하면 Tauri가 그 창을 `postMessage`로 전환하고 이후 raw 응답을 숫자 배열로 돌려줍니다.
 */
export function ipcBytes(value: unknown): Uint8Array<ArrayBuffer> {
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    return Uint8Array.from(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
  }
  if (Array.isArray(value)) return Uint8Array.from(value as number[]);
  throw new Error("unexpected binary IPC payload");
}

/** 편집 창에서 원본 이미지 바이트를 가져옵니다. */
export const getShotImage = (id: number) =>
  invoke<unknown>("get_shot_image", { id }).then(ipcBytes);

/** 편집한 PNG를 Catchup 폴더에 새 파일로 저장하고 파일 이름을 돌려줍니다. */
export const saveEditedImage = (pngBytes: ArrayBuffer | Uint8Array) =>
  invoke<string>("save_edited_image", pngBytes);

/** 편집한 PNG를 사용자가 고른 경로에 저장하고 경로를 돌려줍니다. 취소하면 null. */
export const saveEditedImageAs = (pngBytes: ArrayBuffer | Uint8Array, shotId?: number) =>
  invoke<string | null>(
    "save_edited_image_as",
    pngBytes,
    shotId !== undefined ? { headers: { "x-shot-id": String(shotId) } } : undefined,
  );

/** 편집 창이 저장한 파일(saveEditedImage가 돌려준 이름)을 탐색기에서 선택한 채로 엽니다. */
export const revealEdited = (name: string) => invoke<void>("reveal_edited", { name });

/** saveEditedImageAs로 저장한 파일을 탐색기에서 선택한 채로 엽니다. */
export const revealEditedPath = (path: string) => invoke<void>("reveal_edited_path", { path });

/** 편집한 PNG를 파일 저장 없이 클립보드에 복사합니다. */
export const copyEditedImage = (pngBytes: ArrayBuffer | Uint8Array) =>
  invoke<void>("copy_edited_image", pngBytes);

/** 영역 캡처 창이 덮을 얼린 화면(너비·높이 u32 LE + RGBA). 한 번만 가져올 수 있습니다. */
export const getCaptureFrame = () => invoke<unknown>("get_capture_frame").then(ipcBytes);

/** 얼린 화면을 다 그린 영역 캡처 창을 보이게 합니다. */
export const showCapture = () => invoke<void>("show_capture");

/** 영역 캡처 PNG를 Windows 기본 스크린샷 폴더에 저장하고 파일 이름을 돌려줍니다. */
export const saveCapture = (pngBytes: ArrayBuffer | Uint8Array) => invoke<string>("save_capture", pngBytes);

/** 허용된 프로젝트 저장소 링크만 기본 브라우저로 엽니다. */
export const openUrl = (url: string) => invoke<void>("open_url", { url });

export const getSettings = () => invoke<Settings>("get_settings");

/** 저장하고 바로 적용합니다(감시 폴더·단축키·클립보드 캡처 변경 포함). 저장된 설정을 돌려줍니다. */
export const setSettings = (settings: Settings) => invoke<Settings>("set_settings", { settings });

/** 시작 시(또는 재등록 시) 남은 전역 단축키별 오류. */
export const getHotkeyErrors = () => invoke<HotkeyErrors>("get_hotkey_errors");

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
