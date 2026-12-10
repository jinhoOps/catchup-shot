<script lang="ts">
  // 간단 스크린샷 편집 창: 펜, 형광펜, 지우개, 화살표, 사각형, 모자이크, 자르기, Undo/Redo, 복사, Catchup 저장.
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { onMount } from "svelte";
import {
    copyEditedImage,
    copyText,
    getShot,
    getShotImage,
    recognizeShotText,
    revealEdited,
    saveEditedImage,
  } from "./lib/api";
  import Icon, { type IconName } from "./lib/components/Icon.svelte";
  import IconButton from "./lib/components/IconButton.svelte";
  import Mark from "./lib/components/Mark.svelte";
  import Toast from "./lib/components/Toast.svelte";
  import {
    cloneOps,
    constrainPoint45,
    constrainSquareEnd,
    DEFAULT_HIGHLIGHTER_COLOR,
    DEFAULT_PEN_COLOR,
    HIGHLIGHTER_COLORS,
    hitTestOp,
    MIN_CROP_SIZE,
    MOSAIC_SIZES,
    normalizeRect,
    PEN_COLORS,
    renderComposite,
    STROKE_WIDTHS,
    type EditorOp,
    type EditorSnapshot,
    type MosaicMode,
    type Point,
    type Rect,
    type Tool,
  } from "./lib/editor/model";
  import { ko } from "./lib/i18n/ko";
  import { showError, showToast } from "./lib/toast.svelte";
