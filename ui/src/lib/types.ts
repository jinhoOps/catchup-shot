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
}

/** Rust `catchup_core::Settings` (camelCase). */
export interface Settings {
  watchFolders: string[];
  galleryHotkey: string;
  galleryIdleDestroySecs: number;
  webpOptIn: boolean;
  miniPopup: boolean;
  /** 배터리·절전 모드일 때 OCR을 줄이거나 멈춤 (기본 true) */
  batterySaver: boolean;
  /** 시작할 때 새 버전 확인(24시간에 한 번까지, 기본 true) */
  autoUpdateCheck: boolean;
  /** 클립보드 이미지 자동 저장(기본 false) */
  clipboardCapture: boolean;
  /** 첫 실행 온보딩 완료 여부(기본 false) */
  onboardingDone: boolean;
}

/** Rust `catchup_core::OcrLanguageDto` (`get_ocr_languages`). */
export interface OcrLanguage {
  tag: string;
  installed: boolean;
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
} as const;
