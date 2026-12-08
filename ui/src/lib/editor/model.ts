// 간단 스크린샷 편집기의 도형 모델, 캔버스 합성 렌더링, 지우개 적중 판정.

export type Tool = "pen" | "highlighter" | "eraser" | "arrow" | "rect" | "mosaic" | "crop";
export type MosaicMode = "brush" | "rect";

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type EditorOp =
  | { kind: "pen"; points: Point[]; color: string; width: number }
  | { kind: "highlighter"; points: Point[]; color: string; width: number }
  | { kind: "arrow"; from: Point; to: Point; color: string; width: number }
  | { kind: "rect"; rect: Rect; color: string; width: number }
  | { kind: "mosaic"; rect: Rect; blockSize: number }
  | { kind: "mosaic-stroke"; points: Point[]; width: number; blockSize: number };

export interface EditorSnapshot {
  crop: Rect;
  ops: EditorOp[];
}

export interface Swatch {
  label: string;
  hex: string;
}

export const DEFAULT_PEN_COLOR = "#D63A24";
export const DEFAULT_HIGHLIGHTER_COLOR = "#FFE14D";

/** 캔버스 주석 잉크 팔레트 (UI 크롬 토큰과 분리된 그리기 전용 잉크 색). */
export const PEN_COLORS: readonly Swatch[] = [
  { label: "빨강", hex: DEFAULT_PEN_COLOR },
  { label: "노랑", hex: "#E5A000" },
  { label: "초록", hex: "#2E8B57" },
  { label: "파랑", hex: "#2563EB" },
  { label: "검정", hex: "#1D1715" },
  { label: "흰색", hex: "#FFFFFF" },
];

/** 형광펜 반투명 잉크 팔레트. */
export const HIGHLIGHTER_COLORS: readonly Swatch[] = [
  { label: "노랑", hex: DEFAULT_HIGHLIGHTER_COLOR },
  { label: "코랄", hex: "#FF7A66" },
  { label: "민트", hex: "#6EE7B7" },
  { label: "하늘", hex: "#7DD3FC" },
];

export const STROKE_WIDTHS = [
  { key: "thin", pen: 2.5, shape: 2.5, highlighter: 14 },
  { key: "medium", pen: 5, shape: 4.5, highlighter: 24 },
  { key: "thick", pen: 9, shape: 8, highlighter: 36 },
] as const;

export const MOSAIC_SIZES = [
  { key: "small", blockSize: 6, brushWidth: 18 },
  { key: "medium", blockSize: 10, brushWidth: 28 },
  { key: "large", blockSize: 18, brushWidth: 42 },
] as const;

export const MIN_CROP_SIZE = 16;

export function cloneOps(ops: readonly EditorOp[]): EditorOp[] {
  return ops.map((op) => {
    switch (op.kind) {
      case "pen":
      case "highlighter":
      case "mosaic-stroke":
        return { ...op, points: op.points.map((p) => ({ ...p })) };
      case "arrow":
        return { ...op, from: { ...op.from }, to: { ...op.to } };
      case "rect":
        return { ...op, rect: { ...op.rect } };
      case "mosaic":
        return { ...op, rect: { ...op.rect } };
    }
  });
}

export function normalizeRect(a: Point, b: Point, maxW: number, maxH: number): Rect {
  const x1 = Math.max(0, Math.min(maxW, Math.min(a.x, b.x)));
  const y1 = Math.max(0, Math.min(maxH, Math.min(a.y, b.y)));
  const x2 = Math.max(0, Math.min(maxW, Math.max(a.x, b.x)));
  const y2 = Math.max(0, Math.min(maxH, Math.max(a.y, b.y)));
  return { x: x1, y: y1, w: x2 - x1, h: y2 - y1 };
}

/** Shift를 누른 상태에서 화살표를 45도 단위로 맞춥니다. */
export function constrainPoint45(from: Point, to: Point): Point {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const dist = Math.hypot(dx, dy);
  if (dist < 1) return to;
  const angle = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4);
  return {
    x: from.x + Math.cos(angle) * dist,
    y: from.y + Math.sin(angle) * dist,
  };
}

