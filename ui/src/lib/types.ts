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
  /** 새 항목 배지 표시 여부 (사용하지 않았고 24시간 이내) */
  isNew: boolean;
}

/** Rust `catchup_core::Settings` (camelCase). */
export interface Settings {
  watchFolders: string[];
  galleryHotkey: string;
  galleryIdleDestroySecs: number;
  webpOptIn: boolean;
  miniPopup: boolean;
}

/** Rust `catchup_core::WatchFolderDto`. */
export interface WatchFolder {
  path: string;
  isDefault: boolean;
  accessible: boolean;
}

export interface Page<T> {
  items: T[];
  /** 다음 요청에 넘길 마지막 항목 id */
  nextCursor: number | null;
}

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
} as const;
