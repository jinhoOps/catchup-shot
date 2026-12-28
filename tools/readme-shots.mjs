// README 이미지(docs/images/*.png)를 목 데이터 UI에서 다시 찍습니다. UI를 바꾼 뒤 한 번 돌리면 됩니다.
//
//   cd ui; npm run shots              # 전부
//   cd ui; npm run shots -- editor    # 일부만 (hero, search, editor, settings)
//
// - 1420 포트에 Vite dev 서버가 떠 있으면 그것을 쓰고, 없으면 따로 띄웠다가(SHOTS_PORT, 기본 5199) 끝나면 끕니다.
// - 설치된 Edge(없으면 Chrome)를 headless로 띄워 DevTools 프로토콜로 찍습니다. 추가 패키지는 없습니다.
//   다른 브라우저를 쓰려면 BROWSER_PATH에 실행 파일 경로를 넣습니다.
// - 창 크기는 앱과 같게(갤러리는 FHD 작업 영역 기준) 2배 배율로 찍고, Windows 11 창처럼
//   둥근 모서리와 그림자를 둘러 투명 배경 PNG로 저장합니다.
// - 목 데이터의 시각은 실행 시점 기준이라 "오늘 오전 …" 같은 글자는 찍을 때마다 달라집니다.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUT_DIR = path.join(ROOT, "docs", "images");
const RUNNING_DEV_URL = "http://localhost:1420";
const OWN_DEV_PORT = Number(process.env.SHOTS_PORT ?? 5199);
let DEV_URL = RUNNING_DEV_URL;
const DEBUG_PORT = 9335;
const SCALE = 2;
/** 페이지가 뜬 뒤 모션·목 지연(최대 약 0.5초)이 끝나기를 기다리는 시간. */
const SETTLE_MS = 1200;

/** 앱의 창 크기(논리 px). 갤러리는 app/src/window.rs의 FHD 작업 영역 결과와 같습니다. */
const GALLERY = { width: 989, height: 721 };
const POPUP_THUMB = { width: 300, height: 238 };
const EDITOR = { width: 920, height: 680 };
const SETTINGS = { width: 560, height: 640 };

const SHOTS = {
  /** 갤러리(라이트) + 썸네일 미니 팝업. */
  async hero(page) {
    const gallery = await capture(page, `${DEV_URL}/?demo=1&n=12`, GALLERY);
    const popup = await capture(page, `${DEV_URL}/popup.html?demo=1&mode=thumbnail`, POPUP_THUMB);
    return compose(page, [gallery, popup], "flex-end");
  },
  /** 다크 모드 갤러리에서 OCR 검색. */
  async search(page) {
    const shot = await capture(page, `${DEV_URL}/?demo=1&n=12`, GALLERY, {
      dark: true,
      async act() {
        await page.eval(`document.querySelector("input")?.focus()`);
        await page.send("Input.insertText", { text: "결제 완료" });
      },
    });
    return compose(page, [shot]);
  },
  /** 영수증 번호에 사각형과 화살표를 그린 편집기. */
  async editor(page) {
    const shot = await capture(page, `${DEV_URL}/editor.html?demo=1&n=12&id=12`, EDITOR, {
      async act() {
        const box = await page.eval(`(() => {
          const canvases = [...document.querySelectorAll("canvas")];
          const big = canvases.sort((a, b) => b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight)[0];
          const r = big.getBoundingClientRect();
          return { x: r.x, y: r.y, w: r.width, h: r.height };
        })()`);
        // 캔버스 안 비율 좌표(데모 영수증 장면 기준)
        const at = (fx, fy) => ({ x: box.x + box.w * fx, y: box.y + box.h * fy });
        await page.eval(`document.querySelector('[aria-label="사각형"]').click()`);
        await drag(page, at(0.226, 0.61), at(0.775, 0.686));
        // 화살표는 숫자 스탬프와 한 묶음이라, 묶음을 켠 뒤 옵션 줄에서 고릅니다.
        await page.eval(`document.querySelector('[aria-label="숫자 스탬프 · 화살표"]').click()`);
        await sleep(100);
        await page.eval(`document.querySelector('[aria-label="화살표"]').click()`);
        await drag(page, at(0.93, 0.9), at(0.79, 0.705));
      },
    });
    return compose(page, [shot]);
  },
  /** 설정 "이미지" 탭. */
  async settings(page) {
    const shot = await capture(page, `${DEV_URL}/settings.html?demo=1&tab=image`, SETTINGS);
    return compose(page, [shot]);
  },
};

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** 최소한의 DevTools 프로토콜 클라이언트(페이지 하나). */
class Page {
  static async open() {
    const res = await fetch(`http://127.0.0.1:${DEBUG_PORT}/json/new?about:blank`, { method: "PUT" });
    const target = await res.json();
    const page = new Page(new WebSocket(target.webSocketDebuggerUrl));
    await new Promise((resolve, reject) => {
      page.ws.addEventListener("open", resolve, { once: true });
      page.ws.addEventListener("error", reject, { once: true });
    });
    await page.send("Page.enable");
    // 창 밖은 투명하게: 페이지 배경이 없는 곳은 알파 0으로 찍힙니다.
    await page.send("Emulation.setDefaultBackgroundColorOverride", { color: { r: 0, g: 0, b: 0, a: 0 } });
    return page;
  }