/** Shift를 누른 상태에서 정사각형을 만듭니다. */
export function constrainSquareEnd(from: Point, to: Point): Point {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const side = Math.max(Math.abs(dx), Math.abs(dy));
  return {
    x: from.x + Math.sign(dx || 1) * side,
    y: from.y + Math.sign(dy || 1) * side,
  };
}

/** 크롭 영역(`crop`) 기준으로 원본 비트맵과 모든 주석을 캔버스에 그립니다. */
export function renderComposite(
  ctx: CanvasRenderingContext2D,
  bitmap: ImageBitmap,
  crop: Rect,
  ops: readonly EditorOp[],
  draftOp: EditorOp | null = null,
) {
  ctx.save();
  ctx.clearRect(0, 0, crop.w, crop.h);
  ctx.translate(-crop.x, -crop.y);
  ctx.drawImage(bitmap, 0, 0);

  for (const op of ops) {
    drawOp(ctx, bitmap, op);
  }
  if (draftOp) {
    drawOp(ctx, bitmap, draftOp);
  }
  ctx.restore();
}

function drawOp(ctx: CanvasRenderingContext2D, bitmap: ImageBitmap, op: EditorOp) {
  switch (op.kind) {
    case "mosaic":
      drawMosaic(ctx, bitmap, op.rect, op.blockSize);
      return;
    case "mosaic-stroke":
      drawMosaicStroke(ctx, bitmap, op.points, op.width, op.blockSize);
      return;
    case "highlighter":
      drawStroke(ctx, op.points, op.color, op.width, 0.38);
      return;
    case "pen":
      drawStroke(ctx, op.points, op.color, op.width, 1);
      return;
    case "arrow":
      drawArrow(ctx, op.from, op.to, op.color, op.width);
      return;
    case "rect":
      drawRect(ctx, op.rect, op.color, op.width);
      return;
  }
}

function renderStrokeMask(ctx: CanvasRenderingContext2D, points: readonly Point[], width: number) {
  const first = points[0];
  if (!first) return;
  if (points.length === 1) {
    ctx.beginPath();
    ctx.arc(first.x, first.y, width / 2, 0, Math.PI * 2);
    ctx.fill();
    return;
  }

  ctx.beginPath();
  ctx.moveTo(first.x, first.y);
  for (let i = 1; i < points.length - 1; i += 1) {
    const curr = points[i];
    const next = points[i + 1];
    if (!curr || !next) continue;
    const midX = (curr.x + next.x) / 2;
    const midY = (curr.y + next.y) / 2;
    ctx.quadraticCurveTo(curr.x, curr.y, midX, midY);
  }
  const last = points[points.length - 1];
  if (last) ctx.lineTo(last.x, last.y);
  ctx.stroke();
}

function drawStroke(
  ctx: CanvasRenderingContext2D,
  points: readonly Point[],
  color: string,
  width: number,
  alpha: number,
) {
  if (points.length === 0) return;
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = width;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  renderStrokeMask(ctx, points, width);
  ctx.restore();
}

function drawArrow(
  ctx: CanvasRenderingContext2D,
  from: Point,
  to: Point,
  color: string,
  width: number,
) {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const len = Math.hypot(dx, dy);
  if (len < 1) return;

  const angle = Math.atan2(dy, dx);
  const headLen = Math.min(len * 0.65, Math.max(12, width * 3.4));
  const headAngle = Math.PI / 6.5;

  // 화살촉 밑단까지 선분을 그려 끝이 뭉툭하게 튀어나오지 않게 합니다.
  const shaftEndX = to.x - Math.cos(angle) * (headLen * 0.65);
  const shaftEndY = to.y - Math.sin(angle) * (headLen * 0.65);

  ctx.save();
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = width;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";

  ctx.beginPath();
  ctx.moveTo(from.x, from.y);
  ctx.lineTo(shaftEndX, shaftEndY);
  ctx.stroke();

  ctx.beginPath();
  ctx.moveTo(to.x, to.y);
  ctx.lineTo(to.x - headLen * Math.cos(angle - headAngle), to.y - headLen * Math.sin(angle - headAngle));
  ctx.lineTo(to.x - headLen * Math.cos(angle + headAngle), to.y - headLen * Math.sin(angle + headAngle));
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}

function drawRect(ctx: CanvasRenderingContext2D, rect: Rect, color: string, width: number) {
  if (rect.w < 1 && rect.h < 1) return;
  ctx.save();
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.lineJoin = "round";
  ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);
  ctx.restore();
}

