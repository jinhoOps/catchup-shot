// 개발 전용: 설정 창 IPC의 가짜 구현. dev/mock.ts가 부릅니다(프로덕션 번들에 들어가지 않음).
//   ?bad=1   기본 폴더 + 접근할 수 없는 폴더 하나로 시작    ?fail=1  저장 커맨드가 에러를 냄
import { emit } from "@tauri-apps/api/event";
import { mockWindows } from "@tauri-apps/api/mocks";
import {
  EVENTS,
  type HotkeyErrors,
  type OcrLanguage,
  type OcrStats,
  type OrganizeStats,
  type Settings,
  type UpdateInfo,
  type WatchFolder,
} from "../types";
import { validateDateFolderFormat } from "./dateFormat";
import { samePath } from "./folders";

const DEFAULT_FOLDER = "C:\\Users\\me\\Pictures\\Screenshots";
const BAD_FOLDER = "E:\\USB\\예전 캡처";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** 현재 페이지에 맞는 창 라벨(getCurrentWindow()가 쓰는 metadata)을 채웁니다. */
function mockCurrentWindow() {
  const page = location.pathname.split("/").pop() ?? "";
  const label = page.startsWith("settings")
    ? "settings"
    : page.startsWith("popup")
      ? "popup"
      : page.startsWith("onboarding")
        ? "onboarding"
        : page.startsWith("editor")
          ? "editor"
          : "gallery";
  const internals = (window as unknown as { __TAURI_INTERNALS__?: { metadata?: unknown } }).__TAURI_INTERNALS__;
  if (!internals?.metadata) mockWindows(label);
}

