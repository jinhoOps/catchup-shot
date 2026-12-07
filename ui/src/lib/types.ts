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