  constructor(ws) {
    this.ws = ws;
    this.nextId = 1;
    this.pending = new Map();
    this.waiters = new Map();
    ws.addEventListener("message", (event) => {
      const msg = JSON.parse(event.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(`${msg.error.message} (${msg.error.code})`));
        else resolve(msg.result);
      } else if (msg.method && this.waiters.has(msg.method)) {
        for (const resolve of this.waiters.get(msg.method)) resolve(msg.params);
        this.waiters.delete(msg.method);
      }
    });
  }

  send(method, params = {}) {
    const id = this.nextId++;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
  }

  once(method) {
    return new Promise((resolve) => {
      const list = this.waiters.get(method) ?? [];
      list.push(resolve);
      this.waiters.set(method, list);
    });
  }

  async eval(expression) {
    const { result, exceptionDetails } = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  }
}

/** 창 하나를 앱과 같은 크기로 띄워 찍습니다. PNG base64를 돌려줍니다. */
async function capture(page, url, size, { dark = false, act } = {}) {
  await page.send("Emulation.setDeviceMetricsOverride", {
    width: size.width,
    height: size.height,
    deviceScaleFactor: SCALE,
    mobile: false,
  });
  await page.send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-color-scheme", value: dark ? "dark" : "light" }],
  });
  const loaded = page.once("Page.loadEventFired");
  await page.send("Page.navigate", { url });
  await loaded;
  await page.eval("document.fonts.ready.then(() => true)");
  await sleep(SETTLE_MS);
  if (act) {
    await act();
    await sleep(SETTLE_MS);
  }
  const { data } = await page.send("Page.captureScreenshot", { format: "png" });
  return { data, ...size };
}

async function drag(page, from, to) {
  const mouse = (type, { x, y }, buttons) =>
    page.send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons, clickCount: 1 });
  await mouse("mouseMoved", from, 0);
  await mouse("mousePressed", from, 1);
  const steps = 12;
  for (let i = 1; i <= steps; i++) {
    const t = i / steps;
    await mouse("mouseMoved", { x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t }, 1);
  }
  await mouse("mouseReleased", to, 0);
}

/** 찍은 창들을 Windows 11 창처럼(8px 모서리, 그림자, 1px 테두리) 나란히 놓고 그 영역만 찍습니다. */
async function compose(page, windows, align = "flex-start") {
  await page.send("Emulation.setDeviceMetricsOverride", { width: 2000, height: 1400, deviceScaleFactor: SCALE, mobile: false });
  await page.send("Emulation.setEmulatedMedia", { features: [] });
  const loaded = page.once("Page.loadEventFired");
  await page.send("Page.navigate", { url: "about:blank" });
  await loaded;
  const { frameTree } = await page.send("Page.getFrameTree");
  const imgs = windows
    .map(
      (w) =>
        `<img src="data:image/png;base64,${w.data}" width="${w.width}" height="${w.height}" alt="">`,
    )
    .join("");
  await page.send("Page.setDocumentContent", {
    frameId: frameTree.frame.id,
    html: `<!doctype html><style>
      html, body { margin: 0; background: transparent; }
      #stage { display: inline-flex; align-items: ${align}; gap: 28px; padding: 24px 32px 40px; }
      img { display: block; border-radius: 8px;
        box-shadow: 0 0 0 1px rgb(0 0 0 / 0.08), 0 8px 16px rgb(0 0 0 / 0.10), 0 20px 48px rgb(0 0 0 / 0.14); }
    </style><div id="stage">${imgs}</div>`,
  });
  await page.eval("Promise.all([...document.images].map((img) => img.decode())).then(() => true)");
  const rect = await page.eval(`(() => {
    const r = document.getElementById("stage").getBoundingClientRect();
    return { x: r.x, y: r.y, width: r.width, height: r.height };
  })()`);
  const { data } = await page.send("Page.captureScreenshot", { format: "png", clip: { ...rect, scale: 1 } });
  return data;
}