import { EVENTS, type EditorOpenPayload, type OcrLine, type ShotDto } from "./lib/types";

  const t = ko.editor;

  const TOOLS: readonly { id: Tool; icon: IconName; label: string }[] = [
    { id: "pen", icon: "pen", label: t.tools.pen },
    { id: "highlighter", icon: "highlighter", label: t.tools.highlighter },
    { id: "eraser", icon: "eraser", label: t.tools.eraser },
    { id: "arrow", icon: "arrow-up-right", label: t.tools.arrow },
    { id: "rect", icon: "square", label: t.tools.rect },
    { id: "mosaic", icon: "mosaic", label: t.tools.mosaic },
    { id: "crop", icon: "crop", label: t.tools.crop },
  ];

  type CropHandle = "move" | "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w" | "new";

  let shot = $state<ShotDto | null>(null);
  let bitmap = $state<ImageBitmap | null>(null);
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let saving = $state(false);
  let copying = $state(false);
  /** 방금 끝난 복사·저장. 아이콘만 있는 버튼에서 잠깐 체크 표시로 알려 줍니다. */
  let doneAction = $state<"copy" | "save" | null>(null);
  let doneTimer: ReturnType<typeof setTimeout> | undefined;

  /** 이 창에서 마지막으로 저장한 파일 이름. 저장한 뒤에만 "폴더에서 보기"를 보여 줍니다. */
  let savedName = $state<string | null>(null);
  /** 우클릭 메뉴 위치(창 좌표). */
  let menu = $state<{ x: number; y: number } | null>(null);
  let menuEl = $state<HTMLDivElement>();

  function revealSaved() {
    if (savedName) revealEdited(savedName).catch(showError);
  }

  function openMenu(e: MouseEvent) {
    // OCR 글자 선택 중에는 기본 메뉴(텍스트 복사)를 그대로 둡니다.
    if (ocrMode || !bitmap) return;
    e.preventDefault();
    const width = 190;
    const height = savedName ? 116 : 76;
    menu = {
      x: Math.min(e.clientX, window.innerWidth - width - 8),
      y: Math.min(e.clientY, window.innerHeight - height - 8),
    };
  }

  function runMenu(action: () => unknown) {
    menu = null;
    void action();
  }

  function flashDone(action: "copy" | "save") {
    doneAction = action;
    clearTimeout(doneTimer);
    doneTimer = setTimeout(() => (doneAction = null), 1400);
  }
  let ocrMode = $state(false);
  let ocrLoading = $state(false);
  let ocrLines = $state<OcrLine[]>([]);
  let ocrError = $state<string | null>(null);
  let ocrSeq = 0;

  let tool = $state<Tool | null>(null);
  let toolBeforeCrop = $state<Tool | null>(null);
  let penColor = $state<string>(DEFAULT_PEN_COLOR);
  let highlighterColor = $state<string>(DEFAULT_HIGHLIGHTER_COLOR);
  let thicknessIndex = $state<0 | 1 | 2>(1);
  let mosaicIndex = $state<0 | 1 | 2>(1);
  let mosaicMode = $state<MosaicMode>("brush");

  let crop = $state<Rect>({ x: 0, y: 0, w: 1, h: 1 });
  let cropDraft = $state<Rect>({ x: 0, y: 0, w: 1, h: 1 });
  let ops = $state<EditorOp[]>([]);
  let draftOp = $state<EditorOp | null>(null);

  let history = $state<EditorSnapshot[]>([]);
  let historyIndex = $state(-1);

  let stageEl = $state<HTMLElement>();
  let canvasEl = $state<HTMLCanvasElement>();
  let stageSize = $state({ w: 800, h: 500 });
  let zoomMode = $state<"fit" | "actual">("fit");

  const canUndo = $derived(historyIndex > 0);
  const canRedo = $derived(historyIndex >= 0 && historyIndex < history.length - 1);

  const viewRect = $derived.by<Rect>(() => {
    if (!bitmap) return { x: 0, y: 0, w: 1, h: 1 };
    return tool === "crop" ? { x: 0, y: 0, w: bitmap.width, h: bitmap.height } : crop;
  });

  const displayLayout = $derived.by(() => {
    const availW = Math.max(120, stageSize.w - 32);
    const availH = Math.max(120, stageSize.h - 32);
    const fitScale = Math.min(availW / viewRect.w, availH / viewRect.h, 2);
    const scale = zoomMode === "actual" ? 1 : fitScale;
    return {
      scale,
      width: Math.max(1, Math.round(viewRect.w * scale)),
      height: Math.max(1, Math.round(viewRect.h * scale)),
    };
  });

  const zoomPercent = $derived(Math.max(1, Math.round(displayLayout.scale * 100)));

  const activeColor = $derived(tool === "highlighter" ? highlighterColor : penColor);
  const usesColor = $derived(tool === "pen" || tool === "highlighter" || tool === "arrow" || tool === "rect");

  const headerSizeLabel = $derived(
    bitmap
      ? tool === "crop"
        ? `${Math.round(cropDraft.w)}×${Math.round(cropDraft.h)}`
        : `${Math.round(crop.w)}×${Math.round(crop.h)}`
      : "",
  );

  let loadSeq = 0;

  async function loadShot(id: number) {
    const seq = ++loadSeq;
    loading = true;
    loadError = null;
    // 다른 스크린샷으로 바뀌면 "폴더에서 보기"는 다시 저장한 뒤에만 보입니다.
    savedName = null;
    menu = null;
    try {
      const [meta, bytes] = await Promise.all([getShot(id), getShotImage(id)]);
      if (seq !== loadSeq) return;
      const decoded = await createImageBitmap(new Blob([bytes]));
      if (seq !== loadSeq) {
        decoded.close();
        return;
      }
      bitmap?.close();
      shot = meta;
      bitmap = decoded;
      const full: Rect = { x: 0, y: 0, w: decoded.width, h: decoded.height };
      crop = { ...full };
      cropDraft = { ...full };
      ops = [];
      draftOp = null;
      history = [{ crop: { ...full }, ops: [] }];
      historyIndex = 0;
      cancelActivePointer();
      tool = null;
      ocrMode = false;
      ocrSeq += 1;
      ocrLines = [];
      ocrError = null;
      toolBeforeCrop = null;
      zoomMode = "fit";
      stageEl?.scrollTo({ left: 0, top: 0 });
    } catch (err) {
      if (seq !== loadSeq) return;
      console.error("editor image load failed", err);
      loadError = typeof err === "string" ? err : t.loadFailed;
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  function pushSnapshot() {
    const next: EditorSnapshot = {
      crop: { ...crop },
      ops: cloneOps(ops),
    };
    history = [...history.slice(0, historyIndex + 1), next];
    historyIndex = history.length - 1;
  }

  function undo() {
    if (!canUndo) return;
    historyIndex -= 1;
    const snap = history[historyIndex];
    if (!snap) return;
    crop = { ...snap.crop };
    cropDraft = { ...snap.crop };
    ops = cloneOps(snap.ops);
    draftOp = null;
    if (tool === "crop") tool = toolBeforeCrop;
  }

  function redo() {
    if (!canRedo) return;
    historyIndex += 1;
    const snap = history[historyIndex];
    if (!snap) return;
    crop = { ...snap.crop };
    cropDraft = { ...snap.crop };
    ops = cloneOps(snap.ops);
    draftOp = null;
    if (tool === "crop") tool = toolBeforeCrop;
  }

  function selectTool(next: Tool) {
    cancelActivePointer();
    ocrMode = false;
    if (next === tool) {
      if (tool === "crop") cropDraft = { ...crop };
      tool = null;
      return;
    }
    if (next === "crop") {
      toolBeforeCrop = tool;
      cropDraft = { ...crop };
      cropHoverCursor = "crosshair";
    }
    tool = next;
  }

  async function enterOcrMode() {
    cancelActivePointer();
    tool = null;
    ocrMode = true;
    ocrError = null;
    if (ocrLines.length || !shot) return;
    const seq = ++ocrSeq;
    ocrLoading = true;
    try {
      ocrLines = await recognizeShotText(shot.id);
    } catch (err) {
      if (seq === ocrSeq) ocrError = typeof err === "string" ? err : t.loadFailed;
    } finally {
      if (seq === ocrSeq) ocrLoading = false;
    }
  }

  async function copyOcrText() {
    const selected = window.getSelection()?.toString().trim() ?? "";
    const text = selected || ocrLines.map((line) => line.text).filter(Boolean).join("\n");
    if (!text) return;
    try {
      await copyText(text);
      window.getSelection()?.removeAllRanges();
      showToast(t.ocrCopied);
    } catch (err) {
      showError(err);
    }
  }

  function applyCrop() {
    if (!bitmap || tool !== "crop") return;
    const x = Math.max(0, Math.min(bitmap.width - MIN_CROP_SIZE, Math.round(cropDraft.x)));
    const y = Math.max(0, Math.min(bitmap.height - MIN_CROP_SIZE, Math.round(cropDraft.y)));
    const w = Math.max(MIN_CROP_SIZE, Math.min(bitmap.width - x, Math.round(cropDraft.w)));
    const h = Math.max(MIN_CROP_SIZE, Math.min(bitmap.height - y, Math.round(cropDraft.h)));
    const nextCrop = { x, y, w, h };
    const changed = nextCrop.x !== crop.x || nextCrop.y !== crop.y || nextCrop.w !== crop.w || nextCrop.h !== crop.h;
    crop = nextCrop;
    tool = toolBeforeCrop;
    if (changed) pushSnapshot();
  }

  function cancelCrop() {
    cropDraft = { ...crop };
    tool = toolBeforeCrop;
  }

  function resetCrop() {
    if (!bitmap) return;
    cropDraft = { x: 0, y: 0, w: bitmap.width, h: bitmap.height };
  }

  function toggleActualSize() {
    if (!bitmap) return;
    zoomMode = zoomMode === "actual" ? "fit" : "actual";
    if (zoomMode === "fit") {
      stageEl?.scrollTo({ left: 0, top: 0 });
    }
  }

  function setColor(hex: string) {
    if (tool === "highlighter") highlighterColor = hex;
    else penColor = hex;
  }

  // --- 캔버스 렌더링 ---
  $effect(() => {
    const bmp = bitmap;
    const canvas = canvasEl;
    if (!bmp || !canvas) return;

    const { scale, width, height } = displayLayout;
    const view = viewRect;
    const currentOps = ops;
    const currentDraft = draftOp;
    const currentCropDraft = cropDraft;
    const isCrop = tool === "crop";

    const dpr = window.devicePixelRatio || 1;
    const backingW = Math.max(1, Math.round(width * dpr));
    const backingH = Math.max(1, Math.round(height * dpr));
    if (canvas.width !== backingW) canvas.width = backingW;
    if (canvas.height !== backingH) canvas.height = backingH;

    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    ctx.setTransform(dpr * scale, 0, 0, dpr * scale, 0, 0);
    renderComposite(ctx, bmp, view, currentOps, currentDraft);

    if (isCrop) {
      drawCropOverlay(ctx, bmp.width, bmp.height, currentCropDraft, scale);
    } else if (currentDraft?.kind === "mosaic" && currentDraft.rect.w >= 1 && currentDraft.rect.h >= 1) {
      drawMosaicGuide(ctx, currentDraft.rect, scale);
    }
  });

  function drawMosaicGuide(ctx: CanvasRenderingContext2D, rect: Rect, scale: number) {
    const inv = 1 / scale;
    ctx.save();
    ctx.lineWidth = 1.25 * inv;
    ctx.setLineDash([4 * inv, 3 * inv]);
    ctx.strokeStyle = "rgba(29, 23, 21, 0.72)";
    ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);
    ctx.lineDashOffset = 3.5 * inv;
    ctx.strokeStyle = "rgba(255, 255, 255, 0.9)";
    ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);
    ctx.restore();
  }

  function drawCropOverlay(
    ctx: CanvasRenderingContext2D,
    fullW: number,
    fullH: number,
    rect: Rect,
    scale: number,
  ) {
    ctx.save();
    ctx.fillStyle = "rgba(29, 23, 21, 0.48)";
    // 자르기 바깥 4면을 어둡게 가립니다.
    ctx.fillRect(0, 0, fullW, rect.y);
    ctx.fillRect(0, rect.y + rect.h, fullW, fullH - (rect.y + rect.h));
    ctx.fillRect(0, rect.y, rect.x, rect.h);
    ctx.fillRect(rect.x + rect.w, rect.y, fullW - (rect.x + rect.w), rect.h);

    const inv = 1 / scale;
    // 삼분할 안내선
    ctx.strokeStyle = "rgba(255, 255, 255, 0.35)";
    ctx.lineWidth = 1 * inv;
    ctx.beginPath();
    for (const frac of [1 / 3, 2 / 3]) {
      ctx.moveTo(rect.x + rect.w * frac, rect.y);
      ctx.lineTo(rect.x + rect.w * frac, rect.y + rect.h);
      ctx.moveTo(rect.x, rect.y + rect.h * frac);
      ctx.lineTo(rect.x + rect.w, rect.y + rect.h * frac);
    }
    ctx.stroke();

    // 테두리
    ctx.strokeStyle = "#FFFFFF";
    ctx.lineWidth = 1.5 * inv;
    ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);

    // 8개 핸들
    const hs = 8 * inv;
    const handles: Point[] = [
      { x: rect.x, y: rect.y },
      { x: rect.x + rect.w / 2, y: rect.y },
      { x: rect.x + rect.w, y: rect.y },
      { x: rect.x + rect.w, y: rect.y + rect.h / 2 },
      { x: rect.x + rect.w, y: rect.y + rect.h },
      { x: rect.x + rect.w / 2, y: rect.y + rect.h },
      { x: rect.x, y: rect.y + rect.h },
      { x: rect.x, y: rect.y + rect.h / 2 },
    ];
    ctx.fillStyle = "#FFFFFF";
    ctx.strokeStyle = "#D63A24";
    ctx.lineWidth = 1.5 * inv;
    for (const h of handles) {
      ctx.fillRect(h.x - hs / 2, h.y - hs / 2, hs, hs);
      ctx.strokeRect(h.x - hs / 2, h.y - hs / 2, hs, hs);
    }
    ctx.restore();
  }

  // --- 포인터 인터랙션 ---
  let pointerId: number | null = null;
  let startPt: Point | null = null;
  let lastPt: Point | null = null;
  let eraserRemovedAny = false;
  let cropAction: { kind: CropHandle; origin: Rect; start: Point } | null = null;
  let cropHoverCursor = $state("crosshair");
  const canvasCursor = $derived(
    tool === null ? "default" : tool === "crop" ? cropHoverCursor : "crosshair",
  );

  function cancelActivePointer() {
    if (pointerId !== null && canvasEl?.hasPointerCapture(pointerId)) {
      canvasEl.releasePointerCapture(pointerId);
    }
    pointerId = null;
    startPt = null;
    lastPt = null;
    cropAction = null;
    eraserRemovedAny = false;
    draftOp = null;
  }

  function clientToImage(e: PointerEvent): Point {
    const canvas = canvasEl;
    if (!canvas) return { x: 0, y: 0 };
    const r = canvas.getBoundingClientRect();
    const s = displayLayout.scale || 1;
    const localX = (e.clientX - r.left) / s;
    const localY = (e.clientY - r.top) / s;
    return {
      x: viewRect.x + localX,
      y: viewRect.y + localY,
    };
  }

  function clampPoint(p: Point): Point {
    if (!bitmap) return p;
    return {
      x: Math.max(0, Math.min(bitmap.width, p.x)),
      y: Math.max(0, Math.min(bitmap.height, p.y)),
    };
  }

  function hitCropHandle(pt: Point, rect: Rect): CropHandle {
    const tol = 10 / (displayLayout.scale || 1);
    const nearL = Math.abs(pt.x - rect.x) <= tol;
    const nearR = Math.abs(pt.x - (rect.x + rect.w)) <= tol;
    const nearT = Math.abs(pt.y - rect.y) <= tol;
    const nearB = Math.abs(pt.y - (rect.y + rect.h)) <= tol;
    const inX = pt.x >= rect.x - tol && pt.x <= rect.x + rect.w + tol;
    const inY = pt.y >= rect.y - tol && pt.y <= rect.y + rect.h + tol;

    if (nearL && nearT) return "nw";
    if (nearR && nearT) return "ne";
    if (nearR && nearB) return "se";
    if (nearL && nearB) return "sw";
    if (nearT && inX) return "n";
    if (nearB && inX) return "s";
    if (nearL && inY) return "w";
    if (nearR && inY) return "e";
    if (pt.x >= rect.x && pt.x <= rect.x + rect.w && pt.y >= rect.y && pt.y <= rect.y + rect.h) {
      return "move";
    }
    return "new";
  }

  function cursorForCrop(handle: CropHandle): string {
    switch (handle) {
      case "nw":
      case "se":
        return "nwse-resize";
      case "ne":
      case "sw":
        return "nesw-resize";
      case "n":
      case "s":
        return "ns-resize";
      case "e":
      case "w":
        return "ew-resize";
      case "move":
        return "move";
      default:
        return "crosshair";
    }
  }

  function eraseAt(pt: Point) {
    const tol = 10 / (displayLayout.scale || 1);
    for (let i = ops.length - 1; i >= 0; i -= 1) {
      const op = ops[i];
      if (op && hitTestOp(op, pt, tol)) {
        ops = [...ops.slice(0, i), ...ops.slice(i + 1)];
        eraserRemovedAny = true;
        return;
      }
    }
  }

  function onpointerdown(e: PointerEvent) {
    if (e.button !== 0 || !bitmap || !canvasEl || tool === null) return;
    e.preventDefault();
    pointerId = e.pointerId;
    canvasEl.setPointerCapture(e.pointerId);
    const pt = clampPoint(clientToImage(e));
    startPt = pt;
    lastPt = pt;

    if (tool === "crop") {
      const kind = hitCropHandle(pt, cropDraft);
      cropAction = { kind, origin: { ...cropDraft }, start: pt };
      return;
    }
    if (tool === "eraser") {
      eraserRemovedAny = false;
      eraseAt(pt);
      return;
    }

    const spec = STROKE_WIDTHS[thicknessIndex];
    if (tool === "pen") {
      draftOp = { kind: "pen", points: [pt], color: penColor, width: spec.pen };
    } else if (tool === "highlighter") {
      draftOp = {
        kind: "highlighter",
        points: [pt],
        color: highlighterColor,
        width: spec.highlighter,
      };
    } else if (tool === "arrow") {
      draftOp = { kind: "arrow", from: pt, to: pt, color: penColor, width: spec.shape };
    } else if (tool === "rect") {
      draftOp = {
        kind: "rect",
        rect: { x: pt.x, y: pt.y, w: 0, h: 0 },
        color: penColor,
        width: spec.shape,
      };
    } else if (tool === "mosaic") {
      const mosaicSpec = MOSAIC_SIZES[mosaicIndex];
      if (mosaicMode === "brush") {
        draftOp = {
          kind: "mosaic-stroke",
          points: [pt],
          width: mosaicSpec.brushWidth,
          blockSize: mosaicSpec.blockSize,
        };
      } else {
        draftOp = {
          kind: "mosaic",
          rect: { x: pt.x, y: pt.y, w: 0, h: 0 },
          blockSize: mosaicSpec.blockSize,
        };
      }
    }
  }

  function onpointermove(e: PointerEvent) {
    if (!bitmap || tool === null) return;
    const pt = clampPoint(clientToImage(e));
    if (pointerId === null) {
      if (tool === "crop") cropHoverCursor = cursorForCrop(hitCropHandle(pt, cropDraft));
      return;
    }
    if (e.pointerId !== pointerId) return;
    lastPt = pt;

    if (tool === "crop" && cropAction) {
      updateCropDraft(cropAction, pt);
      return;
    }
    if (tool === "eraser") {
      eraseAt(pt);
      return;
    }
    if (!draftOp || !startPt) return;

    if (draftOp.kind === "pen" || draftOp.kind === "highlighter" || draftOp.kind === "mosaic-stroke") {
      if (e.shiftKey) {
        draftOp = { ...draftOp, points: [startPt, pt] };
      } else {
        const prev = draftOp.points[draftOp.points.length - 1];
        if (!prev || Math.hypot(pt.x - prev.x, pt.y - prev.y) >= 1.5) {
          draftOp = { ...draftOp, points: [...draftOp.points, pt] };
        }
      }
    } else if (draftOp.kind === "arrow") {
      const target = e.shiftKey ? clampPoint(constrainPoint45(startPt, pt)) : pt;
      draftOp = { ...draftOp, to: target };
    } else if (draftOp.kind === "rect") {
      const end = e.shiftKey ? clampPoint(constrainSquareEnd(startPt, pt)) : pt;
      draftOp = { ...draftOp, rect: normalizeRect(startPt, end, bitmap.width, bitmap.height) };
    } else if (draftOp.kind === "mosaic") {
      draftOp = { ...draftOp, rect: normalizeRect(startPt, pt, bitmap.width, bitmap.height) };
    }
  }

  function updateCropDraft(act: { kind: CropHandle; origin: Rect; start: Point }, pt: Point) {
    if (!bitmap) return;
    const fullW = bitmap.width;
    const fullH = bitmap.height;
    const o = act.origin;

    if (act.kind === "new") {
      const r = normalizeRect(act.start, pt, fullW, fullH);
      cropDraft = {
        x: r.x,
        y: r.y,
        w: Math.max(MIN_CROP_SIZE, Math.min(fullW - r.x, r.w)),
        h: Math.max(MIN_CROP_SIZE, Math.min(fullH - r.y, r.h)),
      };
      return;
    }
    if (act.kind === "move") {
      const nx = Math.max(0, Math.min(fullW - o.w, o.x + (pt.x - act.start.x)));
      const ny = Math.max(0, Math.min(fullH - o.h, o.y + (pt.y - act.start.y)));
      cropDraft = { ...o, x: nx, y: ny };
      return;
    }

    let left = o.x;
    let top = o.y;
    let right = o.x + o.w;
    let bottom = o.y + o.h;

    if (act.kind.includes("w")) left = Math.max(0, Math.min(right - MIN_CROP_SIZE, pt.x));
    if (act.kind.includes("e")) right = Math.min(fullW, Math.max(left + MIN_CROP_SIZE, pt.x));
    if (act.kind.includes("n")) top = Math.max(0, Math.min(bottom - MIN_CROP_SIZE, pt.y));
    if (act.kind.includes("s")) bottom = Math.min(fullH, Math.max(top + MIN_CROP_SIZE, pt.y));

    cropDraft = { x: left, y: top, w: right - left, h: bottom - top };
  }

  function onpointerup(e: PointerEvent) {
    if (pointerId !== e.pointerId) return;
    if (canvasEl?.hasPointerCapture(e.pointerId)) {
      canvasEl.releasePointerCapture(e.pointerId);
    }
    pointerId = null;
    startPt = null;
    lastPt = null;
    cropAction = null;

    if (tool === "eraser") {
      if (eraserRemovedAny) {
        eraserRemovedAny = false;
        pushSnapshot();
      }
      return;
    }

    if (!draftOp) return;
    const committed = draftOp;
    draftOp = null;

    const valid =
      committed.kind === "pen" || committed.kind === "highlighter" || committed.kind === "mosaic-stroke"
        ? committed.points.length >= 1
        : committed.kind === "arrow"
          ? Math.hypot(committed.to.x - committed.from.x, committed.to.y - committed.from.y) >= 4
          : committed.rect.w >= 4 && committed.rect.h >= 4;

    if (valid) {
      ops = [...ops, committed];
      pushSnapshot();
    }
  }

  // --- PNG 내보내기 (원본 해상도) ---
  async function exportPngBytes(): Promise<Uint8Array> {
    if (!bitmap) throw t.loadFailed;
    const outCrop: Rect = {
      x: Math.round(crop.x),
      y: Math.round(crop.y),
      w: Math.max(1, Math.round(crop.w)),
      h: Math.max(1, Math.round(crop.h)),
    };
    const offscreen = document.createElement("canvas");
    offscreen.width = outCrop.w;
    offscreen.height = outCrop.h;
    const ctx = offscreen.getContext("2d");
    if (!ctx) throw t.saveFailed;

    renderComposite(ctx, bitmap, outCrop, ops, null);
    const blob = await new Promise<Blob>((resolve, reject) => {
      offscreen.toBlob((b) => (b ? resolve(b) : reject(new Error(t.saveFailed))), "image/png");
    });
    return new Uint8Array(await blob.arrayBuffer());
  }

  async function saveImage() {
    if (!bitmap || saving || copying) return;
    if (tool === "crop") applyCrop();
    saving = true;
    try {
      const bytes = await exportPngBytes();
      savedName = await saveEditedImage(bytes);
      flashDone("save");
      showToast(t.saved, { label: t.reveal, run: revealSaved });
    } catch (err) {
      showError(err);
    } finally {
      saving = false;
    }
  }

  async function copyImage() {
    if (!bitmap || saving || copying) return;
    if (tool === "crop") applyCrop();
    copying = true;
    try {
      const bytes = await exportPngBytes();
      await copyEditedImage(bytes);
      flashDone("copy");
      showToast(t.copied);
    } catch (err) {
      showError(err);
    } finally {
      copying = false;
    }
  }

  function closeWindow() {
    getCurrentWindow()
      .close()
      .catch((err: unknown) => console.error(err));
  }

  function minimizeWindow() {
    getCurrentWindow()
      .minimize()
      .catch((err: unknown) => console.error(err));
  }

  function toggleMaximizeWindow() {
    getCurrentWindow()
      .toggleMaximize()
      .catch((err: unknown) => console.error(err));
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === "Escape") {
      e.preventDefault();
      if (menu) menu = null;
      else if (tool === "crop") cancelCrop();
      else if (ocrMode) {
        ocrMode = false;
        window.getSelection()?.removeAllRanges();
      }
      else if (tool !== null) {
        cancelActivePointer();
        tool = null;
      } else {
        closeWindow();
      }
      return;
    }
    if (e.key === "Enter" && tool === "crop") {
      e.preventDefault();
      applyCrop();
      return;
    }
    if (
      e.key === "Shift" &&
      !e.repeat &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.metaKey &&
      pointerId !== null &&
      startPt &&
      lastPt &&
      draftOp
    ) {
      if (
        draftOp.kind === "pen" ||
        draftOp.kind === "highlighter" ||
        draftOp.kind === "mosaic-stroke"
      ) {
        draftOp = { ...draftOp, points: [startPt, lastPt] };
      } else if (draftOp.kind === "arrow") {
        draftOp = { ...draftOp, to: clampPoint(constrainPoint45(startPt, lastPt)) };
      } else if (draftOp.kind === "rect" && bitmap) {
        const end = clampPoint(constrainSquareEnd(startPt, lastPt));
        draftOp = { ...draftOp, rect: normalizeRect(startPt, end, bitmap.width, bitmap.height) };
      }
      return;
    }
    if (e.ctrlKey && !e.altKey && !e.metaKey) {
      const k = e.key.toLowerCase();
      if (k === "z") {
        e.preventDefault();
        if (e.shiftKey) redo();
        else undo();
      } else if (k === "y") {
        e.preventDefault();
        redo();
      } else if (k === "s") {
        e.preventDefault();
        void saveImage();
      } else if (k === "c") {
        e.preventDefault();
        if (ocrMode) void copyOcrText();
        else void copyImage();
      } else if (k === "0") {
        e.preventDefault();
        toggleActualSize();
      }
    }
  }

  onMount(() => {
    const rawId = new URLSearchParams(location.search).get("id");
    const initialId = rawId ? Number(rawId) : NaN;
    if (Number.isFinite(initialId) && initialId > 0) {
      void loadShot(initialId);
    } else {
      loading = false;
      loadError = t.loadFailed;
    }

    const unlisten: Promise<UnlistenFn> = listen<EditorOpenPayload>(EVENTS.editorOpen, (e) => {
      void loadShot(e.payload.id);
    });

    const ro = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      stageSize = {
        w: entry.contentRect.width,
        h: entry.contentRect.height,
      };
    });
    if (stageEl) ro.observe(stageEl);

    return () => {
      ro.disconnect();
      void unlisten.then((off) => off()).catch(() => undefined);
      clearTimeout(doneTimer);
      bitmap?.close();
    };
  });
