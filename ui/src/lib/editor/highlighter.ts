// 형광펜 둥근 평행사변형 촉 기하, 오프스크린 마스크 스윕 렌더링, SVG 커서 경로 생성.
import type { Point } from "./model";

export interface HighlighterNib {
  readonly r: number;
  /** 중심 (0, 0) 기준 시계 방향(Y-down) 내부 평행사변형 꼭짓점 4개. */
  readonly verts: readonly [Point, Point, Point, Point];
  readonly halfExtentX: number;
  readonly halfExtentY: number;
}

const MAX_MASK_DIM = 4096;
// 곱하기 합성이라 글씨를 덮지 않으므로 바탕색은 또렷하게 보이도록 조금 진하게 칠합니다.
const HIGHLIGHTER_ALPHA = 0.6;

let highlighterMaskCanvas: HTMLCanvasElement | null = null;

/**
 * 굵기(`width`)에 대응하는 수평 사선(약 24°) 둥근 평행사변형 촉을 반환합니다.
 * 내부 평행사변형을 반경 `r`로 팽창(Minkowski sum)하면 전체 높이가 `width`인 촉이 됩니다.
 */
export function getHighlighterNib(width: number): HighlighterNib {
  const r = Math.max(1.5, width * 0.14);
  const halfH = Math.max(0.5, width / 2 - r);
  const bodyW = width * 0.4 - 2 * r;
  const halfW = Math.max(0.5, bodyW / 2);
  const skew = halfH * 0.45; // atan(0.45) ≈ 24.2°

  const verts: readonly [Point, Point, Point, Point] = [
    { x: -halfW + skew, y: -halfH },
    { x: halfW + skew, y: -halfH },
    { x: halfW - skew, y: halfH },
    { x: -halfW - skew, y: halfH },
  ];

  return {
    r,
    verts,
    halfExtentX: halfW + skew + r,
    halfExtentY: halfH + r,
  };
}

/** SVG 커서 미리보기용 둥근 평행사변형 외곽선 경로(`d` 속성)를 생성합니다. */
export function getHighlighterCursorPath(width: number): string {
  const { r, verts } = getHighlighterNib(width);
  const normals: Point[] = [];
  for (let i = 0; i < verts.length; i += 1) {
    const a = verts[i]!;
    const b = verts[(i + 1) % verts.length]!;
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const len = Math.hypot(dx, dy) || 1;
    // 시계 방향(Y-down) 변의 외측 단위 법선
    normals.push({ x: dy / len, y: -dx / len });
  }

  const fmt = (n: number) => n.toFixed(2);
  const prevNormal = normals[normals.length - 1]!;
  const firstVertex = verts[0]!;
  const startX = firstVertex.x + r * prevNormal.x;
  const startY = firstVertex.y + r * prevNormal.y;

  const parts: string[] = [`M ${fmt(startX)} ${fmt(startY)}`];
  for (let i = 0; i < verts.length; i += 1) {
    const curr = verts[i]!;
    const next = verts[(i + 1) % verts.length]!;
    const nOut = normals[i]!;
    const arcEndX = curr.x + r * nOut.x;
    const arcEndY = curr.y + r * nOut.y;
    const lineEndX = next.x + r * nOut.x;
    const lineEndY = next.y + r * nOut.y;
    parts.push(`A ${fmt(r)} ${fmt(r)} 0 0 1 ${fmt(arcEndX)} ${fmt(arcEndY)}`);
    parts.push(`L ${fmt(lineEndX)} ${fmt(lineEndY)}`);
  }
  parts.push("Z");
  return parts.join(" ");
}