let mosaicCanvas: HTMLCanvasElement | null = null;
let mosaicMaskCanvas: HTMLCanvasElement | null = null;

function fillMosaicCanvas(
  bitmap: ImageBitmap,
  sx: number,
  sy: number,
  sw: number,
  sh: number,
  blockSize: number,
): { canvas: HTMLCanvasElement; tinyW: number; tinyH: number } | null {
  const tinyW = Math.max(1, Math.ceil(sw / blockSize));
  const tinyH = Math.max(1, Math.ceil(sh / blockSize));
  if (!mosaicCanvas) {
    mosaicCanvas = document.createElement("canvas");
  }
  if (mosaicCanvas.width !== tinyW) mosaicCanvas.width = tinyW;
  if (mosaicCanvas.height !== tinyH) mosaicCanvas.height = tinyH;
  const tctx = mosaicCanvas.getContext("2d");
  if (!tctx) return null;

  tctx.imageSmoothingEnabled = true;
  tctx.clearRect(0, 0, tinyW, tinyH);

  // 각 1×1 셀이 정확히 blockSize×blockSize 영역(경계 자투리 포함)을 평균 내도록 분할해 그립니다.
  const fullW = Math.floor(sw / blockSize);
  const fullH = Math.floor(sh / blockSize);
  const remW = sw - fullW * blockSize;
  const remH = sh - fullH * blockSize;

  if (fullW > 0 && fullH > 0) {
    tctx.drawImage(bitmap, sx, sy, fullW * blockSize, fullH * blockSize, 0, 0, fullW, fullH);
  }
  if (remW > 0 && fullH > 0) {
    tctx.drawImage(bitmap, sx + fullW * blockSize, sy, remW, fullH * blockSize, fullW, 0, 1, fullH);
  }
  if (fullW > 0 && remH > 0) {
    tctx.drawImage(bitmap, sx, sy + fullH * blockSize, fullW * blockSize, remH, 0, fullH, fullW, 1);
  }
  if (remW > 0 && remH > 0) {
    tctx.drawImage(bitmap, sx + fullW * blockSize, sy + fullH * blockSize, remW, remH, fullW, fullH, 1, 1);
  }

  return { canvas: mosaicCanvas, tinyW, tinyH };
}

function drawMosaic(ctx: CanvasRenderingContext2D, bitmap: ImageBitmap, rect: Rect, blockSize: number) {
  const sx = Math.max(0, Math.floor(rect.x));
  const sy = Math.max(0, Math.floor(rect.y));
  const ex = Math.min(bitmap.width, Math.ceil(rect.x + rect.w));
  const ey = Math.min(bitmap.height, Math.ceil(rect.y + rect.h));
  const sw = ex - sx;
  const sh = ey - sy;
  if (sw < 2 || sh < 2) return;

  const mosaic = fillMosaicCanvas(bitmap, sx, sy, sw, sh, blockSize);
  if (!mosaic) return;

  ctx.save();
  ctx.beginPath();
  ctx.rect(sx, sy, sw, sh);
  ctx.clip();
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(
    mosaic.canvas,
    0,
    0,
    mosaic.tinyW,
    mosaic.tinyH,
    sx,
    sy,
    mosaic.tinyW * blockSize,
    mosaic.tinyH * blockSize,
  );
  ctx.restore();
}

