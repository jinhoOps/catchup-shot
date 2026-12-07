import type { DayGroup } from "./format";

/** 갤러리 그리드의 열 수 (DESIGN.md §6-1 "4열 썸네일 그리드") */
export const COLS = 4;

export type NavKey = "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight";

/**
 * 날짜 그룹을 하나로 이어 붙인 목록에서 화살표 키가 가리킬 다음 항목의 id.
 * ←/→는 이어진 목록에서 한 칸, ↑/↓는 화면에 보이는 줄 기준으로 같은 열(줄이 짧으면 마지막 칸)로 갑니다.
 * 선택이 없으면 ↓/→가 첫 항목을 고릅니다. 움직일 곳이 없으면 현재 id를 그대로 돌려줍니다.
 */
export function nextId(groups: DayGroup[], current: number | null, key: NavKey): number | null {
  // 화면 줄마다 [시작 인덱스, 길이]
  const ids: number[] = [];
  const rows: { start: number; len: number }[] = [];
  for (const g of groups) {
    for (let i = 0; i < g.items.length; i += COLS) {
      rows.push({ start: ids.length + i, len: Math.min(COLS, g.items.length - i) });
    }
    for (const s of g.items) ids.push(s.id);
  }
  const at = (i: number) => ids[i] ?? null;

  const pos = current === null ? -1 : ids.indexOf(current);
  if (pos < 0) return key === "ArrowDown" || key === "ArrowRight" ? at(0) : null;

  switch (key) {
    case "ArrowLeft":
      return at(Math.max(0, pos - 1));
    case "ArrowRight":
      return at(Math.min(ids.length - 1, pos + 1));
    case "ArrowUp":
    case "ArrowDown": {
      const r = rows.findIndex((row) => pos < row.start + row.len);
      const row = rows[r];
      const target = rows[key === "ArrowUp" ? r - 1 : r + 1];
      if (!row || !target) return current;
      return at(target.start + Math.min(pos - row.start, target.len - 1));
    }
  }
}
