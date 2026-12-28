// 개발 전용: Tauri 밖(일반 브라우저)에서 `npm run dev`를 열었을 때 IPC를 가짜 데이터로 대신합니다.
// 프로덕션 번들에는 들어가지 않습니다(main.ts에서 import.meta.env.DEV일 때만 동적 import).
//   ?n=1000  항목 수 (기본 40)    ?n=0  빈 갤러리    ?fail=1  copy_png/reveal/start_drag가 에러를 냄
//   설정 창: ?bad=1  접근할 수 없는 폴더 예시    ?fail=1  set_settings/set_launch_at_login가 에러를 냄
//            ?update=1  새 버전(v0.3.0)을 찾은 상태로 시작    ?update=fail  업데이트 확인이 에러를 냄
//            ?hotkey=conflict  단축키 충돌    ?clipboard=1  클립보드 캡처 켜짐
//            ?ocrfail=1  OCR 언어 설치·삭제 실패    ?ocrcancel=1  OCR 언어 설치·삭제 UAC 취소
//   ?demo=1  README 이미지용: 실제 화면 같은 썸네일·OCR 글자(dev/showcase.ts), 스켈레톤 없음
// 미니 팝업(popup.html) 전용:
//   ?mode=update&update=1  업데이트 팝업    &blocked=1  편집 창이 열려 있어 설치가 막힘
// 검색: ?ocr=1  가짜 OCR 진행(index:progress) 약 20초    ?searchfail=1  search가 에러를 냄 (search/mock.ts)
//   ?thumb=late  최신 항목의 썸네일이 1.2초 뒤에 shot:updated로 옴    ?live=5  5초마다 새 스크린샷(shot:new)
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { searchMock } from "../search/mock";
import { settingsMock } from "../settings/mock";
import { sceneAt, scenePng, sceneThumb } from "./showcase";
import { version as APP_VERSION } from "../../../package.json";
import { EVENTS, type OcrLine, type Page, type ShotDto } from "../types";

const HOUR = 3_600_000;

/** 실제 커맨드처럼 잠깐 뒤에 끝나게 합니다. */
const DELAY_MS: Record<string, number> = { copy_png: 150, copy_original: 120, reveal: 80, start_drag: 0 };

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

/** 영역 캡처용 가짜 화면: 창 크기에 맞춘 바탕과 창 하나. */
function sampleFrame(): ArrayBuffer {
  const width = Math.round(window.innerWidth * window.devicePixelRatio);
  const height = Math.round(window.innerHeight * window.devicePixelRatio);
  const ctx = new OffscreenCanvas(width, height).getContext("2d")!;
  ctx.fillStyle = "#5B7C99";
  ctx.fillRect(0, 0, width, height);
  ctx.fillStyle = "#FFFFFF";
  ctx.fillRect(width * 0.15, height * 0.12, width * 0.7, height * 0.7);
  ctx.fillStyle = "#231C1A";
  ctx.font = `${Math.round(height / 28)}px sans-serif`;
  for (let i = 0; i < 9; i += 1) ctx.fillText(`영역 캡처 샘플 화면 ${i + 1}번째 줄`, width * 0.19, height * (0.2 + i * 0.065));
  const out = new Uint8Array(8 + width * height * 4);
  const view = new DataView(out.buffer);
  view.setUint32(0, width, true);
  view.setUint32(4, height, true);
  out.set(ctx.getImageData(0, 0, width, height).data, 8);
  return out.buffer;
}

async function samplePngBuffer(id: number): Promise<ArrayBuffer> {
  const canvas = document.createElement("canvas");
  canvas.width = 960;
  canvas.height = 600;
  const ctx = canvas.getContext("2d");
  if (ctx) {
    ctx.fillStyle = "#FBFAF9";
    ctx.fillRect(0, 0, 960, 600);
    ctx.fillStyle = "#FFFFFF";
    ctx.fillRect(48, 48, 864, 504);
    ctx.strokeStyle = "#EAE5E1";
    ctx.lineWidth = 2;
    ctx.strokeRect(48, 48, 864, 504);
    ctx.fillStyle = "#D63A24";
    ctx.beginPath();
    ctx.arc(112, 112, 26, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#231C1A";
    ctx.font = "bold 28px sans-serif";
    ctx.fillText(`Catchup 스크린샷 #${id}`, 160, 122);
    ctx.fillStyle = "#6B615D";
    ctx.font = "20px sans-serif";
    ctx.fillText("편집기 미리보기용 샘플 이미지 (펜 · 형광펜 · 모자이크 · 자르기)", 160, 176);
  }
  const blob = await new Promise<Blob>((resolve, reject) => {
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("mock png failed"))), "image/png");
  });
  return blob.arrayBuffer();
}

