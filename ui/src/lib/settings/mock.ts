// 개발 전용: 설정 창 IPC의 가짜 구현. dev/mock.ts가 부릅니다(프로덕션 번들에 들어가지 않음).
//   ?bad=1   기본 폴더 + 접근할 수 없는 폴더 하나로 시작    ?fail=1  저장 커맨드가 에러를 냄
import { mockWindows } from "@tauri-apps/api/mocks";
import type { Settings, WatchFolder } from "../types";
import { samePath } from "./folders";

const DEFAULT_FOLDER = "C:\\Users\\me\\Pictures\\Screenshots";
const BAD_FOLDER = "E:\\USB\\예전 캡처";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** 현재 페이지에 맞는 창 라벨(getCurrentWindow()가 쓰는 metadata)을 채웁니다. */
function mockCurrentWindow() {
  const page = location.pathname.split("/").pop() ?? "";
  const label = page.startsWith("settings") ? "settings" : page.startsWith("popup") ? "popup" : "gallery";
  const internals = (window as unknown as { __TAURI_INTERNALS__?: { metadata?: unknown } }).__TAURI_INTERNALS__;
  if (!internals?.metadata) mockWindows(label);
}

/** 설정 관련 커맨드 이름 → 처리 함수. */
export function settingsMock(params: URLSearchParams): Record<string, (args: unknown) => unknown> {
  const fail = params.get("fail") === "1";
  mockCurrentWindow();

  let settings: Settings = {
    watchFolders: params.get("bad") === "1" ? [DEFAULT_FOLDER, BAD_FOLDER] : [],
    galleryHotkey: "Ctrl+Alt+S",
    galleryIdleDestroySecs: 300,
    webpOptIn: params.get("webp") === "1",
    miniPopup: true,
    batterySaver: true,
    autoUpdateCheck: true,
  };
  let launchAtLogin = false;
  // ?webp=1  이미 몇 장 바꾼 상태로 시작
  const webpStats = params.get("webp") === "1"
    ? { converted: 12, savedBytes: 3_565_158, pending: 3 }
    : { converted: 0, savedBytes: 0, pending: 248 };
  let picked = 0;

  const failIfAsked = () => {
    if (fail) throw "설정 파일에 쓰지 못했어요";
  };

  return {
    get_settings: () => structuredClone(settings),
    set_settings: async (args) => {
      await sleep(120);
      failIfAsked();
      settings = structuredClone((args as { settings: Settings }).settings);
      console.info("[mock] set_settings", settings);
      return structuredClone(settings);
    },
    get_watch_folders: (): WatchFolder[] => {
      const paths = settings.watchFolders.length ? settings.watchFolders : [DEFAULT_FOLDER];
      return paths.map((path) => ({
        path,
        isDefault: samePath(path, DEFAULT_FOLDER),
        accessible: !samePath(path, BAD_FOLDER),
      }));
    },
    pick_folder: async () => {
      await sleep(200);
      picked += 1;
      // 세 번째마다 취소한 것처럼 null을 돌려줍니다.
      return picked % 3 === 0 ? null : `D:\\Work\\캡처 모음 ${picked}\\아주 긴 하위 폴더 이름으로 말줄임 확인`;
    },
    get_webp_stats: async () => {
      await sleep(60);
      return { ...webpStats };
    },
    get_launch_at_login: () => launchAtLogin,
    set_launch_at_login: async (args) => {
      await sleep(80);
      failIfAsked();
      launchAtLogin = (args as { on: boolean }).on;
      console.info("[mock] set_launch_at_login", launchAtLogin);
      return null;
    },
    open_settings: () => {
      console.info("[mock] open_settings");
      return null;
    },
    "plugin:window|close": () => {
      console.info("[mock] window close");
      return null;
    },
  };
}