function findBrowser() {
  const candidates = [
    process.env.BROWSER_PATH,
    process.env["ProgramFiles(x86)"] && path.join(process.env["ProgramFiles(x86)"], "Microsoft/Edge/Application/msedge.exe"),
    process.env.ProgramFiles && path.join(process.env.ProgramFiles, "Microsoft/Edge/Application/msedge.exe"),
    process.env.ProgramFiles && path.join(process.env.ProgramFiles, "Google/Chrome/Application/chrome.exe"),
  ].filter(Boolean);
  const found = candidates.find((p) => existsSync(p));
  if (!found) throw new Error("Edge나 Chrome을 찾지 못했어요. BROWSER_PATH에 실행 파일 경로를 넣어 주세요.");
  return found;
}

async function reachable(url) {
  try {
    return (await fetch(url)).ok;
  } catch {
    return false;
  }
}

/** 하위 프로세스 트리까지 끕니다(Windows의 npm·Edge는 자식 프로세스를 남깁니다). */
function killTree(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  else child.kill();
}

async function waitFor(check, what, timeoutMs = 30_000) {
  const until = Date.now() + timeoutMs;
  while (Date.now() < until) {
    if (await check()) return;
    await sleep(300);
  }
  throw new Error(`${what}을(를) 기다리다 시간이 지났어요`);
}

async function main() {
  const wanted = process.argv.slice(2);
  const unknown = wanted.filter((name) => !(name in SHOTS));
  if (unknown.length) throw new Error(`모르는 이미지: ${unknown.join(", ")} (가능: ${Object.keys(SHOTS).join(", ")})`);
  const names = wanted.length ? wanted : Object.keys(SHOTS);

  let devServer = null;
  if (!(await reachable(DEV_URL))) {
    DEV_URL = `http://127.0.0.1:${OWN_DEV_PORT}`;
    console.log(`dev 서버를 ${DEV_URL}에 띄웁니다…`);
    const vite = path.join(ROOT, "ui", "node_modules", "vite", "bin", "vite.js");
    devServer = spawn(process.execPath, [vite, "--host", "127.0.0.1", "--port", String(OWN_DEV_PORT), "--strictPort"], {
      cwd: path.join(ROOT, "ui"),
      stdio: ["ignore", "ignore", "pipe"],
    });
    let stderr = "";
    devServer.stderr.on("data", (chunk) => (stderr += chunk));
    try {
      await waitFor(() => devServer.exitCode === null && reachable(DEV_URL), "dev 서버");
    } catch (err) {
      killTree(devServer);
      throw new Error(`${err.message}
${stderr}`);
    }
  }

  const profile = mkdtempSync(path.join(tmpdir(), "catchup-shots-"));
  const browser = spawn(
    findBrowser(),
    [
      "--headless=new",
      `--remote-debugging-port=${DEBUG_PORT}`,
      `--user-data-dir=${profile}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-extensions",
      "--hide-scrollbars",
      "--force-color-profile=srgb",
      "about:blank",
    ],
    { stdio: "ignore" },
  );

  try {
    await waitFor(() => reachable(`http://127.0.0.1:${DEBUG_PORT}/json/version`), "브라우저");
    const page = await Page.open();
    mkdirSync(OUT_DIR, { recursive: true });
    for (const name of names) {
      const png = await SHOTS[name](page);
      const file = path.join(OUT_DIR, `${name}.png`);
      writeFileSync(file, Buffer.from(png, "base64"));
      console.log(`✓ ${path.relative(ROOT, file)}`);
    }
    page.ws.close();
  } finally {
    killTree(browser);
    killTree(devServer);
    // 브라우저가 프로필 파일을 놓을 때까지 잠깐 기다렸다가 지웁니다.
    await sleep(500);
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
}

main().catch((err) => {
  console.error(err.message ?? err);
  process.exitCode = 1;
});