function drawMosaicStroke(
  ctx: CanvasRenderingContext2D,
  bitmap: ImageBitmap,
  points: readonly Point[],
  width: number,
  blockSize: number,
) {
  const first = points[0];
  if (!first) return;
  let minX = first.x;
  let minY = first.y;
  let maxX = first.x;
  let maxY = first.y;
  for (let i = 1; i < points.length; i += 1) {
    const p = points[i];
    if (!p) continue;
    if (p.x < minX) minX = p.x;
    if (p.y < minY) minY = p.y;
    if (p.x > maxX) maxX = p.x;
    if (p.y > maxY) maxY = p.y;
  }

  // 드래그 중 격자가 흔들리지 않도록 이미지 기준 blockSize 배수 격자에 스냅합니다.
  const pad = Math.ceil(width / 2) + 2;
  const sx = Math.max(0, Math.floor((minX - pad) / blockSize) * blockSize);
  const sy = Math.max(0, Math.floor((minY - pad) / blockSize) * blockSize);
  const ex = Math.min(bitmap.width, Math.ceil((maxX + pad) / blockSize) * blockSize);
  const ey = Math.min(bitmap.height, Math.ceil((maxY + pad) / blockSize) * blockSize);
  const sw = ex - sx;
  const sh = ey - sy;
  if (sw < 2 || sh < 2) return;

  const mosaic = fillMosaicCanvas(bitmap, sx, sy, sw, sh, blockSize);
  if (!mosaic) return;

  if (!mosaicMaskCanvas) {
    mosaicMaskCanvas = document.createElement("canvas");
  }
  if (mosaicMaskCanvas.width !== sw) mosaicMaskCanvas.width = sw;
  if (mosaicMaskCanvas.height !== sh) mosaicMaskCanvas.height = sh;
  const mctx = mosaicMaskCanvas.getContext("2d");
  if (!mctx) return;

  mctx.clearRect(0, 0, sw, sh);
  mctx.save();
  mctx.translate(-sx, -sy);
  mctx.strokeStyle = "#000000";
  mctx.fillStyle = "#000000";
  mctx.lineWidth = width;
  mctx.lineCap = "round";
  mctx.lineJoin = "round";
  renderStrokeMask(mctx, points, width);

  mctx.setTransform(1, 0, 0, 1, 0, 0);
  mctx.globalCompositeOperation = "source-in";
  mctx.imageSmoothingEnabled = false;
  mctx.drawImage(
    mosaic.canvas,
    0,
    0,
    mosaic.tinyW,
    mosaic.tinyH,
    0,
    0,
    mosaic.tinyW * blockSize,
    mosaic.tinyH * blockSize,
  );
  mctx.restore();

  ctx.drawImage(mosaicMaskCanvas, sx, sy);
}

/** 지우개 도구가 `pt` 주변 `tolerance` px 안에서 이 주석과 닿았는지 판정합니다. */
export function hitTestOp(op: EditorOp, pt: Point, tolerance: number): boolean {
  switch (op.kind) {
    case "pen":
    case "highlighter":
    case "mosaic-stroke": {
      const r = tolerance + op.width / 2;
      const first = op.points[0];
      if (!first) return false;
      if (op.points.length === 1) {
        return Math.hypot(pt.x - first.x, pt.y - first.y) <= r;
      }
      for (let i = 0; i < op.points.length - 1; i += 1) {
        const a = op.points[i];
        const b = op.points[i + 1];
        if (a && b && distToSegment(pt, a, b) <= r) return true;
      }
      return false;
    }
    case "arrow":
      return distToSegment(pt, op.from, op.to) <= tolerance + Math.max(op.width / 2, 6);
    case "rect": {
      const r = tolerance + op.width / 2;
      const x1 = op.rect.x;
      const y1 = op.rect.y;
      const x2 = op.rect.x + op.rect.w;
      const y2 = op.rect.y + op.rect.h;
      return (
        distToSegment(pt, { x: x1, y: y1 }, { x: x2, y: y1 }) <= r ||
        distToSegment(pt, { x: x2, y: y1 }, { x: x2, y: y2 }) <= r ||
        distToSegment(pt, { x: x2, y: y2 }, { x: x1, y: y2 }) <= r ||
        distToSegment(pt, { x: x1, y: y2 }, { x: x1, y: y1 }) <= r
      );
    }
    case "mosaic":
      return (
        pt.x >= op.rect.x - tolerance &&
        pt.x <= op.rect.x + op.rect.w + tolerance &&
        pt.y >= op.rect.y - tolerance &&
        pt.y <= op.rect.y + op.rect.h + tolerance
      );
  }
}

function distToSegment(p: Point, a: Point, b: Point): number {
  const vx = b.x - a.x;
  const vy = b.y - a.y;
  const lenSq = vx * vx + vy * vy;
  if (lenSq === 0) return Math.hypot(p.x - a.x, p.y - a.y);
  const t = Math.max(0, Math.min(1, ((p.x - a.x) * vx + (p.y - a.y) * vy) / lenSq));
  return Math.hypot(p.x - (a.x + t * vx), p.y - (a.y + t * vy));
}