</script>

<svelte:window
  {onkeydown}
  onpointerdown={(e) => {
    if (menu && menuEl && e.target instanceof Node && !menuEl.contains(e.target)) menu = null;
  }}
  onblur={() => (menu = null)}
/>

      <div class="window-enter relative flex h-screen flex-col overflow-hidden rounded-[10px] border border-border bg-bg">
  <!-- 상단 툴바 + 창 제어 -->
  <header
    class="flex h-[50px] shrink-0 items-center justify-between gap-[10px] border-b border-divider/70 bg-bg/75 pr-[10px] pl-[14px] backdrop-blur-md"
    data-tauri-drag-region
  >
    <div class="flex min-w-0 items-center gap-[8px]" data-tauri-drag-region>
      <span class="flex *:pointer-events-none" data-tauri-drag-region><Mark size={20} /></span>
      <span class="max-w-[160px] truncate text-[13px] font-medium" title={shot?.fileName} data-tauri-drag-region>
        {shot?.fileName ?? ""}
      </span>
    </div>

    <!-- 그리기 도구 + Undo/Redo -->
    <div
      class="flex items-center gap-[2px] rounded-[8px] border border-border/50 bg-surface/35 p-[3px] backdrop-blur-sm"
      role="toolbar"
      aria-label={t.title}
    >
      {#each TOOLS as item (item.id)}
        <button
          type="button"
          title={item.label}
          aria-label={item.label}
          aria-pressed={tool === item.id}
          disabled={!bitmap}
          class={[
            "grid size-[28px] place-items-center rounded-[6px] transition-colors duration-100 motion-reduce:transition-none",
            "disabled:pointer-events-none disabled:opacity-40",
            tool === item.id
              ? "bg-tomato-soft text-tomato-text"
              : "text-text-muted hover:bg-divider/65 hover:text-text",
          ]}
          onclick={() => selectTool(item.id)}
        >
          <Icon
            name={item.icon}
            size={16}
            accent={item.id === "pen" ? penColor : item.id === "highlighter" ? highlighterColor : undefined}
          />
        </button>
      {/each}

      <button
        type="button"
        title={t.tools.ocr}
        aria-label={t.tools.ocr}
        aria-pressed={ocrMode}
        disabled={!bitmap}
        class={[
          "grid size-[28px] place-items-center rounded-[6px] transition-colors duration-100 motion-reduce:transition-none disabled:pointer-events-none disabled:opacity-40",
          ocrMode ? "bg-tomato-soft text-tomato-text" : "text-text-muted hover:bg-divider/65 hover:text-text",
        ]}
        onclick={() => void enterOcrMode()}
      ><Icon name="scan-text" size={16} /></button>

      <div class="mx-[4px] h-[16px] w-px bg-divider/70" aria-hidden="true"></div>

      <button
        type="button"
        title={t.undo}
        aria-label={t.undo}
        disabled={!canUndo}
        class="grid size-[28px] place-items-center rounded-[6px] text-text-muted transition-colors duration-100 hover:bg-divider/65 hover:text-text disabled:pointer-events-none disabled:opacity-35 motion-reduce:transition-none"
        onclick={undo}
      >
        <Icon name="undo" size={16} />
      </button>
      <button
        type="button"
        title={t.redo}
        aria-label={t.redo}
        disabled={!canRedo}
        class="grid size-[28px] place-items-center rounded-[6px] text-text-muted transition-colors duration-100 hover:bg-divider/65 hover:text-text disabled:pointer-events-none disabled:opacity-35 motion-reduce:transition-none"
        onclick={redo}
      >
        <Icon name="redo" size={16} />
      </button>
    </div>

    <!-- 복사 / 저장 / 창 제어 -->
    <div class="flex shrink-0 items-center gap-[6px]">
      <button
        type="button"
        disabled={!bitmap || saving || copying}
        title={`${t.copy} (Ctrl+C)`}
        aria-label={doneAction === "copy" ? t.copied : t.copy}
        class={[
          "grid size-[30px] place-items-center rounded-[8px] border transition-colors duration-100 disabled:opacity-45 motion-reduce:transition-none",
          doneAction === "copy"
            ? "border-tomato bg-tomato-soft text-tomato-text"
            : "border-border/60 bg-surface/45 hover:bg-divider/70 active:bg-border/70",
        ]}
        onclick={() => void copyImage()}
      >
        <Icon name={doneAction === "copy" ? "check" : "copy"} size={15} />
      </button>
      <button
        type="button"
        disabled={!bitmap || saving || copying}
        title={`${t.save} (Ctrl+S)`}
        aria-label={saving ? t.saving : doneAction === "save" ? t.saved : t.save}
        aria-busy={saving}
        class="grid size-[30px] place-items-center rounded-[8px] bg-tomato text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:opacity-45"
        onclick={() => void saveImage()}
      >
        <Icon name={doneAction === "save" ? "check" : "save"} size={15} />
      </button>

      <div class="ml-[2px] flex items-center gap-[2px]">
        <IconButton icon="minus" iconSize={15} label={t.minimize} onclick={minimizeWindow} />
        <IconButton icon="maximize" iconSize={14} label={t.maximize} onclick={toggleMaximizeWindow} />
        <IconButton icon="x" iconSize={16} label={t.close} onclick={closeWindow} />
      </div>
    </div>
  </header>

  <!-- 도구 옵션 줄 (도구가 선택된 편집 모드에서만 표시) -->
  {#if tool !== null || ocrMode}
    <div
      class="flex h-[38px] shrink-0 items-center justify-center gap-[12px] border-b border-divider/65 bg-surface/35 px-[16px] text-[12px] backdrop-blur-sm"
    >
    {#if usesColor}
      {@const palette = tool === "highlighter" ? HIGHLIGHTER_COLORS : PEN_COLORS}
      <div class="flex items-center gap-[6px]">
        {#each palette as swatch (swatch.hex)}
          <button
            type="button"
            title={swatch.label}
            aria-label={swatch.label}
            aria-pressed={activeColor === swatch.hex}
            class={[
              "size-[18px] rounded-full border border-border transition-transform duration-100 motion-reduce:transition-none",
              activeColor === swatch.hex ? "scale-110 outline-2 outline-offset-2 outline-tomato" : "hover:scale-105",
            ]}
            style="background-color: {swatch.hex}"
            onclick={() => setColor(swatch.hex)}
          ></button>
        {/each}
      </div>
      <div class="h-[14px] w-px bg-divider" aria-hidden="true"></div>
      <div class="flex items-center gap-[4px]">
        {#each STROKE_WIDTHS as w, idx (w.key)}
          <button
            type="button"
            aria-pressed={thicknessIndex === idx}
            class={[
              "rounded-[6px] px-[8px] py-[3px] transition-colors duration-100 motion-reduce:transition-none",
              thicknessIndex === idx
                ? "bg-tomato-soft font-medium text-tomato-text"
                : "text-text-muted hover:bg-divider hover:text-text",
            ]}
            onclick={() => (thicknessIndex = idx as 0 | 1 | 2)}
          >
            {t.thickness[w.key]}
          </button>
        {/each}
      </div>
    {:else if tool === "mosaic"}
      <div class="flex items-center gap-[2px]" role="group" aria-label={t.tools.mosaic}>
        <button
          type="button"
          title={t.mosaicMode.brush}
          aria-label={t.mosaicMode.brush}
          aria-pressed={mosaicMode === "brush"}
          class={[
            "grid size-[26px] place-items-center rounded-[6px] transition-colors duration-100 motion-reduce:transition-none",
            mosaicMode === "brush"
              ? "bg-tomato-soft text-tomato-text"
              : "text-text-muted hover:bg-divider/65 hover:text-text",
          ]}
          onclick={() => {
            cancelActivePointer();
            mosaicMode = "brush";
          }}
        >
          <Icon name="mosaic-pen" size={16} />
        </button>
        <button
          type="button"
          title={t.mosaicMode.rect}
          aria-label={t.mosaicMode.rect}
          aria-pressed={mosaicMode === "rect"}
          class={[
            "grid size-[26px] place-items-center rounded-[6px] transition-colors duration-100 motion-reduce:transition-none",
            mosaicMode === "rect"
              ? "bg-tomato-soft text-tomato-text"
              : "text-text-muted hover:bg-divider/65 hover:text-text",
          ]}
          onclick={() => {
            cancelActivePointer();
            mosaicMode = "rect";
          }}
        >
          <Icon name="square-dashed" size={15} />
        </button>
      </div>
      <div class="h-[14px] w-px bg-divider/70" aria-hidden="true"></div>
      <div class="flex items-center gap-[4px]">
        {#each MOSAIC_SIZES as m, idx (m.key)}
          <button
            type="button"
            aria-pressed={mosaicIndex === idx}
            class={[
              "rounded-[6px] px-[8px] py-[3px] transition-colors duration-100 motion-reduce:transition-none",
              mosaicIndex === idx
                ? "bg-tomato-soft font-medium text-tomato-text"
                : "text-text-muted hover:bg-divider hover:text-text",
            ]}
            onclick={() => (mosaicIndex = idx as 0 | 1 | 2)}
          >
            {t.mosaicSize[m.key]}
          </button>
        {/each}
      </div>
    {:else if tool === "eraser"}
      <span class="text-text-muted">{t.eraserHint}</span>
    {:else if tool === "crop"}
      <span class="text-text-muted tabular-nums">{Math.round(cropDraft.w)} × {Math.round(cropDraft.h)}</span>
      <button
        type="button"
        class="rounded-[6px] border border-border/60 bg-surface/45 px-[8px] py-[3px] text-text transition-colors duration-100 hover:bg-divider/70"
        onclick={resetCrop}
      >
        {t.cropReset}
      </button>
      <button
        type="button"
        class="rounded-[6px] border border-border/60 bg-surface/45 px-[8px] py-[3px] text-text transition-colors duration-100 hover:bg-divider/70"
        onclick={cancelCrop}
      >
        {t.cropCancel}
      </button>
      <button
        type="button"
        class="inline-flex items-center gap-[4px] rounded-[6px] bg-tomato px-[10px] py-[3px] font-bold text-on-tomato transition-opacity duration-100 hover:opacity-90"
        onclick={applyCrop}
      >
        <Icon name="check" size={13} />
        {t.cropApply}
      </button>
    {:else if ocrMode}
      <span class="text-text-muted">{ocrLoading ? t.ocrLoading : ocrError ?? (ocrLines.length ? t.ocrHint : t.ocrEmpty)}</span>
      <button
        type="button"
        disabled={ocrLoading || !ocrLines.length}
        class="rounded-[6px] border border-border/60 bg-surface/45 px-[9px] py-[3px] text-text transition-colors hover:bg-divider/70 disabled:opacity-45"
        onclick={() => void copyOcrText()}
      >{t.ocrCopySelected}</button>
      <button
        type="button"
        class="rounded-[6px] px-[8px] py-[3px] text-text-muted transition-colors hover:bg-divider/70 hover:text-text"
        onclick={() => { ocrMode = false; window.getSelection()?.removeAllRanges(); }}
      >{t.ocrClear}</button>
    {/if}
    </div>
  {/if}

  <!-- 캔버스 작업 영역 -->
  <main
    bind:this={stageEl}
    oncontextmenu={openMenu}
    class={["relative flex min-h-0 flex-1", zoomMode === "actual" ? "overflow-auto" : "overflow-hidden"]}
  >
    <div class="m-auto shrink-0 p-[16px]">
      {#if loading}
        <p class="m-0 text-[13px] text-text-muted">{t.loading}</p>
      {:else if loadError}
        <p class="m-0 text-[13px] text-tomato-text" role="alert">{loadError}</p>
      {:else if bitmap}
        <div class="relative" style="width: {displayLayout.width}px; height: {displayLayout.height}px">
          <canvas
            bind:this={canvasEl}
            style="width: {displayLayout.width}px; height: {displayLayout.height}px; cursor: {canvasCursor}; touch-action: none;"
            class="block rounded-[4px] border border-border bg-surface shadow-sm"
            {onpointerdown}
            {onpointermove}
            {onpointerup}
            onpointercancel={onpointerup}
          ></canvas>
          {#if ocrMode && ocrLines.length}
            {@const ocrWords = ocrLines.flatMap((line) => line.words)}
            <div class="ocr-overlay" aria-label={t.tools.ocr}>
              {#each ocrWords as word, i (i)}
                {@const x = (word.x - viewRect.x) * displayLayout.scale}
                {@const y = (word.y - viewRect.y) * displayLayout.scale}
                {@const right = (word.x + word.width - viewRect.x) * displayLayout.scale}
                {@const bottom = (word.y + word.height - viewRect.y) * displayLayout.scale}
                {#if right > 0 && bottom > 0 && x < displayLayout.width && y < displayLayout.height}
                  <span
                    class="ocr-word"
                    style="left:{Math.max(0, x)}px;top:{Math.max(0, y)}px;width:{Math.max(1, Math.min(displayLayout.width, right) - Math.max(0, x))}px;height:{Math.max(1, Math.min(displayLayout.height, bottom) - Math.max(0, y))}px;font-size:{Math.max(8, word.height * displayLayout.scale)}px"
                  >{word.text}</span>
                {/if}
              {/each}
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </main>

  {#if headerSizeLabel && bitmap}
    <button
      type="button"
      title={zoomMode === "actual" ? t.zoomFit : t.zoomActual}
      aria-label={`${headerSizeLabel}, ${zoomPercent}%`}
      aria-pressed={zoomMode === "actual"}
      class="absolute right-[14px] bottom-[12px] z-10 rounded-[6px] border border-border/70 bg-bg/85 px-[7px] py-[4px] text-[10px] text-text-muted shadow-sm backdrop-blur-sm transition-colors hover:text-text"
      onclick={toggleActualSize}
    >{headerSizeLabel} ({zoomPercent}%)</button>
  {/if}

  {#if menu}
    <div
      bind:this={menuEl}
      role="menu"
      aria-label={t.menuLabel}
      style="left: {menu.x}px; top: {menu.y}px;"
      class="fixed z-40 min-w-[180px] rounded-[10px] border border-border bg-surface p-1 shadow-md"
    >
      <button type="button" role="menuitem" class="flex w-full items-center justify-between gap-3 rounded-[7px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider" onclick={() => runMenu(copyImage)}>
        <span>{t.copy}</span>
        <span class="text-[11px] text-text-muted">Ctrl+C</span>
      </button>
      <button type="button" role="menuitem" class="flex w-full items-center justify-between gap-3 rounded-[7px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider" onclick={() => runMenu(saveImage)}>
        <span>{t.save}</span>
        <span class="text-[11px] text-text-muted">Ctrl+S</span>
      </button>
      {#if savedName}
        <div class="my-1 border-t border-divider" role="separator"></div>
        <button type="button" role="menuitem" class="flex w-full items-center justify-between gap-3 rounded-[7px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider" onclick={() => runMenu(revealSaved)}>
          <span>{t.reveal}</span>
        </button>
      {/if}
    </div>
  {/if}

  <Toast />
</div>

<style>
  .window-enter {
    animation: enter 160ms var(--ease-out);
  }
  .ocr-overlay { position: absolute; inset: 0; user-select: text; }
  .ocr-word { position: absolute; overflow: hidden; color: transparent; line-height: 1; white-space: pre; user-select: text; cursor: text; }
  .ocr-word::selection { color: transparent; background: rgba(214, 58, 36, 0.35); }
  @keyframes enter {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .window-enter {
      animation-name: fade;
    }
    @keyframes fade {
      from {
        opacity: 0;
      }
    }
  }
</style>
