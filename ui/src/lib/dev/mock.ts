// 개발 전용: Tauri 밖(일반 브라우저)에서 `npm run dev`를 열었을 때 IPC를 가짜 데이터로 대신합니다.
// 프로덕션 번들에는 들어가지 않습니다(main.ts에서 import.meta.env.DEV일 때만 동적 import).
//   ?n=1000  항목 수 (기본 40)    ?n=0  빈 갤러리
import { mockIPC } from "@tauri-apps/api/mocks";
import type { Page, ShotDto } from "../types";

const HOUR = 3_600_000;

function thumb(i: number): string {
  const hue = (i * 47) % 360;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="200">
    <rect width="320" height="200" fill="hsl(${hue} 30% 92%)"/>
    <rect x="16" y="16" width="288" height="26" rx="4" fill="hsl(${hue} 25% 80%)"/>
    <rect x="16" y="56" width="180" height="10" rx="3" fill="hsl(${hue} 15% 70%)"/>
    <rect x="16" y="74" width="240" height="10" rx="3" fill="hsl(${hue} 15% 70%)"/>
    <rect x="16" y="92" width="120" height="10" rx="3" fill="hsl(${hue} 15% 70%)"/></svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

export function installMock(params: URLSearchParams) {
  const n = Number(params.get("n") ?? 40);
  const now = Date.now();
  const shots: ShotDto[] = Array.from({ length: n }, (_, k) => {
    const id = n - k;
    const createdAt = now - k * 5 * HOUR - (k % 3) * 60_000;
    return {
      id,
      path: `C:/Users/me/Pictures/Screenshots/스크린샷 ${id}.png`,
      fileName: `스크린샷 ${id}.png`,
      createdAt,
      width: k % 4 === 0 ? 2560 : 1920,
      height: k % 4 === 0 ? 1440 : 1080,
      format: "png",
      thumbPath: k === 1 ? null : thumb(id), // 하나는 스켈레톤 상태
      usedAt: null,
      isNew: k < 3,
    };
  });

  mockIPC(
    (cmd, args) => {
      if (cmd === "list_shots") {
        const { cursor, limit } = args as { cursor: number | null; limit: number };
        const start = cursor === null ? 0 : shots.findIndex((s) => s.id === cursor) + 1;
        const items = shots.slice(start, start + limit);
        const more = start + limit < shots.length;
        return { items, nextCursor: more ? (items.at(-1)?.id ?? null) : null } satisfies Page<ShotDto>;
      }
      if (cmd === "app_version") return "0.0.0-dev";
      return null;
    },
    { shouldMockEvents: true },
  );
  // 썸네일 경로가 이미 data: URL이므로 그대로 씁니다.
  const internals = (window as unknown as { __TAURI_INTERNALS__: { convertFileSrc: (p: string) => string } })
    .__TAURI_INTERNALS__;
  internals.convertFileSrc = (p) => p;
}
