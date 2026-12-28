// 화살표·사각형·숫자 스탬프 선택 상태의 적중 판정, 이동, 핸들 크기 조절 및 기하 유틸리티.
import type { EditorOp, Point, Rect } from "./model";

export type SelectableShape = Extract<EditorOp, { kind: "arrow" | "rect" | "stamp" }>;
export type ShapeHandle = "move" | "from" | "to" | "nw" | "ne" | "se" | "sw";

export const MIN_SHAPE_SIZE = 4;

export function isSelectableShape(op: EditorOp | null | undefined): op is SelectableShape {
  return op?.kind === "arrow" || op?.kind === "rect" || op?.kind === "stamp";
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

export function distToSegment(p: Point, a: Point, b: Point): number {
  const vx = b.x - a.x;
  const vy = b.y - a.y;
  const lenSq = vx * vx + vy * vy;
  if (lenSq === 0) return Math.hypot(p.x - a.x, p.y - a.y);
  const t = Math.max(0, Math.min(1, ((p.x - a.x) * vx + (p.y - a.y) * vy) / lenSq));
  return Math.hypot(p.x - (a.x + t * vx), p.y - (a.y + t * vy));
}

function clampVal(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function clampToBounds(p: Point, boundsW: number, boundsH: number): Point {
  return {
    x: clampVal(p.x, 0, boundsW),
    y: clampVal(p.y, 0, boundsH),
  };
}

/** 선택된 도형(`arrow` | `rect` | `stamp`)의 핸들 또는 이동 영역 적중 여부를 판정합니다. */
export function hitTestSelectedShape(
  op: SelectableShape,
  pt: Point,
  scale: number,
): ShapeHandle | null {
  const s = Math.max(scale, 0.1);
  const handleTol = 9 / s;

  // 스탬프는 크기를 옵션 줄에서만 바꾸므로 핸들 없이 이동만 합니다.
  if (op.kind === "stamp") {
    return Math.hypot(pt.x - op.at.x, pt.y - op.at.y) <= op.width / 2 + 2 / s ? "move" : null;
  }

  if (op.kind === "arrow") {
    const dTo = Math.hypot(pt.x - op.to.x, pt.y - op.to.y);
    const dFrom = Math.hypot(pt.x - op.from.x, pt.y - op.from.y);
    if (dTo <= handleTol || dFrom <= handleTol) {
      return dTo <= dFrom ? "to" : "from";
    }
    const bodyTol = Math.max(op.width / 2 + 4 / s, 10 / s);
    return distToSegment(pt, op.from, op.to) <= bodyTol ? "move" : null;
  }

  const { x, y, w, h } = op.rect;
  const corners: readonly { kind: "nw" | "ne" | "se" | "sw"; pt: Point }[] = [
    { kind: "nw", pt: { x, y } },
    { kind: "ne", pt: { x: x + w, y } },
    { kind: "se", pt: { x: x + w, y: y + h } },
    { kind: "sw", pt: { x, y: y + h } },
  ];

  // 작은 사각형 중앙을 눌렀을 때는 모서리 핸들보다 본체 이동이 잡히게 합니다.
  const minDim = Math.min(w, h);
  const inCenter =
    minDim > 0 &&
    pt.x >= x + w * 0.25 &&
    pt.x <= x + w * 0.75 &&
    pt.y >= y + h * 0.25 &&
    pt.y <= y + h * 0.75;
  if (inCenter && minDim < handleTol * 3) {
    return "move";
  }

  let bestKind: "nw" | "ne" | "se" | "sw" | null = null;
  let bestDist = handleTol;
  for (const c of corners) {
    const d = Math.hypot(pt.x - c.pt.x, pt.y - c.pt.y);
    if (d <= bestDist) {
      bestDist = d;
      bestKind = c.kind;
    }
  }
  if (bestKind) return bestKind;

  const pad = Math.max(op.width / 2, 6 / s);
  const inOuter = pt.x >= x - pad && pt.x <= x + w + pad && pt.y >= y - pad && pt.y <= y + h + pad;
  return inOuter ? "move" : null;
}

export function cursorForShapeHandle(handle: ShapeHandle | null): string {
  switch (handle) {
    case "nw":
    case "se":
      return "nwse-resize";
    case "ne":
    case "sw":
      return "nesw-resize";
    case "from":
    case "to":
      return "grab";
    case "move":
      return "move";
    default:
      return "crosshair";
  }
}

export function moveSelectedShape(
  origin: SelectableShape,
  delta: Point,
  boundsW: number,
  boundsH: number,
): SelectableShape {
  if (origin.kind === "stamp") {
    const r = origin.width / 2;
    return {
      ...origin,
      at: {
        x: clampVal(origin.at.x + delta.x, Math.min(r, boundsW / 2), Math.max(boundsW - r, boundsW / 2)),
        y: clampVal(origin.at.y + delta.y, Math.min(r, boundsH / 2), Math.max(boundsH - r, boundsH / 2)),
      },
    };
  }

  if (origin.kind === "rect") {
    const nx = clampVal(origin.rect.x + delta.x, 0, Math.max(0, boundsW - origin.rect.w));
    const ny = clampVal(origin.rect.y + delta.y, 0, Math.max(0, boundsH - origin.rect.h));
    return {
      ...origin,
      rect: { ...origin.rect, x: nx, y: ny },
    };
  }

  const minDx = -Math.min(origin.from.x, origin.to.x);
  const maxDx = boundsW - Math.max(origin.from.x, origin.to.x);
  const minDy = -Math.min(origin.from.y, origin.to.y);
  const maxDy = boundsH - Math.max(origin.from.y, origin.to.y);
  const dx = clampVal(delta.x, minDx, Math.max(minDx, maxDx));
  const dy = clampVal(delta.y, minDy, Math.max(minDy, maxDy));

  return {
    ...origin,
    from: { x: origin.from.x + dx, y: origin.from.y + dy },
    to: { x: origin.to.x + dx, y: origin.to.y + dy },
  };
}

export function resizeSelectedShape(
  origin: SelectableShape,
  handle: Exclude<ShapeHandle, "move">,
  pt: Point,
  boundsW: number,
  boundsH: number,
  shiftKey: boolean,
): SelectableShape {
  if (origin.kind === "stamp") return origin;
  const clamped = clampToBounds(pt, boundsW, boundsH);

  if (origin.kind === "arrow") {
    if (handle !== "from" && handle !== "to") return origin;
    const anchor = handle === "from" ? origin.to : origin.from;
    const origTarget = handle === "from" ? origin.from : origin.to;
    let target = shiftKey ? clampToBounds(constrainPoint45(anchor, clamped), boundsW, boundsH) : clamped;

    const dx = target.x - anchor.x;
    const dy = target.y - anchor.y;
    const dist = Math.hypot(dx, dy);
    if (dist < MIN_SHAPE_SIZE) {
      const fx = dist > 1e-6 ? dx : origTarget.x - anchor.x;
      const fy = dist > 1e-6 ? dy : origTarget.y - anchor.y;
      const flen = Math.hypot(fx, fy) || 1;
      target = clampToBounds(
        {
          x: anchor.x + (fx / flen) * MIN_SHAPE_SIZE,
          y: anchor.y + (fy / flen) * MIN_SHAPE_SIZE,
        },
        boundsW,
        boundsH,
      );
      if (Math.hypot(target.x - anchor.x, target.y - anchor.y) < MIN_SHAPE_SIZE) {
        return origin;
      }
    }

    return handle === "from" ? { ...origin, from: target } : { ...origin, to: target };
  }

  if (handle === "from" || handle === "to") return origin;
  const o = origin.rect;
  const anchor: Point = {
    x: handle.includes("w") ? o.x + o.w : o.x,
    y: handle.includes("n") ? o.y + o.h : o.y,
  };

  let nextRect: Rect;
  if (shiftKey) {
    const sx = handle.includes("w") ? -1 : 1;
    const sy = handle.includes("n") ? -1 : 1;
    const maxW = sx < 0 ? anchor.x : boundsW - anchor.x;
    const maxH = sy < 0 ? anchor.y : boundsH - anchor.y;
    const maxSide = Math.max(MIN_SHAPE_SIZE, Math.min(maxW, maxH));
    const dx = Math.max(MIN_SHAPE_SIZE, (clamped.x - anchor.x) * sx);
    const dy = Math.max(MIN_SHAPE_SIZE, (clamped.y - anchor.y) * sy);
    const side = Math.min(maxSide, Math.max(dx, dy));
    nextRect = {
      x: sx < 0 ? anchor.x - side : anchor.x,
      y: sy < 0 ? anchor.y - side : anchor.y,
      w: side,
      h: side,
    };
  } else {
    const left = handle.includes("w")
      ? clampVal(clamped.x, 0, Math.max(0, anchor.x - MIN_SHAPE_SIZE))
      : anchor.x;
    const right = handle.includes("e")
      ? clampVal(clamped.x, Math.min(boundsW, anchor.x + MIN_SHAPE_SIZE), boundsW)
      : anchor.x;
    const top = handle.includes("n")
      ? clampVal(clamped.y, 0, Math.max(0, anchor.y - MIN_SHAPE_SIZE))
      : anchor.y;
    const bottom = handle.includes("s")
      ? clampVal(clamped.y, Math.min(boundsH, anchor.y + MIN_SHAPE_SIZE), boundsH)
      : anchor.y;
    nextRect = {
      x: left,
      y: top,
      w: Math.max(MIN_SHAPE_SIZE, right - left),
      h: Math.max(MIN_SHAPE_SIZE, bottom - top),
    };
  }

  return { ...origin, rect: nextRect };
}
