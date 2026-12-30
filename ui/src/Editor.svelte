<script lang="ts">
  // `quick`이면 영역 캡처 창: 얼린 화면 전체를 덮고, 고른 영역(`crop`) 밖을 어둡게 가린 채 같은 도구로 그립니다.
  // 간단 스크린샷 편집 창: 객체 선택, 펜, 형광펜, 지우개, 화살표, 사각형, 숫자 스탬프, 모자이크, 자르기, 중간 잘라내기, Undo/Redo, 복사, Catchup 저장.
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { onMount, tick } from "svelte";
  import { devicePixelRatio } from "svelte/reactivity/window";
import {
    copyEditedImage,
    copyText,
    getCaptureFrame,
    getShot,
    getShotImage,
    recognizeShotText,
    reveal,
    revealEdited,
    revealEditedPath,
    saveCapture,
    saveEditedImage,
    saveEditedImageAs,
    showCapture,
  } from "./lib/api";
  import Icon, { type IconName } from "./lib/components/Icon.svelte";
  import IconButton from "./lib/components/IconButton.svelte";
  import Mark from "./lib/components/Mark.svelte";
  import Toast from "./lib/components/Toast.svelte";
  import {
    bandBetween,
    cloneKept,
    composeKept,
    cutKept,
    cutOps,
    dragAxis,
    hitBand,
    keepAll,
    mapOcrLines,
    MIN_CUT_SIZE,
    moveBand,
    sameKept,
    spanOf,
    type Band,
    type BandHandle,
    type Kept,
  } from "./lib/editor/cut";
  import { getHighlighterCursorPath, getHighlighterNib } from "./lib/editor/highlighter";
  import {
    cloneOps,
    constrainPoint45,
    constrainSquareEnd,
    DEFAULT_HIGHLIGHTER_COLOR,
    DEFAULT_PEN_COLOR,
    HIGHLIGHTER_COLORS,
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
  import { parseFrame, placeBar } from "./lib/editor/quick";
  import {
    boundsOfPoints,
    cursorForShapeHandle,
    hitTestOp,
    hitTestSelectedShape,
    moveObjects,
    moveSelectedShape,
    opsInMarquee,
    pickObject,
    resizeSelectedShape,
    staysSelected,
    toggleSelection,
    type ShapeHandle,
  } from "./lib/editor/selection";
  import {
    findStampAt,
    nextStampNumber,
    stampFontSize,
    stampInk,
    stampRing,
    type StampOp,
  } from "./lib/editor/stamp";
  import { ko } from "./lib/i18n/ko";
  import { showError, showToast } from "./lib/toast.svelte";
import { EVENTS, type EditorOpenPayload, type OcrLine, type ShotDto } from "./lib/types";

  const { quick = false }: { quick?: boolean } = $props();

  const t = ko.editor;

  type ToolItem = { id: Tool; icon: IconName; label: string };
  /** 상단 버튼 하나. 도구가 둘 이상이면 묶음이고, 옵션 줄 맨 왼쪽에서 서로 바꿉니다(첫 도구가 기본). */
  type ToolSlot = { id: string; tools: readonly [ToolItem, ...ToolItem[]] };

  const DRAW_SLOTS: readonly ToolSlot[] = [
    { id: "pen", tools: [{ id: "pen", icon: "pen", label: t.tools.pen }] },
    { id: "highlighter", tools: [{ id: "highlighter", icon: "highlighter", label: t.tools.highlighter }] },
    { id: "mosaic", tools: [{ id: "mosaic", icon: "mosaic", label: t.tools.mosaic }] },
    { id: "eraser", tools: [{ id: "eraser", icon: "eraser", label: t.tools.eraser }] },
    {
      id: "marks",
      tools: [
        { id: "rect", icon: "square", label: t.tools.rect },
        { id: "stamp", icon: "number-stamp", label: t.tools.stamp },
        { id: "arrow", icon: "arrow-up-right", label: t.tools.arrow },
        { id: "select", icon: "mouse-pointer", label: t.tools.select },
      ],
    },
  ];
  const IMAGE_SLOTS: readonly ToolSlot[] = [
    {
      id: "trim",
      tools: [
        { id: "crop", icon: "crop", label: t.tools.crop },
        { id: "cut", icon: "cut-middle", label: t.tools.cut },
      ],
    },
  ];
  const GROUPS = [...DRAW_SLOTS, ...IMAGE_SLOTS].filter((slot) => slot.tools.length > 1);

  /** 띠를 새로 긋거나(`origin` 없음) 고른 띠를 다듬는 중. */
  type CutAction = { kind: BandHandle; origin: Band | null; start: Point };

  type CropHandle = "move" | "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w" | "new";

  let shot = $state<ShotDto | null>(null);
  /** 불러온 원본. `bitmap`은 여기서 `kept`만 이은 것이고, 잘라낸 적이 없으면 원본 그대로입니다. */
  let source: ImageBitmap | null = null;
  let bitmap = $state<ImageBitmap | null>(null);
  let kept = $state<Kept>(keepAll(1, 1));
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let saving = $state(false);
  let copying = $state(false);
  /** 방금 끝난 복사·저장. 아이콘만 있는 버튼에서 잠깐 체크 표시로 알려 줍니다. */
  let doneAction = $state<"copy" | "save" | null>(null);
  let doneTimer: ReturnType<typeof setTimeout> | undefined;

  /** 이 창에서 마지막으로 저장한 대상. 저장한 뒤에만 "폴더에서 보기"를 보여 줍니다. */
  let savedTarget = $state<{ kind: "name" | "path"; value: string } | null>(null);
  /** 우클릭 메뉴 위치(창 좌표)와 종류. */
  let menu = $state<{ kind: "canvas" | "header"; x: number; y: number } | null>(null);
  let menuEl = $state<HTMLDivElement>();
  let headerEl = $state<HTMLElement>();
  let initialShotId = $state<number | null>(null);

  function revealSaved() {
    if (!savedTarget) return;
    if (savedTarget.kind === "name") {
      revealEdited(savedTarget.value).catch(showError);
    } else {
      revealEditedPath(savedTarget.value).catch(showError);
    }
  }

  function revealCurrentShot() {
    if (!shot) return;
    reveal(shot.id).catch(showError);
  }

  function reloadCurrentShot() {
    const id = shot?.id ?? initialShotId;
    if (id !== null && Number.isFinite(id) && id > 0) {
      void loadShot(id);
    }
  }

  function isOcrMenuTarget(target: EventTarget | null): boolean {
    return ocrMode && target instanceof Element && target.closest(".ocr-overlay") !== null;
  }

  function handleWindowContextMenu(e: MouseEvent) {
    if (isOcrMenuTarget(e.target)) return;
    e.preventDefault();
    if (headerEl && e.target instanceof Node && headerEl.contains(e.target)) {
      openHeaderMenu(e);
    }
  }

  function openMenu(e: MouseEvent) {
    // OCR 글자 선택 중에는 기본 메뉴(텍스트 복사)를 그대로 둡니다.
    if (isOcrMenuTarget(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    if (!bitmap || quick) return;
    hoverPt = null;
    const width = 220;
    const height = savedTarget ? 156 : 114;
    menu = {
      kind: "canvas",
      x: Math.min(e.clientX, window.innerWidth - width - 8),
      y: Math.min(e.clientY, window.innerHeight - height - 8),
    };
  }

  function openHeaderMenu(e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    if (e.target instanceof Element && e.target.closest("button, [role='toolbar']")) {
      menu = null;
      return;
    }
    hoverPt = null;
    const width = 160;
    const height = 84;
    menu = {
      kind: "header",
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
  /** 원본 이미지 좌표의 OCR 결과. 화면과 복사에는 잘라낸 부분을 뺀 `ocrLines`를 씁니다. */
  let sourceOcrLines = $state<OcrLine[]>([]);
  const ocrLines = $derived(mapOcrLines(sourceOcrLines, kept));
  let ocrError = $state<string | null>(null);
  let ocrSeq = 0;

  let tool = $state<Tool | null>(null);
  let toolBeforeCrop = $state<Tool | null>(null);
  /** 묶음마다 마지막에 쓴 도구. 묶음 버튼은 이 도구의 아이콘으로 보이고, 누르면 바로 이 도구를 켭니다. */
  let lastInGroup = $state<Record<string, Tool>>({});
  const activeGroup = $derived(GROUPS.find((slot) => slot.tools.some((item) => item.id === tool)));
  let penColor = $state<string>(DEFAULT_PEN_COLOR);
  let highlighterColor = $state<string>(DEFAULT_HIGHLIGHTER_COLOR);
  let thicknessIndex = $state<0 | 1 | 2>(1);
  let mosaicIndex = $state<0 | 1 | 2>(1);
  let mosaicMode = $state<MosaicMode>("brush");

  let crop = $state<Rect>({ x: 0, y: 0, w: 1, h: 1 });
  let cropDraft = $state<Rect>({ x: 0, y: 0, w: 1, h: 1 });
  let cutBand = $state<Band | null>(null);
  let ops = $state<EditorOp[]>([]);
  /** 영역 캡처: 영역을 골랐는지, 지금 영역을 끌고 있는지, 도구 모음의 실제 크기. */
  let regionPicked = $state(false);
  let regionDragging = $state(false);
  let quickBarSize = $state({ w: 0, h: 0 });
  let draftOp = $state<EditorOp | null>(null);
  /** 고른 주석의 `ops` 번호. 그리는 도구를 켠 동안에는 하나만 고릅니다. */
  let selection = $state<number[]>([]);
  /** 주석을 고르려고 끌고 있는 영역. 클릭과 구분될 만큼 끌었을 때부터 있습니다. */
  let marquee = $state<Rect | null>(null);
  let hoverPt = $state<Point | null>(null);

  /** 이미 있는 주석을 고르는 중인지. 편집 창에서는 도구를 고르지 않아도 객체 선택 도구와 똑같이 움직입니다. */
  const selecting = $derived(tool === "select" || (tool === null && !quick && !ocrMode));
  const selectedOps = $derived(selection.flatMap((i) => ops[i] ?? []));
  /** 하나만 골랐을 때의 번호와 주석. 크기 조절 핸들은 이때만 있습니다. */
  const selectedOpIndex = $derived(selection.length === 1 ? (selection[0] ?? null) : null);
  const selectedOp = $derived<EditorOp | null>(
    selectedOpIndex === null ? null : (ops[selectedOpIndex] ?? null),
  );
  /**
   * 옵션 줄에 보일 색·굵기의 기준 도구. 객체 선택 도구이거나 도구가 없으면 고른 주석을 그린 도구를 따릅니다.
   * 여러 개를 골랐으면 같은 색상표를 쓰는 것끼리만 옵션을 보이고, 섞여 있으면 없습니다.
   */
  const optionTool = $derived.by<Tool | null>(() => {
    if (tool !== null && tool !== "select") return tool;
    const tools = new Set(selectedOps.map((op) => (op.kind === "mosaic-stroke" ? "mosaic" : op.kind)));
    const [first] = tools;
    if (!first) return null;
    if (tools.size === 1) return first;
    return tools.has("highlighter") || tools.has("mosaic") ? null : "pen";
  });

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
    return quick || tool === "crop" ? { x: 0, y: 0, w: bitmap.width, h: bitmap.height } : crop;
  });

  const displayLayout = $derived.by(() => {
    if (quick) {
      // 얼린 화면의 픽셀이 모니터 픽셀과 1:1이어야 흐려지지 않습니다. 창 크기(CSS px)는 배율에 따라
      // 반올림돼 있으므로 쓰지 않고, 배율로 바로 나눕니다.
      const scale = 1 / (devicePixelRatio.current ?? 1);
      return { scale, width: viewRect.w * scale, height: viewRect.h * scale };
    }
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

  /** 고른 영역의 화면 좌표와 그 둘레의 도구 모음 자리. */
  const quickRegion = $derived.by<Rect>(() => {
    const s = displayLayout.scale;
    return { x: cropDraft.x * s, y: cropDraft.y * s, w: cropDraft.w * s, h: cropDraft.h * s };
  });
  const quickBar = $derived(placeBar(quickRegion, quickBarSize, stageSize));

  const zoomPercent = $derived(Math.max(1, Math.round(displayLayout.scale * 100)));

  /** 고른 주석들의 공통 값. 서로 다르면 `null`(옵션 줄에서 아무것도 켜지 않음), 고른 것이 없으면 `fallback`. */
  function commonOption<T>(values: readonly T[], fallback: T): T | null {
    const [first = fallback] = values;
    return values.every((value) => value === first) ? first : null;
  }
  const activeColor = $derived(
    commonOption(
      selectedOps.flatMap((op) => ("color" in op ? op.color : [])),
      optionTool === "highlighter" ? highlighterColor : penColor,
    ),
  );
  const activeThicknessIndex = $derived(
    commonOption<number>(
      selectedOps.flatMap((op) => {
        if (!("color" in op)) return [];
        const key = strokeWidthKey(op.kind);
        const idx = STROKE_WIDTHS.findIndex((w) => w[key] === op.width);
        return idx >= 0 ? idx : thicknessIndex;
      }),
      thicknessIndex,
    ),
  );
  const activeMosaicIndex = $derived(
    commonOption<number>(
      selectedOps.flatMap((op) => {
        if (!("blockSize" in op)) return [];
        const idx = MOSAIC_SIZES.findIndex((m) => m.blockSize === op.blockSize);
        return idx >= 0 ? idx : mosaicIndex;
      }),
      mosaicIndex,
    ),
  );
  const usesColor = $derived(
    optionTool === "pen" ||
      optionTool === "highlighter" ||
      optionTool === "arrow" ||
      optionTool === "rect" ||
      optionTool === "stamp",
  );

  const highlighterWidth = $derived(STROKE_WIDTHS[thicknessIndex].highlighter);
  const highlighterNib = $derived(getHighlighterNib(highlighterWidth));
  const highlighterCursorPath = $derived(getHighlighterCursorPath(highlighterWidth));
  /** 커서 대신 실제로 그려질 모양과 크기를 보여 주는 도구. */
  const previewTool = $derived(
    tool === "highlighter" || tool === "stamp" || (tool === "mosaic" && mosaicMode === "brush") ? tool : null,
  );
  /** 지우개로 지금 누르면 지워질 주석. 닿은 주석을 통째로 지우므로 미리 표시합니다. */
  const eraseTarget = $derived.by<EditorOp | null>(() => {
    if (tool !== "eraser" || !hoverPt || ocrMode || menu) return null;
    const index = eraserHit(hoverPt);
    return index === null ? null : (ops[index] ?? null);
  });
  /** 영역 캡처에서 도구 없이 지금 누르면 골라질 주석. 영역을 옮기는 것과 구분되게 미리 표시합니다. */
  const grabTarget = $derived.by<EditorOp | null>(() => {
    if (!quick || tool !== null || !hoverPt || menu) return null;
    const hit = regionObjectAt(hoverPt);
    return hit && !selection.includes(hit.index) ? (ops[hit.index] ?? null) : null;
  });
  /** 지금 커서 자리에 보일 미리보기. 스탬프는 이미 찍은 것 위(이동 커서)에서는 숨깁니다. */
  const cursorPreview = $derived.by(() => {
    if (!previewTool || !hoverPt || !bitmap || ocrMode || menu) return null;
    if (previewTool === "highlighter") {
      return { kind: previewTool, at: hoverPt, radius: Math.max(highlighterNib.halfExtentX, highlighterNib.halfExtentY) };
    }
    if (previewTool === "mosaic") {
      return { kind: previewTool, at: hoverPt, radius: MOSAIC_SIZES[mosaicIndex].brushWidth / 2 };
    }
    if (shapeHoverCursor !== "crosshair") return null;
    const op = newStamp(hoverPt, bitmap);
    return { kind: previewTool, at: op.at, radius: op.width / 2, op };
  });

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
    savedTarget = null;
    menu = null;
    selection = [];
    hoverPt = null;
    try {
      const [meta, bytes] = await Promise.all([getShot(id), getShotImage(id)]);
      if (seq !== loadSeq) return;
      const decoded = await createImageBitmap(new Blob([bytes]));
      if (seq !== loadSeq) {
        decoded.close();
        return;
      }
      closeBitmaps();
      shot = meta;
      source = decoded;
      bitmap = decoded;
      kept = keepAll(decoded.width, decoded.height);
      cutBand = null;
      const full: Rect = { x: 0, y: 0, w: decoded.width, h: decoded.height };
      crop = { ...full };
      cropDraft = { ...full };
      ops = [];
      draftOp = null;
      history = [{ crop: { ...full }, ops: [], kept: keepAll(decoded.width, decoded.height) }];
      historyIndex = 0;
      cancelActivePointer();
      tool = null;
      ocrMode = false;
      ocrSeq += 1;
      sourceOcrLines = [];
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

  /** 영역 캡처: 찍어 둔 화면을 가져와 다 그린 다음에 창을 보입니다. 실패하면 숨은 창이 남지 않게 닫습니다. */
  async function loadCapture() {
    try {
      const { width, height, rgba } = parseFrame(await getCaptureFrame());
      const decoded = await createImageBitmap(new ImageData(rgba, width, height));
      source = decoded;
      bitmap = decoded;
      kept = keepAll(width, height);
      crop = { x: 0, y: 0, w: width, h: height };
      cropDraft = { ...crop };
      // 숨은 창에서는 ResizeObserver가 늦게 올 수 있어 크기를 직접 잽니다.
      stageSize = { w: window.innerWidth, h: window.innerHeight };
      loading = false;
      await tick();
      await showCapture();
    } catch (err) {
      console.error("capture load failed", err);
      closeWindow();
    }
  }

  function closeBitmaps() {
    if (bitmap !== source) bitmap?.close();
    source?.close();
    source = null;
    bitmap = null;
  }

  /** 원본에서 `next`만 이어 붙인 이미지로 바꿉니다. 만들지 못하면 그대로 두고 `false`. */
  function setKept(next: Kept): boolean {
    if (!source) return false;
    const whole = sameKept(next, keepAll(source.width, source.height));
    const composed = whole ? source : composeKept(source, next);
    if (!composed) return false;
    if (bitmap !== source) bitmap?.close();
    bitmap = composed;
    kept = cloneKept(next);
    return true;
  }

  function restoreKept(next: Kept) {
    cutBand = null;
    cutAction = null;
    if (!sameKept(next, kept)) setKept(next);
  }

  function pushSnapshot() {
    const next: EditorSnapshot = {
      crop: { ...crop },
      ops: cloneOps(ops),
      kept: cloneKept(kept),
    };
    history = [...history.slice(0, historyIndex + 1), next];
    historyIndex = history.length - 1;
  }

  function undo() {
    if (!canUndo) return;
    historyIndex -= 1;
    const snap = history[historyIndex];
    if (!snap) return;
    restoreKept(snap.kept);
    crop = { ...snap.crop };
    cropDraft = { ...snap.crop };
    ops = cloneOps(snap.ops);
    draftOp = null;
    selection = [];
    shapeAction = null;
    shapeHoverCursor = "crosshair";
    if (tool === "crop") tool = toolBeforeCrop;
  }

  function redo() {
    if (!canRedo) return;
    historyIndex += 1;
    const snap = history[historyIndex];
    if (!snap) return;
    restoreKept(snap.kept);
    crop = { ...snap.crop };
    cropDraft = { ...snap.crop };
    ops = cloneOps(snap.ops);
    draftOp = null;
    selection = [];
    shapeAction = null;
    shapeHoverCursor = "crosshair";
    if (tool === "crop") tool = toolBeforeCrop;
  }

  function selectTool(next: Tool) {
    cancelActivePointer();
    // 방금 그린 도형을 고른 채 객체 선택으로 바꾸면 그대로 이어서 다듬습니다.
    if (next !== "select" || tool === "select") selection = [];
    shapeHoverCursor = "crosshair";
    hoverPt = null;
    ocrMode = false;
    cutBand = null;
    cutHoverCursor = "crosshair";
    if (next === tool) {
      if (tool === "crop") cropDraft = { ...crop };
      tool = null;
      return;
    }
    if (next === "crop") {
      // 같은 묶음의 중간 잘라내기에서 넘어왔으면 자르기를 끝낸 뒤 그리로 되돌아가지 않습니다.
      toolBeforeCrop = tool === "cut" ? null : tool;
      cropDraft = { ...crop };
      cropHoverCursor = "crosshair";
    }
    tool = next;
    const group = GROUPS.find((slot) => slot.tools.some((item) => item.id === next));
    if (group) lastInGroup[group.id] = next;
  }

  async function enterOcrMode() {
    cancelActivePointer();
    selection = [];
    shapeHoverCursor = "crosshair";
    hoverPt = null;
    cutBand = null;
    tool = null;
    ocrMode = true;
    ocrError = null;
    if (sourceOcrLines.length || !shot) return;
    const seq = ++ocrSeq;
    ocrLoading = true;
    try {
      sourceOcrLines = await recognizeShotText(shot.id);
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

  /** 고른 띠를 들어내고 양쪽(가로 띠는 위아래, 세로 띠는 좌우)을 잇습니다. 이어서 또 잘라낼 수 있게 도구는 그대로 둡니다. */
  function applyCut() {
    if (!bitmap || tool !== "cut" || !cutBand) return;
    const band = { ...cutBand };
    const size = band.axis === "x" ? bitmap.width : bitmap.height;
    cancelActivePointer();
    if (!setKept(cutKept(kept, band))) {
      showError(t.cutFailed);
      return;
    }
    ops = cutOps(ops, band, size);
    crop = band.axis === "x" ? { ...crop, w: crop.w - band.len } : { ...crop, h: crop.h - band.len };
    cropDraft = { ...crop };
    cutBand = null;
    cutHoverCursor = "crosshair";
    pushSnapshot();
  }

  /** 저장·복사 전에, 고르기만 하고 적용하지 않은 자르기를 적용합니다. */
  function applyPending() {
    if (tool === "cut") applyCut();
    else if (tool === "crop") applyCrop();
  }

  function toggleActualSize() {
    if (!bitmap) return;
    zoomMode = zoomMode === "actual" ? "fit" : "actual";
    if (zoomMode === "fit") {
      stageEl?.scrollTo({ left: 0, top: 0 });
    }
  }

  function setColor(hex: string) {
    if (optionTool === "highlighter") highlighterColor = hex;
    else penColor = hex;
    updateSelected((op) => ("color" in op && op.color !== hex ? { ...op, color: hex } : op));
  }

  /** 고른 주석을 모두 바꾸고, 하나라도 달라졌으면 실행 취소 한 단계로 남깁니다. */
  function updateSelected(change: (op: EditorOp) => EditorOp) {
    let changed = false;
    const next = ops.map((op, i) => {
      if (!selection.includes(i)) return op;
      const updated = change(op);
      if (updated !== op) changed = true;
      return updated;
    });
    if (!changed) return;
    ops = next;
    pushSnapshot();
  }

  /** 주석의 굵기(스탬프는 지름)가 `STROKE_WIDTHS`의 어느 값인지. */
  function strokeWidthKey(
    kind: "pen" | "highlighter" | "arrow" | "rect" | "stamp",
  ): "pen" | "highlighter" | "shape" | "stamp" {
    return kind === "arrow" || kind === "rect" ? "shape" : kind;
  }

  function setMosaicSize(idx: 0 | 1 | 2) {
    mosaicIndex = idx;
    const { blockSize, brushWidth } = MOSAIC_SIZES[idx];
    updateSelected((op) => {
      if (!("blockSize" in op) || op.blockSize === blockSize) return op;
      return op.kind === "mosaic" ? { ...op, blockSize } : { ...op, blockSize, width: brushWidth };
    });
  }

  function setThickness(idx: 0 | 1 | 2) {
    thicknessIndex = idx;
    const bmp = bitmap;
    if (!bmp) return;
    updateSelected((op) => {
      if (!("color" in op)) return op;
      const width = STROKE_WIDTHS[idx][strokeWidthKey(op.kind)];
      if (op.width === width) return op;
      const next: EditorOp = { ...op, width };
      // 가장자리의 스탬프를 키웠을 때 이미지 밖으로 잘리지 않게 안쪽으로 당깁니다.
      return next.kind === "stamp" ? moveSelectedShape(next, { x: 0, y: 0 }, bmp.width, bmp.height) : next;
    });
  }

  function deleteSelected() {
    if (!selection.length) return;
    ops = ops.filter((_, i) => !selection.includes(i));
    selection = [];
    shapeAction = null;
    shapeHoverCursor = "crosshair";
    pushSnapshot();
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
    const currentMarquee = marquee;
    // 영역을 끄는 동안에는 놓았을 때 골라질 주석을 미리 보여 줍니다.
    const currentSelected = currentMarquee
      ? [...new Set([...selection, ...opsInMarquee(currentOps, currentMarquee)])].flatMap((i) => currentOps[i] ?? [])
      : selectedOps;
    const currentErase = eraseTarget;
    const currentGrab = grabTarget;
    const isCrop = tool === "crop";
    const currentBand = tool === "cut" ? cutBand : null;

    const dpr = window.devicePixelRatio || 1;
    const backingW = Math.max(1, Math.round(width * dpr));
    const backingH = Math.max(1, Math.round(height * dpr));
    if (canvas.width !== backingW) canvas.width = backingW;
    if (canvas.height !== backingH) canvas.height = backingH;

    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    ctx.setTransform(dpr * scale, 0, 0, dpr * scale, 0, 0);
    // 모자이크는 흐리게 하면 가린 내용이 비치므로 점선만 두릅니다.
    const faded = currentErase && !("blockSize" in currentErase) ? currentErase : null;
    renderComposite(ctx, bmp, view, currentOps, currentDraft, faded);

    if (quick) drawRegionOverlay(ctx, bmp.width, bmp.height, regionPicked || regionDragging ? currentCropDraft : null, scale);
    if (isCrop) {
      drawCropOverlay(ctx, bmp.width, bmp.height, currentCropDraft, scale);
    } else {
      if (currentDraft?.kind === "mosaic" && currentDraft.rect.w >= 1 && currentDraft.rect.h >= 1) {
        drawMosaicGuide(ctx, currentDraft.rect, scale);
      }
      const withHandles = !currentMarquee && currentSelected.length === 1;
      for (const op of currentSelected) drawShapeSelectionOverlay(ctx, view, op, scale, withHandles);
      if (currentErase) drawShapeSelectionOverlay(ctx, view, currentErase, scale, false);
      if (currentGrab) drawShapeSelectionOverlay(ctx, view, currentGrab, scale, false);
      if (currentMarquee) drawMarquee(ctx, view, currentMarquee, scale);
      if (currentBand) drawCutOverlay(ctx, view, currentBand, scale);
    }
  });

  /** 선택 표시. 여러 개를 골랐을 때는 핸들 없이 점선만 그립니다. */
  function drawShapeSelectionOverlay(
    ctx: CanvasRenderingContext2D,
    view: Rect,
    op: EditorOp,
    scale: number,
    withHandles: boolean,
  ) {
    const inv = 1 / scale;
    ctx.save();
    ctx.translate(-view.x, -view.y);

    if (op.kind !== "stamp" && (op.kind !== "arrow" || !withHandles)) {
      const resizable = op.kind === "rect" || op.kind === "mosaic";
      const { x, y, w, h } = resizable
        ? op.rect
        : boundsOfPoints(op.kind === "arrow" ? [op.from, op.to] : op.points);
      const pad = Math.max(op.kind === "mosaic" ? 0 : op.width / 2, 2 * inv) + 2 * inv;
      const gx = x - pad;
      const gy = y - pad;
      const gw = w + pad * 2;
      const gh = h + pad * 2;

      ctx.lineWidth = 1.25 * inv;
      ctx.setLineDash([4 * inv, 3 * inv]);
      ctx.strokeStyle = "rgba(29, 23, 21, 0.72)";
      ctx.strokeRect(gx, gy, gw, gh);
      ctx.lineDashOffset = 3.5 * inv;
      ctx.strokeStyle = "rgba(255, 255, 255, 0.92)";
      ctx.strokeRect(gx, gy, gw, gh);
      ctx.setLineDash([]);

      const hs = 8 * inv;
      const corners: Point[] = resizable && withHandles
        ? [
            { x, y },
            { x: x + w, y },
            { x: x + w, y: y + h },
            { x, y: y + h },
          ]
        : [];
      ctx.fillStyle = "#FFFFFF";
      ctx.strokeStyle = "#D63A24";
      ctx.lineWidth = 1.5 * inv;
      for (const c of corners) {
        ctx.fillRect(c.x - hs / 2, c.y - hs / 2, hs, hs);
        ctx.strokeRect(c.x - hs / 2, c.y - hs / 2, hs, hs);
      }
    } else if (op.kind === "stamp") {
      ctx.lineWidth = 1.25 * inv;
      ctx.setLineDash([4 * inv, 3 * inv]);
      ctx.beginPath();
      ctx.arc(op.at.x, op.at.y, op.width / 2 + 3 * inv, 0, Math.PI * 2);
      ctx.strokeStyle = "rgba(29, 23, 21, 0.72)";
      ctx.stroke();
      ctx.lineDashOffset = 3.5 * inv;
      ctx.strokeStyle = "rgba(255, 255, 255, 0.92)";
      ctx.stroke();
    } else {
      const r = 4.5 * inv;
      ctx.fillStyle = "#FFFFFF";
      ctx.strokeStyle = "#D63A24";
      ctx.lineWidth = 1.5 * inv;
      for (const pt of [op.from, op.to]) {
        ctx.beginPath();
        ctx.arc(pt.x, pt.y, r, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();
      }
    }
    ctx.restore();
  }

  /** 객체 선택 도구로 끄는 영역. */
  function drawMarquee(ctx: CanvasRenderingContext2D, view: Rect, rect: Rect, scale: number) {
    ctx.save();
    ctx.translate(-view.x, -view.y);
    ctx.fillStyle = "rgba(214, 58, 36, 0.1)";
    ctx.fillRect(rect.x, rect.y, rect.w, rect.h);
    ctx.lineWidth = 1 / scale;
    ctx.strokeStyle = "#D63A24";
    ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);
    ctx.restore();
  }

  function drawCutOverlay(ctx: CanvasRenderingContext2D, view: Rect, band: Band, scale: number) {
    const inv = 1 / scale;
    const top = band.at - spanOf(view, band.axis).at;
    const bottom = top + band.len;
    const across = band.axis === "x" ? view.h : view.w;
    ctx.save();
    // 세로 띠는 x와 y를 맞바꾼 좌표에서 가로 띠와 똑같이 그립니다.
    if (band.axis === "x") ctx.transform(0, 1, 1, 0, 0, 0);
    ctx.fillStyle = "rgba(29, 23, 21, 0.56)";
    ctx.fillRect(0, top, across, band.len);

    ctx.lineWidth = 1.5 * inv;
    for (const y of [top, bottom]) {
      ctx.setLineDash([]);
      ctx.strokeStyle = "#FFFFFF";
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(across, y);
      ctx.stroke();
      ctx.setLineDash([5 * inv, 4 * inv]);
      ctx.strokeStyle = "#D63A24";
      ctx.stroke();
    }
    ctx.setLineDash([]);

    const hw = 22 * inv;
    const hh = 7 * inv;
    ctx.fillStyle = "#FFFFFF";
    ctx.strokeStyle = "#D63A24";
    for (const y of [top, bottom]) {
      ctx.fillRect(across / 2 - hw / 2, y - hh / 2, hw, hh);
      ctx.strokeRect(across / 2 - hw / 2, y - hh / 2, hw, hh);
    }
    ctx.restore();
  }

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
    const inv = 1 / scale;
    ctx.save();
    dimOutside(ctx, fullW, fullH, rect);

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

    drawRegionFrame(ctx, rect, scale, true);
    ctx.restore();
  }

  /** 영역 캡처: 고른 영역 밖을 어둡게 가립니다. 아직 고르지 않았으면 화면 전체를 가립니다. */
  function drawRegionOverlay(
    ctx: CanvasRenderingContext2D,
    fullW: number,
    fullH: number,
    rect: Rect | null,
    scale: number,
  ) {
    ctx.save();
    dimOutside(ctx, fullW, fullH, rect ?? { x: 0, y: 0, w: 0, h: 0 });
    // 핸들은 영역을 다시 잡을 수 있을 때(도구를 고르지 않았을 때)만 보입니다.
    if (rect) drawRegionFrame(ctx, rect, scale, tool === null);
    ctx.restore();
  }

  function dimOutside(ctx: CanvasRenderingContext2D, fullW: number, fullH: number, rect: Rect) {
    ctx.fillStyle = "rgba(29, 23, 21, 0.48)";
    ctx.fillRect(0, 0, fullW, rect.y);
    ctx.fillRect(0, rect.y + rect.h, fullW, fullH - (rect.y + rect.h));
    ctx.fillRect(0, rect.y, rect.x, rect.h);
    ctx.fillRect(rect.x + rect.w, rect.y, fullW - (rect.x + rect.w), rect.h);
  }

  /** 영역 테두리와 8개 핸들. */
  function drawRegionFrame(ctx: CanvasRenderingContext2D, rect: Rect, scale: number, withHandles: boolean) {
    const inv = 1 / scale;
    ctx.strokeStyle = "#FFFFFF";
    ctx.lineWidth = 1.5 * inv;
    ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);
    if (!withHandles) return;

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
  }

  // --- 포인터 인터랙션 ---
  let pointerId: number | null = null;
  let startPt: Point | null = null;
  let lastPt: Point | null = null;
  let eraserRemovedAny = false;
  let cropAction: { kind: CropHandle; origin: Rect; start: Point } | null = null;
  let shapeAction: {
    kind: ShapeHandle;
    /** 누른 주석의 번호. */
    index: number;
    /** 누른 순간의 `ops`. 고른 주석을 여기서부터 옮기거나 크기를 바꿉니다. */
    origin: EditorOp[];
    start: Point;
    changed: boolean;
  } | null = null;
  /** 주석을 고르려고 빈 곳에서 끄는 동작. `add`면 이미 고른 것에 더하고, 끌지 않고 놓으면 `picked`를 넣거나 뺍니다. */
  let marqueeAction: { start: Point; add: boolean; picked: number | null } | null = null;
  let cutAction: CutAction | null = null;
  let cropHoverCursor = $state("crosshair");
  let cutHoverCursor = $state("crosshair");
  let shapeHoverCursor = $state("crosshair");
  const canvasCursor = $derived(
    selecting
      ? shapeHoverCursor === "crosshair"
        ? "default"
        : shapeHoverCursor
      : tool === null
        ? quick
          ? cropHoverCursor
          : "default"
      : tool === "crop"
        ? cropHoverCursor
        : tool === "cut"
          ? cutHoverCursor
        : cursorPreview
          ? "none"
        : selectedOp || tool === "stamp"
          ? shapeHoverCursor
          : "crosshair",
  );

  function cancelActivePointer() {
    if (pointerId !== null && canvasEl?.hasPointerCapture(pointerId)) {
      canvasEl.releasePointerCapture(pointerId);
    }
    pointerId = null;
    startPt = null;
    lastPt = null;
    cropAction = null;
    cutAction = null;
    shapeAction = null;
    marqueeAction = null;
    marquee = null;
    eraserRemovedAny = false;
    draftOp = null;
    if (regionDragging) {
      regionDragging = false;
      cropDraft = { ...crop };
    }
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
    // 영역 캡처에서 그리거나 주석을 옮길 때는 고른 영역 밖으로 나가지 않습니다(밖은 결과에 담기지 않음).
    const area = quick && (tool !== null || shapeAction) ? crop : { x: 0, y: 0, w: bitmap.width, h: bitmap.height };
    return {
      x: Math.max(area.x, Math.min(area.x + area.w, p.x)),
      y: Math.max(area.y, Math.min(area.y + area.h, p.y)),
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

  function hitCutBand(pt: Point): BandHandle {
    return hitBand(cutBand, pt, 10 / (displayLayout.scale || 1));
  }

  function cursorForCut(handle: BandHandle): string {
    if (handle === "new") return "crosshair";
    if (handle === "move") return "move";
    return cutBand?.axis === "x" ? "ew-resize" : "ns-resize";
  }

  function updateCutBand(act: CutAction, pt: Point) {
    const o = act.origin;
    if (!o) {
      // 끄는 동안에는 방향을 바꾸면 띠도 따라 바뀝니다.
      const axis = dragAxis(act.start, pt);
      cutBand = bandBetween(axis, act.start[axis], pt[axis], crop);
    } else if (act.kind === "move") {
      cutBand = moveBand(o, pt[o.axis] - act.start[o.axis], crop);
    } else {
      cutBand = bandBetween(o.axis, act.kind === "start" ? o.at + o.len : o.at, pt[o.axis], crop);
    }
  }

  /** 스탬프 도구에서 `pt`에 있는 스탬프. 선택 표시보다 살짝 넓게 잡습니다. */
  function stampAt(pt: Point): number | null {
    return findStampAt(ops, pt, 2 / (displayLayout.scale || 1));
  }

  /** `pt`에 새로 찍을 스탬프. 가장자리에서는 잘리지 않게 안쪽으로 당깁니다. */
  function newStamp(pt: Point, bmp: ImageBitmap): StampOp {
    const width = STROKE_WIDTHS[thicknessIndex].stamp;
    const op: StampOp = { kind: "stamp", at: pt, n: nextStampNumber(ops), color: penColor, width };
    const fitted = moveSelectedShape(op, { x: 0, y: 0 }, bmp.width, bmp.height);
    return fitted.kind === "stamp" ? fitted : op;
  }

  /** 커서 미리보기 자리를 옮깁니다. 영역 캡처에서 고른 영역 밖은 그릴 수 없으므로 보통 커서로 둡니다. */
  function updateHover(e: PointerEvent) {
    if ((!previewTool && tool !== "eraser") || ocrMode || menu || !bitmap) return;
    const raw = clientToImage(e);
    const pt = clampPoint(raw);
    hoverPt = quick && pointerId === null && (raw.x !== pt.x || raw.y !== pt.y) ? null : pt;
  }

  /** `pt`에서 지우개에 닿는 가장 위 주석의 번호. */
  function eraserHit(pt: Point): number | null {
    const tol = 10 / (displayLayout.scale || 1);
    for (let i = ops.length - 1; i >= 0; i -= 1) {
      const op = ops[i];
      if (op && hitTestOp(op, pt, tol)) return i;
    }
    return null;
  }

  function eraseAt(pt: Point) {
    const index = eraserHit(pt);
    if (index === null) return;
    ops = ops.filter((_, i) => i !== index);
    eraserRemovedAny = true;
  }

  /** 영역을 끌 때의 좌표. 마우스는 마지막 픽셀까지만 가므로, 화면 끝에 닿으면 끝까지 고른 것으로 봅니다. */
  function regionPoint(e: PointerEvent): Point {
    const pt = clampPoint(clientToImage(e));
    if (!bitmap) return pt;
    return {
      x: e.clientX >= stageSize.w - 1 ? bitmap.width : pt.x,
      y: e.clientY >= stageSize.h - 1 ? bitmap.height : pt.y,
    };
  }

  function regionHandleAt(pt: Point): CropHandle {
    return regionPicked ? hitCropHandle(pt, crop) : "new";
  }

  /**
   * 영역 캡처에서 도구 없이 `pt`를 누르면 골라질 주석. 영역 조절이 우선이라 영역 가장자리와 바깥에서는 고르지 않고,
   * 큰 사각형을 그려도 영역을 옮길 수 있게 사각형은 테두리만 봅니다.
   */
  function regionObjectAt(pt: Point): { index: number; handle: ShapeHandle } | null {
    if (regionHandleAt(pt) !== "move") return null;
    return pickObject(ops, selectedOpIndex, pt, displayLayout.scale, false);
  }

  function startRegion(e: PointerEvent, pt: Point) {
    const kind = regionHandleAt(pt);
    pointerId = e.pointerId;
    canvasEl?.setPointerCapture(e.pointerId);
    startPt = pt;
    lastPt = pt;
    cropAction = { kind, origin: { ...crop }, start: pt };
  }

  /** 영역 끌기를 마칩니다. 처음 고른 영역이 실행 취소의 시작점이 됩니다. */
  function finishRegion() {
    cropAction = null;
    if (!regionDragging || !bitmap) return;
    regionDragging = false;
    const x = Math.min(Math.round(cropDraft.x), bitmap.width - MIN_CROP_SIZE);
    const y = Math.min(Math.round(cropDraft.y), bitmap.height - MIN_CROP_SIZE);
    crop = {
      x,
      y,
      w: Math.min(bitmap.width - x, Math.max(MIN_CROP_SIZE, Math.round(cropDraft.w))),
      h: Math.min(bitmap.height - y, Math.max(MIN_CROP_SIZE, Math.round(cropDraft.h))),
    };
    cropDraft = { ...crop };
    if (!regionPicked) {
      regionPicked = true;
      history = [];
      historyIndex = -1;
    }
    pushSnapshot();
  }

  function onpointerdown(e: PointerEvent) {
    if (e.button !== 0 || !bitmap || !canvasEl) return;
    if (tool === null && !selecting && (!quick || pointerId !== null)) return;
    e.preventDefault();
    const raw = clientToImage(e);
    const pt = clampPoint(raw);
    const add = e.shiftKey || e.ctrlKey;

    const onRegion = quick && tool === null ? regionObjectAt(pt) : null;
    if (quick && tool === null) {
      hoverPt = null;
      if (!onRegion) {
        if (!add) selection = [];
        startRegion(e, regionPoint(e));
        return;
      }
      if (add && onRegion.handle === "move") {
        selection = toggleSelection(selection, onRegion.index);
        return;
      }
      if (!selection.includes(onRegion.index)) selection = [onRegion.index];
    }
    if (quick && (raw.x !== pt.x || raw.y !== pt.y)) return;

    // 스탬프 도구를 쓰는 동안에는 이미 찍은 스탬프를 언제든 다시 골라 옮기고, 빈 곳을 누르면 바로 다음 번호를 찍습니다.
    if (tool === "stamp") {
      const stamp = stampAt(pt);
      selection = stamp === null ? [] : [stamp];
    }
    const picked = selecting ? pickObject(ops, selectedOpIndex, pt, displayLayout.scale) : onRegion;
    if (selecting) {
      if (!picked || (add && picked.handle === "move")) {
        if (!add) selection = [];
        pointerId = e.pointerId;
        canvasEl.setPointerCapture(e.pointerId);
        startPt = pt;
        lastPt = pt;
        marqueeAction = { start: pt, add, picked: picked?.index ?? null };
        shapeHoverCursor = "crosshair";
        return;
      }
      // 함께 고른 주석 중 하나를 누르면 선택을 유지해 한꺼번에 옮깁니다.
      if (!selection.includes(picked.index)) selection = [picked.index];
    }

    const target = picked?.index ?? selectedOpIndex;
    if (target !== null) {
      const hit = picked?.handle ?? (selectedOp && hitTestSelectedShape(selectedOp, pt, displayLayout.scale));
      if (hit === null) {
        selection = [];
        shapeAction = null;
        shapeHoverCursor = "crosshair";
        return;
      }
      pointerId = e.pointerId;
      canvasEl.setPointerCapture(e.pointerId);
      startPt = pt;
      lastPt = pt;
      shapeAction = {
        kind: hit,
        index: target,
        origin: cloneOps(ops),
        start: pt,
        changed: false,
      };
      return;
    }

    pointerId = e.pointerId;
    canvasEl.setPointerCapture(e.pointerId);
    startPt = pt;
    lastPt = pt;

    if (tool === "crop") {
      const kind = hitCropHandle(pt, cropDraft);
      cropAction = { kind, origin: { ...cropDraft }, start: pt };
      return;
    }
    if (tool === "cut") {
      const kind = hitCutBand(pt);
      if (kind === "new") cutBand = null;
      cutAction = { kind, origin: cutBand ? { ...cutBand } : null, start: pt };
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
    } else if (tool === "stamp") {
      draftOp = newStamp(pt, bitmap);
      shapeHoverCursor = "move";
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
    if (!bitmap) return;
    if (tool === null && !selecting && !shapeAction) {
      if (!quick) return;
      const at = regionPoint(e);
      if (pointerId === null) {
        const hit = regionObjectAt(at);
        hoverPt = at;
        cropHoverCursor = hit ? cursorForShapeHandle(hit.handle) : cursorForCrop(regionHandleAt(at));
      }
      if (pointerId !== e.pointerId || !cropAction) return;
      // 제자리 클릭이 고른 영역을 지우지 않게, 조금이라도 끌었을 때부터 바꿉니다.
      if (!regionDragging) {
        const moved = Math.hypot(at.x - cropAction.start.x, at.y - cropAction.start.y);
        if (moved * displayLayout.scale < 4) return;
        regionDragging = true;
      }
      updateCropDraft(cropAction, at);
      return;
    }
    const pt = clampPoint(clientToImage(e));
    updateHover(e);
    if (pointerId === null) {
      if (tool === "crop") {
        cropHoverCursor = cursorForCrop(hitCropHandle(pt, cropDraft));
      } else if (tool === "cut") {
        cutHoverCursor = cursorForCut(hitCutBand(pt));
      } else if (selecting) {
        const picked = pickObject(ops, selectedOpIndex, pt, displayLayout.scale);
        shapeHoverCursor = cursorForShapeHandle(picked?.handle ?? null);
      } else if (tool === "stamp") {
        shapeHoverCursor = cursorForShapeHandle(stampAt(pt) === null ? null : "move");
      } else if (selectedOp) {
        shapeHoverCursor = cursorForShapeHandle(hitTestSelectedShape(selectedOp, pt, displayLayout.scale));
      }
      return;
    }
    if (e.pointerId !== pointerId) return;
    lastPt = pt;

    if (marqueeAction) {
      const { start } = marqueeAction;
      const moved = Math.hypot(pt.x - start.x, pt.y - start.y) * displayLayout.scale;
      if (marquee || moved >= 4) marquee = normalizeRect(start, pt, bitmap.width, bitmap.height);
      return;
    }

    if (shapeAction) {
      // 고르기만 한 클릭이 실행 취소 기록에 남지 않게, 실제로 움직였을 때만 바꿉니다.
      if (!shapeAction.changed && pt.x === shapeAction.start.x && pt.y === shapeAction.start.y) return;
      if (shapeAction.kind === "move") {
        ops = moveObjects(
          shapeAction.origin,
          selection,
          { x: pt.x - shapeAction.start.x, y: pt.y - shapeAction.start.y },
          bitmap.width,
          bitmap.height,
        );
        shapeAction.changed = true;
      } else {
        resizeTo(shapeAction.kind, pt, e.shiftKey);
      }
      return;
    }

    if (tool === "crop" && cropAction) {
      updateCropDraft(cropAction, pt);
      return;
    }
    if (tool === "cut" && cutAction) {
      updateCutBand(cutAction, pt);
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
    } else if (draftOp.kind === "stamp") {
      draftOp = moveSelectedShape({ ...draftOp, at: pt }, { x: 0, y: 0 }, bitmap.width, bitmap.height);
    } else if (draftOp.kind === "mosaic") {
      draftOp = { ...draftOp, rect: normalizeRect(startPt, pt, bitmap.width, bitmap.height) };
    }
  }

  /** 누른 주석의 핸들을 `pt`까지 끕니다. */
  function resizeTo(handle: Exclude<ShapeHandle, "move">, pt: Point, shiftKey: boolean) {
    const act = shapeAction;
    const origin = act?.origin[act.index];
    if (!act || !origin || !bitmap) return;
    const resized = resizeSelectedShape(origin, handle, pt, bitmap.width, bitmap.height, shiftKey);
    ops = ops.map((op, i) => (i === act.index ? resized : op));
    act.changed = true;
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
    if (quick && tool === null && !shapeAction) {
      finishRegion();
      return;
    }
    cropAction = null;
    if (cutAction) {
      cutAction = null;
      if (cutBand && cutBand.len < MIN_CUT_SIZE) cutBand = null;
      return;
    }

    if ((previewTool || tool === "eraser") && canvasEl) {
      const r = canvasEl.getBoundingClientRect();
      if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) {
        hoverPt = null;
      }
    }

    if (marqueeAction) {
      const { add, picked } = marqueeAction;
      if (marquee) {
        selection = [...new Set([...selection, ...opsInMarquee(ops, marquee)])];
      } else if (add && picked !== null) {
        selection = toggleSelection(selection, picked);
      }
      marqueeAction = null;
      marquee = null;
      return;
    }

    if (shapeAction) {
      const { changed, index } = shapeAction;
      shapeAction = null;
      if (changed) pushSnapshot();
      // 함께 고른 것 중 하나를 옮기지 않고 누르기만 했으면 그것만 고릅니다.
      else if (selection.length > 1) selection = [index];
      return;
    }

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
          : committed.kind === "stamp" || (committed.rect.w >= 4 && committed.rect.h >= 4);

    if (valid) {
      ops = [...ops, committed];
      if (staysSelected(committed)) {
        selection = [ops.length - 1];
        if (committed.kind === "stamp") shapeHoverCursor = "move";
      }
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
    if (!bitmap || saving || copying || (quick && !regionPicked)) return;
    applyPending();
    saving = true;
    try {
      const bytes = await exportPngBytes();
      if (quick) {
        await saveCapture(bytes);
        closeWindow();
        return;
      }
      const name = await saveEditedImage(bytes);
      savedTarget = { kind: "name", value: name };
      flashDone("save");
      showToast(t.saved, { label: t.reveal, run: revealSaved });
    } catch (err) {
      showError(err);
    } finally {
      saving = false;
    }
  }

  async function saveImageAs() {
    if (!bitmap || saving || copying) return;
    applyPending();
    saving = true;
    try {
      const bytes = await exportPngBytes();
      const chosenPath = await saveEditedImageAs(bytes, shot?.id);
      if (!chosenPath) return;
      savedTarget = { kind: "path", value: chosenPath };
      flashDone("save");
      showToast(t.savedAs, { label: t.reveal, run: revealSaved });
    } catch (err) {
      showError(err);
    } finally {
      saving = false;
    }
  }

  async function copyImage() {
    if (!bitmap || saving || copying || (quick && !regionPicked)) return;
    applyPending();
    copying = true;
    try {
      const bytes = await exportPngBytes();
      await copyEditedImage(bytes);
      if (quick) {
        closeWindow();
        return;
      }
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
      else if (tool === "cut" && cutBand) {
        cancelActivePointer();
        cutBand = null;
      }
      else if (marqueeAction) cancelActivePointer();
      else if (ocrMode) {
        ocrMode = false;
        window.getSelection()?.removeAllRanges();
      } else if (selection.length) {
        selection = [];
        shapeAction = null;
        shapeHoverCursor = "crosshair";
      } else if (tool !== null) {
        cancelActivePointer();
        tool = null;
      } else {
        closeWindow();
      }
      return;
    }
    if ((e.key === "Delete" || e.key === "Backspace") && !ocrMode && selection.length) {
      e.preventDefault();
      deleteSelected();
      return;
    }
    // 도구 버튼을 누른 뒤에도 포커스가 버튼에 남으므로, 영역 캡처의 Enter는 포커스와 상관없이 캡처입니다.
    if (quick && e.key === "Enter" && !e.repeat) {
      e.preventDefault();
      void copyImage();
      return;
    }
    // 버튼에 포커스가 있을 때의 Enter는 그 버튼에 맡깁니다.
    if (e.key === "Enter" && tool === "cut" && cutBand && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      applyCut();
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
      lastPt
    ) {
      if (shapeAction && shapeAction.kind !== "move") {
        resizeTo(shapeAction.kind, lastPt, true);
        return;
      }
      if (startPt && draftOp) {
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
        if (e.shiftKey && !quick) void saveImageAs();
        else void saveImage();
      } else if (k === "c") {
        e.preventDefault();
        if (ocrMode) void copyOcrText();
        else void copyImage();
      } else if (k === "0" && !quick) {
        e.preventDefault();
        toggleActualSize();
      }
    }
  }

  onMount(() => {
    const rawId = new URLSearchParams(location.search).get("id");
    const initialId = rawId ? Number(rawId) : NaN;
    if (quick) {
      void loadCapture();
    } else if (Number.isFinite(initialId) && initialId > 0) {
      initialShotId = initialId;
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
      closeBitmaps();
    };
  });
</script>

<svelte:window
  {onkeydown}
  oncontextmenu={handleWindowContextMenu}
  onpointerdown={(e) => {
    if (menu && menuEl && e.target instanceof Node && !menuEl.contains(e.target)) menu = null;
  }}
  onblur={() => {
    menu = null;
    hoverPt = null;
  }}
/>

{#snippet toolButton(slot: ToolSlot)}
  {@const item = slot.tools.find((entry) => entry.id === lastInGroup[slot.id]) ?? slot.tools[0]}
  {@const label = slot.tools.map((entry) => entry.label).join(" · ")}
  {@const active = tool === item.id}
  <button
    type="button"
    title={label}
    aria-label={label}
    aria-pressed={active}
    disabled={!bitmap}
    class={[
      "relative grid size-[28px] place-items-center rounded-[4px] transition-colors duration-100 motion-reduce:transition-none",
      "disabled:pointer-events-none disabled:opacity-40",
      active ? "bg-tomato-soft text-tomato-text" : "text-text-muted hover:bg-divider/65 hover:text-text",
    ]}
    onclick={() => selectTool(item.id)}
  >
    <Icon
      name={item.icon}
      size={16}
      accent={item.id === "pen" ? penColor : item.id === "highlighter" ? highlighterColor : undefined}
    />
    {#if slot.tools.length > 1}
      <svg class="absolute right-[2px] bottom-[2px]" width="4" height="4" viewBox="0 0 4 4" aria-hidden="true">
        <path d="M4 0v4H0z" fill="currentColor" />
      </svg>
    {/if}
  </button>
{/snippet}

{#snippet historyButtons()}
  <button
    type="button"
    title={t.undo}
    aria-label={t.undo}
    disabled={!canUndo}
    class="grid size-[28px] place-items-center rounded-[4px] text-text-muted transition-colors duration-100 hover:bg-divider/65 hover:text-text disabled:pointer-events-none disabled:opacity-35 motion-reduce:transition-none"
    onclick={undo}
  >
    <Icon name="undo" size={16} />
  </button>
  <button
    type="button"
    title={t.redo}
    aria-label={t.redo}
    disabled={!canRedo}
    class="grid size-[28px] place-items-center rounded-[4px] text-text-muted transition-colors duration-100 hover:bg-divider/65 hover:text-text disabled:pointer-events-none disabled:opacity-35 motion-reduce:transition-none"
    onclick={redo}
  >
    <Icon name="redo" size={16} />
  </button>
{/snippet}

<!-- 도구 옵션: 묶음 전환, 색·굵기, 모자이크 크기, 자르기 적용, OCR 복사 -->
{#snippet toolOptions()}
  {#if activeGroup}
    <div
      class="flex items-center gap-[2px]"
      role="group"
      aria-label={activeGroup.tools.map((item) => item.label).join(" · ")}
    >
      {#each activeGroup.tools as item (item.id)}
        <button
          type="button"
          title={item.label}
          aria-label={item.label}
          aria-pressed={tool === item.id}
          class={[
            "grid size-[26px] place-items-center rounded-[4px] transition-colors duration-100 motion-reduce:transition-none",
            tool === item.id
              ? "bg-tomato-soft text-tomato-text"
              : "text-text-muted hover:bg-divider/65 hover:text-text",
          ]}
          onclick={() => {
            if (tool !== item.id) selectTool(item.id);
          }}
        >
          <Icon name={item.icon} size={16} />
        </button>
      {/each}
    </div>
    {#if (tool !== "cut" || cutBand) && (tool !== "select" || optionTool)}
      <div class="h-[14px] w-px bg-divider/70" aria-hidden="true"></div>
    {/if}
  {/if}
  {#if usesColor}
    {@const palette = optionTool === "highlighter" ? HIGHLIGHTER_COLORS : PEN_COLORS}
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
          aria-pressed={activeThicknessIndex === idx}
          class={[
            "rounded-[4px] px-[8px] py-[3px] transition-colors duration-100 motion-reduce:transition-none",
            activeThicknessIndex === idx
              ? "bg-tomato-soft font-medium text-tomato-text"
              : "text-text-muted hover:bg-divider hover:text-text",
          ]}
          onclick={() => setThickness(idx as 0 | 1 | 2)}
        >
          {optionTool === "stamp" ? t.stampSize[w.key] : t.thickness[w.key]}
        </button>
      {/each}
    </div>
  {:else if optionTool === "mosaic"}
    {#if tool === "mosaic"}
    <div class="flex items-center gap-[2px]" role="group" aria-label={t.tools.mosaic}>
      <button
        type="button"
        title={t.mosaicMode.brush}
        aria-label={t.mosaicMode.brush}
        aria-pressed={mosaicMode === "brush"}
        class={[
          "grid size-[26px] place-items-center rounded-[4px] transition-colors duration-100 motion-reduce:transition-none",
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
          "grid size-[26px] place-items-center rounded-[4px] transition-colors duration-100 motion-reduce:transition-none",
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
    {/if}
    <div class="flex items-center gap-[4px]">
      {#each MOSAIC_SIZES as m, idx (m.key)}
        <button
          type="button"
          aria-pressed={activeMosaicIndex === idx}
          class={[
            "rounded-[4px] px-[8px] py-[3px] transition-colors duration-100 motion-reduce:transition-none",
            activeMosaicIndex === idx
              ? "bg-tomato-soft font-medium text-tomato-text"
              : "text-text-muted hover:bg-divider hover:text-text",
          ]}
          onclick={() => setMosaicSize(idx as 0 | 1 | 2)}
        >
          {t.mosaicSize[m.key]}
        </button>
      {/each}
    </div>
  {:else if tool === "crop"}
    <span class="text-text-muted tabular-nums">{Math.round(cropDraft.w)} × {Math.round(cropDraft.h)}</span>
    <button
      type="button"
      class="rounded-[4px] border border-border/60 bg-surface/45 px-[8px] py-[3px] text-text transition-colors duration-100 hover:bg-divider/70"
      onclick={resetCrop}
    >
      {t.cropReset}
    </button>
    <button
      type="button"
      class="rounded-[4px] border border-border/60 bg-surface/45 px-[8px] py-[3px] text-text transition-colors duration-100 hover:bg-divider/70"
      onclick={cancelCrop}
    >
      {t.cropCancel}
    </button>
    <button
      type="button"
      class="inline-flex items-center gap-[4px] rounded-[4px] bg-tomato px-[10px] py-[3px] font-bold text-on-tomato transition-opacity duration-100 hover:opacity-90"
      onclick={applyCrop}
    >
      <Icon name="check" size={13} />
      {t.cropApply}
    </button>
  {:else if tool === "cut"}
    {#if cutBand}
      <span class="text-text-muted tabular-nums">{cutBand.axis === "x" ? t.cutWidth(cutBand.len) : t.cutHeight(cutBand.len)}</span>
      <button
        type="button"
        class="rounded-[4px] border border-border/60 bg-surface/45 px-[8px] py-[3px] text-text transition-colors duration-100 hover:bg-divider/70"
        onclick={() => (cutBand = null)}
      >
        {t.cropCancel}
      </button>
      <button
        type="button"
        class="inline-flex items-center gap-[4px] rounded-[4px] bg-tomato px-[10px] py-[3px] font-bold text-on-tomato transition-opacity duration-100 hover:opacity-90"
        onclick={applyCut}
      >
        <Icon name="check" size={13} />
        {t.cutApply}
      </button>
    {/if}
  {:else if ocrMode}
    {#if ocrLoading || ocrError || !ocrLines.length}
      <span class="text-text-muted">{ocrLoading ? t.ocrLoading : (ocrError ?? t.ocrEmpty)}</span>
    {/if}
    <button
      type="button"
      disabled={ocrLoading || !ocrLines.length}
      class="rounded-[4px] border border-border/60 bg-surface/45 px-[9px] py-[3px] text-text transition-colors hover:bg-divider/70 disabled:opacity-45"
      onclick={() => void copyOcrText()}
    >{t.ocrCopySelected}</button>
    <button
      type="button"
      class="rounded-[4px] px-[8px] py-[3px] text-text-muted transition-colors hover:bg-divider/70 hover:text-text"
      onclick={() => { ocrMode = false; window.getSelection()?.removeAllRanges(); }}
    >{t.ocrClear}</button>
  {/if}
{/snippet}

{#snippet canvasLayer()}
  <canvas
    bind:this={canvasEl}
    style="width: {displayLayout.width}px; height: {displayLayout.height}px; cursor: {canvasCursor}; touch-action: none;"
    class={["block", !quick && "rounded-[4px] border border-border bg-surface shadow-sm"]}
    {onpointerdown}
    {onpointermove}
    {onpointerup}
    onpointerenter={updateHover}
    onpointerleave={() => {
      if (pointerId === null) hoverPt = null;
    }}
    onpointercancel={onpointerup}
  ></canvas>
  {#if cursorPreview}
    {@const pad = Math.ceil(cursorPreview.radius) + 4}
    {@const box = pad * 2}
    {@const px = (cursorPreview.at.x - viewRect.x) * displayLayout.scale}
    {@const py = (cursorPreview.at.y - viewRect.y) * displayLayout.scale}
    <svg
      aria-hidden="true"
      data-cursor-preview={cursorPreview.kind}
      class="pointer-events-none absolute top-0 left-0 z-10 overflow-visible"
      style="width: {box * displayLayout.scale}px; height: {box * displayLayout.scale}px; transform: translate3d({px}px, {py}px, 0) translate(-50%, -50%);"
      viewBox="{-pad} {-pad} {box} {box}"
    >
      {#if cursorPreview.op}
        {@const { color, n, width } = cursorPreview.op}
        {@const ink = stampInk(color)}
        {@const ring = stampRing(width)}
        <!-- 아직 찍지 않은 것이 구분되게 옅게 보입니다. -->
        <g opacity="0.65">
          <circle r={width / 2} fill={color} />
          <circle r={width / 2 - ring / 2} fill="none" stroke={ink} stroke-width={ring} />
          <text
            y="0.355em"
            text-anchor="middle"
            fill={ink}
            font-weight="700"
            font-size={stampFontSize(n, width)}>{n}</text>
        </g>
      {:else if cursorPreview.kind === "mosaic"}
        <circle
          r={cursorPreview.radius}
          fill="none"
          stroke="rgba(255, 255, 255, 0.85)"
          stroke-width="3"
          vector-effect="non-scaling-stroke"
        />
        <circle
          r={cursorPreview.radius}
          fill="none"
          stroke="#1D1715"
          stroke-width="1.25"
          vector-effect="non-scaling-stroke"
        />
      {:else}
        <path
          d={highlighterCursorPath}
          fill="none"
          stroke="rgba(255, 255, 255, 0.85)"
          stroke-width="2.6"
          vector-effect="non-scaling-stroke"
        />
        <path
          d={highlighterCursorPath}
          fill={highlighterColor}
          fill-opacity="0.24"
          stroke="#1D1715"
          stroke-width="1.25"
          vector-effect="non-scaling-stroke"
        />
        <circle cx="0" cy="0" r={1.25 / Math.max(displayLayout.scale, 0.25)} fill="#1D1715" />
      {/if}
    </svg>
  {/if}
{/snippet}

{#if quick}
<!-- 영역 캡처: 얼린 화면이 창 전체를 덮고, 도구 모음은 고른 영역을 따라다닙니다. -->
<div bind:this={stageEl} class="relative h-screen w-screen overflow-hidden" oncontextmenu={openMenu} role="presentation">
  {#if bitmap}
    {@render canvasLayer()}
  {/if}
  {#if regionPicked || regionDragging}
    <span
      class="pointer-events-none absolute z-10 rounded-[4px] bg-toast-bg px-[7px] py-[3px] text-[11px] leading-[14px] text-toast-text tabular-nums"
      style="left: {quickRegion.x}px; top: {quickRegion.y >= 26 ? quickRegion.y - 26 : quickRegion.y + 6}px;"
    >{Math.round(cropDraft.w)} × {Math.round(cropDraft.h)}</span>
  {/if}
  {#if regionPicked && !regionDragging}
    <!-- 옵션 줄 자리를 늘 비워 두어 도구를 바꿔도 도구 모음이 움직이지 않습니다. -->
    <div
      bind:offsetWidth={quickBarSize.w}
      bind:offsetHeight={quickBarSize.h}
      class={["pointer-events-none absolute z-20 flex w-max items-center gap-[6px]", quickBar.above ? "flex-col-reverse" : "flex-col"]}
      style="left: {quickBar.x}px; top: {quickBar.y}px;"
    >
      <div
        class="pointer-events-auto flex h-[44px] items-center gap-[2px] rounded-[8px] border border-border bg-bg px-[7px] shadow-md"
        role="toolbar"
        aria-label={t.title}
      >
        <button
          type="button"
          disabled={saving || copying}
          title={t.captureTitle}
          aria-busy={copying}
          class="h-[30px] rounded-[6px] bg-tomato px-[14px] text-[13px] font-bold text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:opacity-45"
          onclick={() => void copyImage()}
        >{t.capture}</button>
        <button
          type="button"
          disabled={saving || copying}
          title={t.captureSaveTitle}
          aria-label={saving ? t.saving : t.captureSaveTitle}
          aria-busy={saving}
          class="ml-[4px] grid size-[30px] place-items-center rounded-[6px] border border-border bg-surface transition-colors duration-100 hover:bg-divider active:bg-border disabled:opacity-45 motion-reduce:transition-none"
          onclick={() => void saveImage()}
        >
          <Icon name="save" size={15} />
        </button>
        <div class="mx-[4px] h-[16px] w-px bg-divider" aria-hidden="true"></div>
        {#each DRAW_SLOTS as slot (slot.id)}{@render toolButton(slot)}{/each}
        {@render historyButtons()}
        <div class="mx-[4px] h-[16px] w-px bg-divider" aria-hidden="true"></div>
        <IconButton icon="x" iconSize={16} label={t.captureClose} onclick={closeWindow} />
      </div>
      <div class="flex h-[38px] items-center">
        {#if activeGroup || optionTool === "mosaic" || usesColor}
          <div class="pointer-events-auto flex h-full items-center gap-[12px] rounded-[8px] border border-border bg-bg px-[12px] text-[12px] shadow-md">
            {@render toolOptions()}
          </div>
        {/if}
      </div>
    </div>
  {/if}
  <Toast />
</div>
{:else}
<div class="window-enter relative flex h-screen flex-col overflow-hidden rounded-[8px] border border-border bg-bg">
  <!-- 상단 툴바 + 창 제어 -->
  <header
    bind:this={headerEl}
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
      class="flex items-center gap-[2px] rounded-[6px] border border-border/50 bg-surface/35 p-[3px] backdrop-blur-sm"
      role="toolbar"
      aria-label={t.title}
    >
      {#each DRAW_SLOTS as slot (slot.id)}{@render toolButton(slot)}{/each}

      <div class="mx-[4px] h-[16px] w-px bg-divider/70" aria-hidden="true"></div>

      {#each IMAGE_SLOTS as slot (slot.id)}{@render toolButton(slot)}{/each}

      <button
        type="button"
        title={t.tools.ocr}
        aria-label={t.tools.ocr}
        aria-pressed={ocrMode}
        disabled={!bitmap}
        class={[
          "grid size-[28px] place-items-center rounded-[4px] transition-colors duration-100 motion-reduce:transition-none disabled:pointer-events-none disabled:opacity-40",
          ocrMode ? "bg-tomato-soft text-tomato-text" : "text-text-muted hover:bg-divider/65 hover:text-text",
        ]}
        onclick={() => void enterOcrMode()}
      ><Icon name="scan-text" size={16} /></button>

      <div class="mx-[4px] h-[16px] w-px bg-divider/70" aria-hidden="true"></div>

      {@render historyButtons()}
    </div>

    <!-- 복사 / 저장 / 창 제어 -->
    <div class="flex shrink-0 items-center gap-[6px]">
      <button
        type="button"
        disabled={!bitmap || saving || copying}
        title={`${t.copy} (Ctrl+C)`}
        aria-label={doneAction === "copy" ? t.copied : t.copy}
        class={[
          "grid size-[30px] place-items-center rounded-[6px] border transition-colors duration-100 disabled:opacity-45 motion-reduce:transition-none",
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
        class="grid size-[30px] place-items-center rounded-[6px] bg-tomato text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:opacity-45"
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

  <!-- 도구 옵션 줄. 줄이 생겼다 없어지면 이미지가 움직여 누르던 주석이 튀므로, 옵션이 없어도 자리를 늘 둡니다. -->
  <div
    class="flex h-[38px] shrink-0 items-center justify-center gap-[12px] border-b border-divider/65 bg-surface/35 px-[16px] text-[12px] backdrop-blur-sm"
  >
    {@render toolOptions()}
  </div>

  <!-- 캔버스 작업 영역 -->
  <main
    bind:this={stageEl}
    oncontextmenu={openMenu}
    onpointerdown={(e) => {
      if (
        e.button === 0 &&
        selection.length &&
        (!canvasEl || (e.target instanceof Node && !canvasEl.contains(e.target)))
      ) {
        selection = [];
        shapeAction = null;
        shapeHoverCursor = "crosshair";
      }
    }}
    class={["relative flex min-h-0 flex-1", zoomMode === "actual" ? "overflow-auto" : "overflow-hidden"]}
  >
    <div class="m-auto shrink-0 p-[16px]">
      {#if loading}
        <p class="m-0 text-[13px] text-text-muted">{t.loading}</p>
      {:else if loadError}
        <p class="m-0 text-[13px] text-tomato-text" role="alert">{loadError}</p>
      {:else if bitmap}
        <div class="relative overflow-hidden" style="width: {displayLayout.width}px; height: {displayLayout.height}px">
          {@render canvasLayer()}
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
      class="absolute right-[14px] bottom-[12px] z-10 rounded-[4px] border border-border/70 bg-bg/85 px-[7px] py-[4px] text-[10px] text-text-muted shadow-sm backdrop-blur-sm transition-colors hover:text-text"
      onclick={toggleActualSize}
    >{headerSizeLabel} ({zoomPercent}%)</button>
  {/if}

  {#if menu}
    <div
      bind:this={menuEl}
      role="menu"
      aria-label={menu.kind === "header" ? t.headerMenuLabel : t.menuLabel}
      style="left: {menu.x}px; top: {menu.y}px;"
      class="fixed z-40 min-w-[160px] rounded-[6px] border border-border bg-surface p-1 shadow-md"
    >
      {#if menu.kind === "header"}
        <button
          type="button"
          role="menuitem"
          disabled={!shot}
          class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider disabled:pointer-events-none disabled:opacity-40"
          onclick={() => runMenu(revealCurrentShot)}
        >
          <span>{t.revealPath}</span>
        </button>
        <button
          type="button"
          role="menuitem"
          disabled={!shot && initialShotId === null}
          class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider disabled:pointer-events-none disabled:opacity-40"
          onclick={() => runMenu(reloadCurrentShot)}
        >
          <span>{t.reload}</span>
        </button>
      {:else}
        <button type="button" role="menuitem" class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider" onclick={() => runMenu(copyImage)}>
          <span>{t.copy}</span>
          <span class="text-[11px] text-text-muted">Ctrl+C</span>
        </button>
        <button type="button" role="menuitem" class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider" onclick={() => runMenu(saveImage)}>
          <span>{t.save}</span>
          <span class="text-[11px] text-text-muted">Ctrl+S</span>
        </button>
        <button type="button" role="menuitem" class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider" onclick={() => runMenu(saveImageAs)}>
          <span>{t.saveAs}</span>
          <span class="text-[11px] text-text-muted">Ctrl+Shift+S</span>
        </button>
        {#if savedTarget}
          <div class="my-1 border-t border-divider" role="separator"></div>
          <button type="button" role="menuitem" class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider" onclick={() => runMenu(revealSaved)}>
            <span>{t.reveal}</span>
          </button>
        {/if}
      {/if}
    </div>
  {/if}

  <Toast />
</div>
{/if}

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
