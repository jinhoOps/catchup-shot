// Rust `catchup_core`의 DTO와 같은 모양을 유지합니다 (CLAUDE.md §5).

export interface ShotDto {
  id: number;
  path: string;
  fileName: string;
  /** unix ms */
  createdAt: number;
  width: number | null;
  height: number | null;
  format: string | null;
  thumbPath: string | null;
  usedAt: number | null;
  /** 사용하지 않았고 24시간 이내인지. 갤러리 배지는 없앴고(DESIGN.md §6-1), 백엔드 판정만 남아 있습니다. */
  isNew: boolean;
  /** 검색 결과에서만: 검색어가 들어 있는 OCR 문구 한 줄. 목록과 이벤트에서는 null */
  snippet: string | null;
  /** WebP로 옮기면 잃는 색 정보(ICC 프로필, HDR 등)가 있는 PNG. 카드에 "ICC" 표시를 답니다. */
  colorProfile: boolean;
  /** 내용이 바뀌면 달라지는 값. 같은 경로 썸네일을 덮어쓴 뒤 캐시를 피하는 쿼리로 씁니다. */
  contentRev: number;
}


/** Rust `catchup_core::Settings` (camelCase). */
export interface Settings {
  watchFolders: string[];
  galleryHotkey: string;
  pasteLatestHotkey: string;
  /** 영역 캡처 전역 단축키(기본 Alt+Shift+S, 비어 있으면 끔) */
  captureHotkey: string;
  galleryIdleDestroySecs: number;
  webpOptIn: boolean;
  copyWebpAsPng: boolean;
  miniPopup: boolean;
  miniPopupThumbnail: boolean;
  organizeByDate: boolean;
  dateFolderFormat: string;
  watchSubfolders: boolean;
  ocrEnabled: boolean;
  /** 배터리·절전 모드일 때 OCR을 줄이거나 멈춤 (하위 호환용, 두 옵션과 동기화) */
  batterySaver: boolean;
  ocrThrottleOnBattery: boolean;
  ocrPauseOnBatterySaver: boolean;
  /** 시작할 때 새 버전 확인(24시간에 한 번까지, 기본 true) */
  autoUpdateCheck: boolean;
  /** 앱 실행 중 시스템 트레이 아이콘 표시(기본 true) */
  showTrayIcon: boolean;
  /** 클립보드 이미지 자동 저장(기본 false) */
  clipboardCapture: boolean;
  /** 첫 실행 온보딩 완료 여부(기본 false) */
  onboardingDone: boolean;
}

/** 전역 단축키별 등록 오류(`get_hotkey_errors`). */
export interface HotkeyErrors {
  gallery: string | null;
  pasteLatest: string | null;
  capture: string | null;
}

/** Windows 설정 하나의 점검 결과. `on`/`off`는 그 Windows 설정의 켜짐 여부입니다. */
export type SystemCheckState = "on" | "off" | "unknown";

/** Windows 시스템 옵션 점검(`get_system_checks`). */
export interface SystemChecks {
  /** "PrtSc 키로 캡처 도구 열기". 켜져 있으면 PrtSc 한 번에 캡처 도구가 뜹니다. */
  printScreenSnipping: SystemCheckState;
  /** Windows 전역 알림. */
  notifications: SystemCheckState;
}

/** `open_system_settings`가 여는 Windows 설정 화면(허용 목록). */
export type SystemSettingsPage = "ms-settings:easeofaccess-keyboard" | "ms-settings:notifications";

/** 폴더 루트에 정리되지 않고 남은 스크린샷 수(`get_organize_stats`). */
export interface OrganizeStats {
  unorganized: number;
}

/** 기존 스크린샷 일괄 정리 결과(`organize_existing_shots`). */
export interface OrganizeResult {
  moved: number;
  failed: number;
}

/** `webp-batch:progress` 이벤트 페이로드. */
export interface WebpBatchProgress {
  done: number;
  total: number;
}

/** 기존 PNG 일괄 WebP 변환 결과(`convert_existing_webp`). */
export interface WebpBatchResult {
  converted: number;
  skipped: number;
  failed: number;
  savedBytes: number;
}

/** Rust `catchup_core::OcrLanguageDto` (`get_ocr_languages`). */
export interface OcrLanguage {
  tag: string;
  installed: boolean;
  /** Windows 표시 언어(주 언어)에 해당하는 언어. 이 팩은 지우지 못합니다. */
  primary: boolean;
}

/** `ocr-install:progress` 이벤트 페이로드(설치·삭제 공용). */
export interface OcrInstallProgress {
  tag: string;
  percent: number | null;
}

/** `editor:open` 이벤트 페이로드. */
export interface EditorOpenPayload {
  id: number;
}

/** 편집 화면 OCR 단어 좌표(`recognize_shot_text`). */
export interface OcrWord {
  text: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 편집 화면 OCR 한 줄(`recognize_shot_text`). */
export interface OcrLine {
  text: string;
  words: OcrWord[];
}

/** Rust `catchup_core::UpdateInfoDto` (`check_update`, `update:available`). */
export interface UpdateInfo {
  /** "0.2.0" (앞의 v 없이) */
  version: string;
  notes: string | null;
}

/** Rust `catchup_core::WatchFolderDto`. */
export interface WatchFolder {
  path: string;
  isDefault: boolean;
  accessible: boolean;
}

/** Rust `catchup_core::WebpStatsDto` (`get_webp_stats`). */
export interface WebpStats {
  /** WebP로 바꾼 장 수 */
  converted: number;
  /** 줄인 저장 공간(바이트) */
  savedBytes: number;
  /** 아직 바꾸지 않은 PNG 장 수 */
  pending: number;
}

/** Rust `catchup_core::OcrStatsDto` (`get_ocr_stats`). */
export interface OcrStats {
  /** 전체 스크린샷 장 수 */
  total: number;
  /** 글자 읽기를 끝낸 장 수 */
  done: number;
  /** 아직 글자 읽기를 기다리는 장 수 */
  pending: number;
}

export interface Page<T> {
  items: T[];
  /** 다음 요청에 넘길 마지막 항목 id */
  nextCursor: number | null;
}

/** `index:progress`: OCR(글자 읽기) 진행률. 대기열이 비면 done === total. */
export interface IndexProgress {
  done: number;
  total: number;
}

export interface ShotRemoved {
  id: number;
}

export const EVENTS = {
  shotNew: "shot:new",
  shotUpdated: "shot:updated",
  shotRemoved: "shot:removed",
  indexProgress: "index:progress",
  updateAvailable: "update:available",
  ocrInstallProgress: "ocr-install:progress",
  editorOpen: "editor:open",
  webpBatchProgress: "webp-batch:progress",
} as const;