export function installMock(params: URLSearchParams) {
  const n = Number(params.get("n") ?? 40);
  const fail = params.get("fail") === "1";
  const demo = params.get("demo") === "1";
  const now = Date.now();
  const shots: ShotDto[] = Array.from({ length: n }, (_, k) => {
    const id = n - k;
    const createdAt = now - k * 5 * HOUR - (k % 3) * 60_000;
    return {
      id,
      path: `C:/Users/me/Pictures/Screenshots/스크린샷 ${id}.png`,
      fileName: `스크린샷 ${id}.png`,
      createdAt,
      width: demo ? sceneAt(k).width : k % 4 === 0 ? 2560 : 1920,
      height: demo ? sceneAt(k).height : k % 4 === 0 ? 1440 : 1080,
      format: "png",
      thumbPath: demo ? sceneThumb(sceneAt(k)) : k === 1 ? null : thumb(id), // 하나는 스켈레톤 상태
      usedAt: null,
      isNew: k < 3,
      snippet: null,
      colorProfile: k % 7 === 2,
      contentRev: k,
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
  const searchCmds = searchMock(shots, params, demo ? (k) => sceneAt(k).lines : undefined);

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
      if (cmd === "open_editor") {
        const { id } = args as { id: number };
        console.info("[mock] open_editor", id);
        await emit(EVENTS.editorOpen, { id });
        return null;
      }
      if (cmd === "get_shot") {
        const { id } = args as { id: number };
        const shot = shots.find((s) => s.id === id) ?? shots[0];
        if (!shot) throw "목록에서 사라진 스크린샷이에요";
        return { ...shot };
      }
      if (cmd === "get_shot_image") {
        const { id } = args as { id: number };
        if (demo) return scenePng(sceneAt(Math.max(0, shots.findIndex((s) => s.id === id))));
        return samplePngBuffer(id);
      }
      if (cmd === "save_edited_image") {
        const name = "Edited 2026-12-08 110500.png";
        console.info("[mock] save_edited_image ->", name);
        return name;
      }
      if (cmd === "save_edited_image_as") {
        if (params.get("saveas") === "cancel") {
          console.info("[mock] save_edited_image_as -> cancelled");
          return null;
        }
        const path = "C:/Users/me/Desktop/Edited-custom.png";
        console.info("[mock] save_edited_image_as ->", path);
        return path;
      }
      if (cmd === "reveal_edited" || cmd === "reveal_edited_path") {
        console.info(`[mock] ${cmd}`, args);
        return null;
      }
      if (cmd === "get_capture_frame") return sampleFrame();
      if (cmd === "show_capture") return null;
      if (cmd === "save_capture") {
        console.info("[mock] save_capture");
        return "Screenshot 2026-01-01 090000.png";
      }
      if (cmd === "copy_edited_image") {
        console.info("[mock] copy_edited_image");
        return null;
      }
      if (cmd === "copy_text") {
        const { text } = args as { text: string };
        console.info("[mock] copy_text", text);
        return null;
      }
      if (cmd === "get_index_progress") return null;
      if (cmd === "copy_shot_text") {
        console.info("[mock] copy_shot_text", args);
        return null;
      }
      if (cmd === "trash_shots") {
        const { ids } = args as { ids: number[] };
        for (const id of ids) {
          const idx = shots.findIndex((s) => s.id === id);
          if (idx >= 0) {
            shots.splice(idx, 1);
            await emit(EVENTS.shotRemoved, { id });
          }
        }
        return null;
      }
      if (cmd === "recognize_shot_text") {
        const { id } = args as { id: number };
        return [
          {
            text: `Catchup 스크린샷 #${id}`,
            words: [
              { text: "Catchup", x: 160, y: 96, width: 120, height: 32 },
              { text: "스크린샷", x: 288, y: 96, width: 112, height: 32 },
              { text: `#${id}`, x: 408, y: 96, width: 52, height: 32 },
            ],
          },
          {
            text: "편집기 미리보기용 샘플 이미지",
            words: [
              { text: "편집기", x: 160, y: 154, width: 64, height: 24 },
              { text: "미리보기용", x: 232, y: 154, width: 100, height: 24 },
              { text: "샘플", x: 340, y: 154, width: 44, height: 24 },
              { text: "이미지", x: 392, y: 154, width: 64, height: 24 },
            ],
          },
        ] satisfies OcrLine[];
      }
      if (cmd === "hide_gallery") {
        console.info("[mock] hide_gallery");
        return null;
      }
      if (cmd === "get_app_version") return demo ? APP_VERSION : "0.0.0-dev";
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
        colorProfile: false,
        contentRev: id,
      };
      shots.unshift(shot);
      void emit(EVENTS.shotNew, { ...shot }).then(() => lateThumb(shot, 600));
    }, every * 1000);
  }
}