/** 설정 관련 커맨드 이름 → 처리 함수. */
export function settingsMock(params: URLSearchParams): Record<string, (args: unknown) => unknown> {
  const fail = params.get("fail") === "1";
  mockCurrentWindow();

  let settings: Settings = {
    watchFolders: params.get("bad") === "1" ? [DEFAULT_FOLDER, BAD_FOLDER] : [],
    galleryHotkey: "Alt+Shift+A",
    pasteLatestHotkey: "",
    captureHotkey: "Alt+Shift+S",
    galleryIdleDestroySecs: 300,
    webpOptIn: params.get("webp") === "1",
    copyWebpAsPng: true,
    miniPopup: true,
    miniPopupThumbnail: params.get("mode") === "thumbnail" || params.get("thumbpopup") === "1",
    organizeByDate: false,
    dateFolderFormat: "yyyy-MM",
    watchSubfolders: false,
    ocrEnabled: true,
    batterySaver: true,
    ocrThrottleOnBattery: true,
    ocrPauseOnBatterySaver: true,
    autoUpdateCheck: true,
    showTrayIcon: true,
    clipboardCapture: params.get("clipboard") === "1",
    onboardingDone: params.get("onboarding") === "1",
  };
  const hotkeyErrors: HotkeyErrors = {
    gallery: params.get("hotkey") === "conflict" ? "다른 앱이 이미 쓰는 단축키입니다" : null,
    pasteLatest: null,
    capture: null,
  };
  let ocrLanguages: OcrLanguage[] = [
    { tag: "ko", installed: true, primary: true },
    { tag: "en", installed: true, primary: false },
    { tag: "ja", installed: false, primary: false },
    { tag: "zh-Hans", installed: false, primary: false },
    { tag: "zh-Hant", installed: false, primary: false },
  ];
  // ?update=1  새 버전을 찾은 상태로 시작    ?update=fail  확인이 에러를 냄
  const update = params.get("update");
  let pendingUpdate: UpdateInfo | null = update === "1" ? { version: "0.3.0", notes: null } : null;
  let launchAtLogin = false;
  // ?webp=1  이미 몇 장 바꾼 상태로 시작
  let webpStats = params.get("webp") === "1"
    ? { converted: 12, savedBytes: 3_565_158, pending: 3 }
    : { converted: 0, savedBytes: 0, pending: 248 };
  // ?ocr=1  글자 읽기 대기 중인 스크린샷이 있는 상태로 시작
  const ocrStats: OcrStats =
    params.get("ocr") === "1"
      ? { total: 42, done: 35, pending: 7 }
      : { total: 24, done: 24, pending: 0 };
  let organizeStats: OrganizeStats = {
    unorganized: params.get("unorganized") ? Number(params.get("unorganized")) : 3,
  };
  let picked = 0;

  const failIfAsked = () => {
    if (fail) throw "설정 파일에 쓰지 못했어요";
  };

  return {
    get_settings: () => structuredClone(settings),
    set_settings: async (args) => {
      await sleep(120);
      failIfAsked();
      const next = structuredClone((args as { settings: Settings }).settings);
      const fmtErr = validateDateFolderFormat(next.dateFolderFormat);
      if (fmtErr) throw fmtErr;
      next.dateFolderFormat = next.dateFolderFormat.trim();
      if (next.organizeByDate) next.watchSubfolders = true;
      next.batterySaver = next.ocrThrottleOnBattery || next.ocrPauseOnBatterySaver;

      const combos = [next.galleryHotkey, next.pasteLatestHotkey, next.captureHotkey]
        .map((combo) => combo.trim().toLowerCase())
        .filter(Boolean);
      if (new Set(combos).size !== combos.length) {
        throw "단축키는 동작마다 서로 다르게 지정해야 해요";
      }
      if (combos.includes("ctrl+alt+x")) {
        throw "다른 앱이 이미 쓰는 단축키입니다";
      }
      if (next.galleryHotkey !== settings.galleryHotkey || next.galleryHotkey === "") {
        hotkeyErrors.gallery = null;
      }
      if (next.pasteLatestHotkey !== settings.pasteLatestHotkey || next.pasteLatestHotkey === "") {
        hotkeyErrors.pasteLatest = null;
      }
      if (next.captureHotkey !== settings.captureHotkey || next.captureHotkey === "") {
        hotkeyErrors.capture = null;
      }
      settings = next;
      console.info("[mock] set_settings", settings);
      return structuredClone(settings);
    },
    get_hotkey_errors: () => ({ ...hotkeyErrors }),
    set_hotkey_suspended: (args) => {
      console.info("[mock] set_hotkey_suspended", args);
      return null;
    },
    get_ocr_languages: async () => {
      await sleep(120);
      return structuredClone(ocrLanguages);
    },
    install_ocr_language: async (args) => {
      const { tag } = args as { tag: string };
      await emit(EVENTS.ocrInstallProgress, { tag, percent: null });
      await sleep(250);
      if (params.get("ocrfail") === "1") throw "설치 명령이 실패했어요 (코드 1)";
      if (params.get("ocrcancel") === "1") return null;
      for (const percent of [15, 45, 80, 100]) {
        await emit(EVENTS.ocrInstallProgress, { tag, percent });
        await sleep(160);
      }
      ocrLanguages = ocrLanguages.map((lang) => (lang.tag === tag ? { ...lang, installed: true } : lang));
      console.info("[mock] install_ocr_language", tag);
      return null;
    },
    remove_ocr_language: async (args) => {
      const { tag } = args as { tag: string };
      const target = ocrLanguages.find((lang) => lang.tag === tag);
      if (!target) throw "지울 수 없는 OCR 언어예요";
      if (target.primary) throw "Windows 표시 언어(주 언어)의 OCR 팩은 지울 수 없어요";
      if (!target.installed) throw "설치되지 않은 OCR 언어예요";
      if (ocrLanguages.filter((lang) => lang.installed).length <= 1) {
        throw "마지막 남은 OCR 언어는 지울 수 없어요";
      }
      await emit(EVENTS.ocrInstallProgress, { tag, percent: null });
      await sleep(250);
      if (params.get("ocrfail") === "1") throw "삭제 명령이 실패했어요 (코드 1)";
      if (params.get("ocrcancel") === "1") return null;
      for (const percent of [20, 60, 100]) {
        await emit(EVENTS.ocrInstallProgress, { tag, percent });
        await sleep(160);
      }
      ocrLanguages = ocrLanguages.map((lang) => (lang.tag === tag ? { ...lang, installed: false } : lang));
      console.info("[mock] remove_ocr_language", tag);
      return null;
    },
    open_url: (args) => {
      const { url } = args as { url: string };
      if (url !== "https://github.com/jinhoOps/catchup-shot") throw "허용되지 않은 주소예요";
      console.info("[mock] open_url", url);
      return null;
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
    get_ocr_stats: async () => {
      await sleep(60);
      return { ...ocrStats };
    },
    get_system_checks: async () => {
      await sleep(80);
      return { printScreenSnipping: "on", notifications: "unknown" };
    },
    open_system_settings: async () => {
      await sleep(40);
      failIfAsked();
    },
    get_organize_stats: async () => {
      await sleep(60);
      return { ...organizeStats };
    },
    organize_existing_shots: async () => {
      await sleep(450);
      failIfAsked();
      if (!settings.watchSubfolders && !settings.organizeByDate) {
        settings.watchSubfolders = true;
      }
      const moved = organizeStats.unorganized;
      organizeStats = { unorganized: 0 };
      return { moved, failed: 0 };
    },
    convert_existing_webp: async () => {
      failIfAsked();
      const total = webpStats.pending;
      await emit(EVENTS.webpBatchProgress, { done: 0, total });
      if (total === 0) {
        return { converted: 0, skipped: 0, failed: 0, savedBytes: 0 };
      }
      const step = Math.max(1, Math.ceil(total / 4));
      for (let done = step; done <= total; done = Math.min(total, done + step)) {
        await sleep(180);
        await emit(EVENTS.webpBatchProgress, { done, total });
        if (done === total) break;
      }
      const savedBytes = total * 180_000;
      webpStats = {
        converted: webpStats.converted + total,
        savedBytes: webpStats.savedBytes + savedBytes,
        pending: 0,
      };
      return { converted: total, skipped: 0, failed: 0, savedBytes };
    },
    get_pending_update: () => pendingUpdate,
    check_update: async () => {
      await sleep(600);
      if (update === "fail") throw "업데이트를 확인하지 못했어요: error sending request";
      pendingUpdate = update === "1" ? { version: "0.3.0", notes: null } : null;
      return pendingUpdate;
    },
    install_update: async () => {
      if (params.get("blocked") === "1") throw "편집 창을 닫고 다시 눌러 주세요";
      await sleep(1500);
      // 실제로는 설치 프로그램이 뜨고 앱이 끝납니다. 개발용 가짜에서는 실패로 돌려줍니다.
      throw "업데이트를 설치하지 못했어요: 개발용 가짜에서는 설치하지 않아요";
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
    "plugin:window|minimize": () => {
      console.info("[mock] window minimize");
      return null;
    },
    "plugin:window|toggle_maximize": () => {
      console.info("[mock] window toggle_maximize");
      return null;
    },
    "plugin:window|close": () => {
      console.info("[mock] window close");
      return null;
    },
  };
}
