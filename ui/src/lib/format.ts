import { ko } from "./i18n/ko";
import type { ShotDto } from "./types";

const DAY_MS = 86_400_000;

const dayFormat = new Intl.DateTimeFormat("ko-KR", {
  month: "long",
  day: "numeric",
  weekday: "long",
});
const timeFormat = new Intl.DateTimeFormat("ko-KR", {
  hour: "numeric",
  minute: "2-digit",
});

function startOfDay(ms: number): number {
  const d = new Date(ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

export interface DayGroup {
  key: number;
  label: string;
  isToday: boolean;
  items: ShotDto[];
}

/** 최신순 목록을 날짜별로 묶습니다: 오늘 / 어제 / "12월 3일 수요일". */
export function groupByDay(shots: ShotDto[], now = Date.now()): DayGroup[] {
  const today = startOfDay(now);
  const groups: DayGroup[] = [];
  for (const shot of shots) {
    const key = startOfDay(shot.createdAt);
    let group = groups.at(-1);
    if (!group || group.key !== key) {
      const label =
        key === today ? ko.today : key === today - DAY_MS ? ko.yesterday : dayFormat.format(key);
      group = { key, label, isToday: key === today, items: [] };
      groups.push(group);
    }
    group.items.push(shot);
  }
  return groups;
}

export const timeLabel = (ms: number) => timeFormat.format(ms);

export const resolution = (shot: ShotDto) =>
  shot.width && shot.height ? `${shot.width}×${shot.height}` : "";

/** 최신순(createdAt desc, id desc)을 유지하며 넣을 위치. */
export function insertionIndex(shots: ShotDto[], shot: ShotDto): number {
  const i = shots.findIndex(
    (s) => s.createdAt < shot.createdAt || (s.createdAt === shot.createdAt && s.id < shot.id),
  );
  return i === -1 ? shots.length : i;
}
