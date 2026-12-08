// 개발 전용: Tauri 밖(일반 브라우저)에서 `npm run dev`를 열었을 때 IPC를 가짜 데이터로 대신합니다.
// 프로덕션 번들에는 들어가지 않습니다(main.ts에서 import.meta.env.DEV일 때만 동적 import).
//   ?n=1000  항목 수 (기본 40)    ?n=0  빈 갤러리    ?fail=1  copy_png/reveal/start_drag가 에러를 냄
//   설정 창: ?bad=1  접근할 수 없는 폴더 예시    ?fail=1  set_settings/set_launch_at_login가 에러를 냄
//            ?update=1  새 버전(v0.2.0)을 찾은 상태로 시작    ?update=fail  업데이트 확인이 에러를 냄
//            ?hotkey=conflict  단축키 충돌    ?clipboard=1  클립보드 캡처 켜짐
//            ?ocrfail=1  OCR 언어 설치 실패    ?ocrcancel=1  OCR 언어 설치 UAC 취소
// 미니 팝업(popup.html) 전용:
// 검색: ?ocr=1  가짜 OCR 진행(index:progress) 약 20초    ?searchfail=1  search가 에러를 냄 (search/mock.ts)
//   ?thumb=late  최신 항목의 썸네일이 1.2초 뒤에 shot:updated로 옴    ?live=5  5초마다 새 스크린샷(shot:new)
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { searchMock } from "../search/mock";
import { settingsMock } from "../settings/mock";
import { EVENTS, type Page, type ShotDto } from "../types";

const HOUR = 3_600_000;

/** 실제 커맨드처럼 잠깐 뒤에 끝나게 합니다. */
const DELAY_MS: Record<string, number> = { copy_png: 150, reveal: 80, start_drag: 0 };

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** 실제 끌기(DoDragDrop)처럼 버튼을 놓을 때까지 기다립니다. 10초 뒤에는 그냥 끝냅니다. */
const untilRelease = () =>
  new Promise<void>((resolve) => {
    const done = () => {
      window.removeEventListener("pointerup", done, true);
      window.removeEventListener("pointercancel", done, true);
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(done, 10_000);
    window.addEventListener("pointerup", done, true);
    window.addEventListener("pointercancel", done, true);
  });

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
  const fail = params.get("fail") === "1";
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
      snippet: null,
    };
  });

  // 사용한 항목은 usedAt이 생기고 isNew가 꺼집니다(백엔드의 shot:updated를 흉내 냄).
  async function markUsed(id: number) {
    const shot = shots.find((s) => s.id === id);
    if (!shot) throw "원본을 찾을 수 없어요";
    shot.usedAt = Date.now();
    shot.isNew = false;
    await emit(EVENTS.shotUpdated, { ...shot });
  }

  // 설정 창 커맨드(get/set_settings, 폴더, 자동 실행)는 settings/mock.ts에 있습니다.
  const settingsCmds = settingsMock(params);
  const searchCmds = searchMock(shots, params);

  mockIPC(
    async (cmd, args) => {
      const settingsCmd = settingsCmds[cmd];
      if (settingsCmd) return settingsCmd(args);
      const searchCmd = searchCmds[cmd];
      if (searchCmd) return searchCmd(args);
      if (cmd in DELAY_MS) {
        const { id } = args as { id: number };
        await (cmd === "start_drag" ? untilRelease() : sleep(DELAY_MS[cmd] ?? 0));
        if (fail) throw "원본을 찾을 수 없어요";
        if (cmd !== "reveal") await markUsed(id);
        console.info(`[mock] ${cmd}`, id);
        return null;
      }
      if (cmd === "list_shots") {
        const { cursor, limit } = args as { cursor: number | null; limit: number };
        const start = cursor === null ? 0 : shots.findIndex((s) => s.id === cursor) + 1;
        const items = shots.slice(start, start + limit);
        const more = start + limit < shots.length;
        return { items, nextCursor: more ? (items.at(-1)?.id ?? null) : null } satisfies Page<ShotDto>;
      }
      if (cmd === "hide_gallery") {
        console.info("[mock] hide_gallery");
        return null;
      }
      if (cmd === "get_app_version") return "0.0.0-dev";
      return null;
    },
    { shouldMockEvents: true },
  );
  // 썸네일 경로가 이미 data: URL이므로 그대로 씁니다.
  const internals = (window as unknown as { __TAURI_INTERNALS__: { convertFileSrc: (p: string) => string } })
    .__TAURI_INTERNALS__;
  internals.convertFileSrc = (p) => p;

  if (location.pathname.endsWith("/popup.html")) installPopupMock(shots, params);
}

/** 미니 팝업: 포커스 이벤트, 늦게 오는 썸네일, 연달아 들어오는 새 스크린샷을 흉내 냅니다. */
function installPopupMock(shots: ShotDto[], params: URLSearchParams) {
  // 실제 팝업은 포커스 없이 뜨고, 사용자가 누르면 그때 포커스를 얻습니다. 브라우저 탭은 열리자마자
  // 포커스를 받기도 하므로, 처음 누르기 전의 focus/blur는 보내지 않습니다.
  let touched = false;
  window.addEventListener(
    "pointerdown",
    () => {
      if (!touched) void emit("tauri://focus");
      touched = true;
    },
    true,
  );
  window.addEventListener("focus", () => void (touched && emit("tauri://focus")));
  window.addEventListener("blur", () => void (touched && emit("tauri://blur")));

  const lateThumb = async (shot: ShotDto, ms: number) => {
    const path = thumb(shot.id);
    shot.thumbPath = null;
    await sleep(ms);
    shot.thumbPath = path;
    await emit(EVENTS.shotUpdated, { ...shot });
  };

  const latest = shots[0];
  if (latest && params.get("thumb") === "late") void lateThumb(latest, 1200);

  const every = Number(params.get("live") ?? 0);
  if (every > 0) {
    setInterval(() => {
      const prev = shots[0];
      const id = (prev?.id ?? 0) + 1;
      const shot: ShotDto = {
        id,
        path: `C:/Users/me/Pictures/Screenshots/스크린샷 ${id}.png`,
        fileName: `스크린샷 ${id}.png`,
        createdAt: Date.now(),
        width: id % 2 ? 2560 : 1920,
        height: id % 2 ? 1440 : 1080,
        format: "png",
        thumbPath: null,
        usedAt: null,
        isNew: true,
        snippet: null,
      };
      shots.unshift(shot);
      void emit(EVENTS.shotNew, { ...shot }).then(() => lateThumb(shot, 600));
    }, every * 1000);
  }
}
