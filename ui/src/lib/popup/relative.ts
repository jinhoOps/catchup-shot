import { timeLabel } from "../format";
import { ko } from "../i18n/ko";

const MINUTE_MS = 60_000;

/** "방금 전" / "5분 전" / 한 시간이 넘으면 시각("오후 3:12"). */
export function relativeTime(ms: number, now = Date.now()): string {
  const diff = Math.max(0, now - ms);
  if (diff < MINUTE_MS) return ko.popup.justNow;
  if (diff < 60 * MINUTE_MS) return ko.popup.minutesAgo(Math.floor(diff / MINUTE_MS));
  return timeLabel(ms);
}

/** 새로 들어온 `next`가 지금 보여 주는 `current`보다 최신인지(최신순 정렬과 같은 기준). */
export function isNewer(next: { id: number; createdAt: number }, current: { id: number; createdAt: number }) {
  return next.createdAt > current.createdAt || (next.createdAt === current.createdAt && next.id > current.id);
}