function cross(o: Point, a: Point, b: Point): number {
  return (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
}

/** 점 집합의 볼록 껍질(Monotone chain)을 반환합니다. */
export function convexHull(points: readonly Point[]): Point[] {
  if (points.length <= 1) return points.map((p) => ({ ...p }));
  const sorted = [...points].sort((a, b) => a.x - b.x || a.y - b.y);
  const lower: Point[] = [];
  for (const p of sorted) {
    while (lower.length >= 2) {
      const o = lower[lower.length - 2]!;
      const a = lower[lower.length - 1]!;
      if (cross(o, a, p) <= 0) lower.pop();
      else break;
    }
    lower.push(p);
  }
  const upper: Point[] = [];
  for (let i = sorted.length - 1; i >= 0; i -= 1) {
    const p = sorted[i]!;
    while (upper.length >= 2) {
      const o = upper[upper.length - 2]!;
      const a = upper[upper.length - 1]!;
      if (cross(o, a, p) <= 0) upper.pop();
      else break;
    }
    upper.push(p);
  }
  lower.pop();
  upper.pop();
  return [...lower, ...upper];
}

/**
 * 펜과 동일한 2차 베지에 중간점 곡선을 최대 ~4px 간격으로 세분화합니다.
 * 1점(단일 클릭)과 2점(Shift 직선)은 그대로 돌려줍니다.
 */
export function subdivideStrokePoints(points: readonly Point[]): Point[] {
  const first = points[0];
  if (!first) return [];
  if (points.length <= 2) return points.map((p) => ({ ...p }));

  const out: Point[] = [{ ...first }];
  for (let i = 1; i < points.length - 1; i += 1) {
    const curr = points[i];
    const next = points[i + 1];
    const prev = out[out.length - 1];
    if (!curr || !next || !prev) continue;
    const midX = (curr.x + next.x) / 2;
    const midY = (curr.y + next.y) / 2;
    const chord = Math.hypot(midX - prev.x, midY - prev.y);
    const steps = Math.max(2, Math.ceil(chord / 4));
    for (let s = 1; s <= steps; s += 1) {
      const t = s / steps;
      const it = 1 - t;
      out.push({
        x: it * it * prev.x + 2 * it * t * curr.x + t * t * midX,
        y: it * it * prev.y + 2 * it * t * curr.y + t * t * midY,
      });
    }
  }
  const last = points[points.length - 1];
  if (last) out.push({ ...last });
  return out;
}

function tracePolygon(ctx: CanvasRenderingContext2D, pts: readonly Point[]) {
  const first = pts[0];
  if (!first) return;
  ctx.beginPath();
  ctx.moveTo(first.x, first.y);
  for (let i = 1; i < pts.length; i += 1) {
    const p = pts[i];
    if (p) ctx.lineTo(p.x, p.y);
  }
  ctx.closePath();
}

/**
 * 형광펜 획을 오프스크린 마스크에 불투명으로 스윕한 뒤 `0.38` 알파로 한 번만 합성해
 * 단일 획 내부가 겹쳐 진해지지 않게 그립니다.
 */
export function drawHighlighterStroke(
  ctx: CanvasRenderingContext2D,
  points: readonly Point[],
  color: string,
  width: number,
) {
  if (points.length === 0) return;

  const nib = getHighlighterNib(width);
  const dense = subdivideStrokePoints(points);
  const first = dense[0];
  if (!first) return;

  let minX = first.x;
  let minY = first.y;
  let maxX = first.x;
  let maxY = first.y;
  for (let i = 1; i < dense.length; i += 1) {
    const p = dense[i];
    if (!p) continue;
    if (p.x < minX) minX = p.x;
    if (p.y < minY) minY = p.y;
    if (p.x > maxX) maxX = p.x;
    if (p.y > maxY) maxY = p.y;
  }

  const padX = Math.ceil(nib.halfExtentX) + 4;
  const padY = Math.ceil(nib.halfExtentY) + 4;
  const sx = Math.floor(minX - padX);
  const sy = Math.floor(minY - padY);
  const sw = Math.max(1, Math.ceil(maxX + padX) - sx);
  const sh = Math.max(1, Math.ceil(maxY + padY) - sy);

  const transform = ctx.getTransform();
  const baseScale = Math.max(
    0.25,
    Math.hypot(transform.a, transform.b),
    Math.hypot(transform.c, transform.d),
  );
  const rawMaxDim = Math.max(sw, sh) * baseScale;
  const renderScale = rawMaxDim > MAX_MASK_DIM ? baseScale * (MAX_MASK_DIM / rawMaxDim) : baseScale;

  const maskPxW = Math.max(1, Math.ceil(sw * renderScale));
  const maskPxH = Math.max(1, Math.ceil(sh * renderScale));

  if (!highlighterMaskCanvas) {
    highlighterMaskCanvas = document.createElement("canvas");
  }
  if (highlighterMaskCanvas.width !== maskPxW) highlighterMaskCanvas.width = maskPxW;
  if (highlighterMaskCanvas.height !== maskPxH) highlighterMaskCanvas.height = maskPxH;

  const mctx = highlighterMaskCanvas.getContext("2d");
  if (!mctx) return;

  mctx.setTransform(1, 0, 0, 1, 0, 0);
  mctx.clearRect(0, 0, maskPxW, maskPxH);
  mctx.setTransform(maskPxW / sw, 0, 0, maskPxH / sh, 0, 0);
  mctx.fillStyle = color;
  mctx.strokeStyle = color;
  mctx.lineWidth = nib.r * 2;
  mctx.lineCap = "round";
  mctx.lineJoin = "round";

  if (dense.length === 1) {
    const poly = nib.verts.map((v) => ({ x: first.x - sx + v.x, y: first.y - sy + v.y }));
    tracePolygon(mctx, poly);
    mctx.fill();
    mctx.stroke();
  } else {
    for (let i = 0; i < dense.length - 1; i += 1) {
      const a = dense[i];
      const b = dense[i + 1];
      if (!a || !b) continue;
      const pts: Point[] = [];
      for (const v of nib.verts) {
        pts.push({ x: a.x - sx + v.x, y: a.y - sy + v.y });
        pts.push({ x: b.x - sx + v.x, y: b.y - sy + v.y });
      }
      const hull = convexHull(pts);
      tracePolygon(mctx, hull);
      mctx.fill();
      mctx.stroke();
    }
  }

  ctx.save();
  // 실제 형광펜처럼 곱하기로 섞습니다. 밝은 바탕만 물들고 어두운 글씨는 거의 그대로 남아 읽기 쉽습니다.
  ctx.globalCompositeOperation = "multiply";
  ctx.globalAlpha = HIGHLIGHTER_ALPHA;
  ctx.drawImage(highlighterMaskCanvas, 0, 0, maskPxW, maskPxH, sx, sy, sw, sh);
  ctx.restore();
}
