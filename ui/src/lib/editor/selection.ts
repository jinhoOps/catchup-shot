// 주석 선택 상태의 적중 판정, 이동, 핸들 크기 조절 및 기하 유틸리티.
import type { EditorOp, Point, Rect } from "./model";

export type ShapeHandle = "move" | "from" | "to" | "nw" | "ne" | "se" | "sw";

export const MIN_SHAPE_SIZE = 4;

/** 그린 직후 선택 상태로 남는 주석인지. 객체 선택 도구로는 종류와 관계없이 고를 수 있습니다. */
export function staysSelected(op: EditorOp): boolean {
  return op.kind === "arrow" || op.kind === "rect" || op.kind === "stamp";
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

/** `pt` 주변 `tolerance` px 안에서 이 주석과 닿았는지 판정합니다(지우개와 객체 선택). 사각형은 테두리만 봅니다. */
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
    case "stamp":
      return Math.hypot(pt.x - op.at.x, pt.y - op.at.y) <= op.width / 2 + tolerance;
    case "mosaic":
      return (
        pt.x >= op.rect.x - tolerance &&
        pt.x <= op.rect.x + op.rect.w + tolerance &&
        pt.y >= op.rect.y - tolerance &&
        pt.y <= op.rect.y + op.rect.h + tolerance
      );
  }
}

/**
 * `pt`를 눌렀을 때 잡히는 주석과 핸들. 이미 고른 주석의 크기 조절 핸들이 먼저이고,
 * 다음은 가장 위에 그려진 주석, 마지막은 `pt`를 둘러싼 가장 작은 사각형입니다(빈 안쪽을 눌러도 잡히게).
 * `insideRects`가 `false`면 사각형 안쪽은 빈 곳으로 봅니다.
 */
export function pickObject(
  ops: readonly EditorOp[],
  selected: number | null,
  pt: Point,
  scale: number,
  insideRects = true,
): { index: number; handle: ShapeHandle } | null {
  const current = selected === null ? undefined : ops[selected];
  if (selected !== null && current) {
    const handle = hitTestSelectedShape(current, pt, scale);
    if (handle && handle !== "move") return { index: selected, handle };
  }

  const tol = 6 / Math.max(scale, 0.1);
  let inside: number | null = null;
  let insideArea = Infinity;
  for (let i = ops.length - 1; i >= 0; i -= 1) {
    const op = ops[i];
    if (!op) continue;
    if (hitTestOp(op, pt, tol)) return { index: i, handle: "move" };
    if (op.kind !== "rect" || !insideRects) continue;
    const { x, y, w, h } = op.rect;
    if (pt.x >= x && pt.x <= x + w && pt.y >= y && pt.y <= y + h && w * h < insideArea) {
      inside = i;
      insideArea = w * h;
    }
  }
  return inside === null ? null : { index: inside, handle: "move" };
}

/** 끌어서 고른 영역 `area`에 조금이라도 닿은 주석의 번호. 사각형은 테두리만 보므로 안쪽만 끌면 잡히지 않습니다. */
export function opsInMarquee(ops: readonly EditorOp[], area: Rect): number[] {
  return ops.flatMap((op, i) => (touchesArea(op, area) ? i : []));
}

/** Shift·Ctrl 클릭: 이미 고른 것이면 빼고, 아니면 더합니다. */
export function toggleSelection(selection: readonly number[], index: number): number[] {
  return selection.includes(index) ? selection.filter((i) => i !== index) : [...selection, index];
}

function touchesArea(op: EditorOp, area: Rect): boolean {
  switch (op.kind) {
    case "mosaic":
      return rectsTouch(op.rect, area);
    case "rect": {
      const half = op.width / 2;
      const inner = inflate(op.rect, -half);
      const onlyInside =
        area.x > inner.x &&
        area.y > inner.y &&
        area.x + area.w < inner.x + inner.w &&
        area.y + area.h < inner.y + inner.h;
      return rectsTouch(inflate(op.rect, half), area) && !onlyInside;
    }
    case "stamp": {
      const near = clampToArea(op.at, area);
      return Math.hypot(op.at.x - near.x, op.at.y - near.y) <= op.width / 2;
    }
    case "arrow":
      return segmentTouches(op.from, op.to, inflate(area, op.width / 2));
    default: {
      const grown = inflate(area, op.width / 2);
      return op.points.some((p, i) => segmentTouches(op.points[i - 1] ?? p, p, grown));
    }
  }
}

function inflate(r: Rect, by: number): Rect {
  return { x: r.x - by, y: r.y - by, w: r.w + by * 2, h: r.h + by * 2 };
}

function rectsTouch(a: Rect, b: Rect): boolean {
  return a.x <= b.x + b.w && b.x <= a.x + a.w && a.y <= b.y + b.h && b.y <= a.y + a.h;
}

function clampToArea(p: Point, area: Rect): Point {
  return { x: clampVal(p.x, area.x, area.x + area.w), y: clampVal(p.y, area.y, area.y + area.h) };
}

/** 선분 `a`–`b`가 `area`를 지나는지(Liang–Barsky). */
function segmentTouches(a: Point, b: Point, area: Rect): boolean {
  let t0 = 0;
  let t1 = 1;
  const sides = [
    [a.x - b.x, a.x - area.x],
    [b.x - a.x, area.x + area.w - a.x],
    [a.y - b.y, a.y - area.y],
    [b.y - a.y, area.y + area.h - a.y],
  ] as const;
  for (const [d, q] of sides) {
    if (d === 0) {
      if (q < 0) return false;
    } else if (d < 0) {
      t0 = Math.max(t0, q / d);
    } else {
      t1 = Math.min(t1, q / d);
    }
  }
  return t0 <= t1;
}

/** 점들을 감싸는 사각형. */
export function boundsOfPoints(points: readonly Point[]): Rect {
  let x1 = Infinity;
  let y1 = Infinity;
  let x2 = -Infinity;
  let y2 = -Infinity;
  for (const p of points) {
    x1 = Math.min(x1, p.x);
    y1 = Math.min(y1, p.y);
    x2 = Math.max(x2, p.x);
    y2 = Math.max(y2, p.y);
  }
  return points.length ? { x: x1, y: y1, w: x2 - x1, h: y2 - y1 } : { x: 0, y: 0, w: 0, h: 0 };
}

/** 선택된 주석의 핸들 또는 이동 영역 적중 여부를 판정합니다. */
export function hitTestSelectedShape(
  op: EditorOp,
  pt: Point,
  scale: number,
): ShapeHandle | null {
  const s = Math.max(scale, 0.1);
  const handleTol = 9 / s;

  // 스탬프는 크기를 옵션 줄에서만 바꾸므로 핸들 없이 이동만 합니다.
  if (op.kind === "stamp") {
    return Math.hypot(pt.x - op.at.x, pt.y - op.at.y) <= op.width / 2 + 2 / s ? "move" : null;
  }

  // 펜·형광펜·모자이크 펜은 크기 조절 없이 이동만 합니다.
  if (op.kind === "pen" || op.kind === "highlighter" || op.kind === "mosaic-stroke") {
    return hitTestOp(op, pt, 6 / s) ? "move" : null;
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

  const pad = Math.max(op.kind === "rect" ? op.width / 2 : 0, 6 / s);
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
  origin: EditorOp,
  delta: Point,
  boundsW: number,
  boundsH: number,
): EditorOp {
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

  if (origin.kind === "rect" || origin.kind === "mosaic") {
    const nx = clampVal(origin.rect.x + delta.x, 0, Math.max(0, boundsW - origin.rect.w));
    const ny = clampVal(origin.rect.y + delta.y, 0, Math.max(0, boundsH - origin.rect.h));
    return {
      ...origin,
      rect: { ...origin.rect, x: nx, y: ny },
    };
  }

  const b = boundsOfPoints(origin.kind === "arrow" ? [origin.from, origin.to] : origin.points);
  const dx = clampVal(delta.x, -b.x, Math.max(-b.x, boundsW - b.x - b.w));
  const dy = clampVal(delta.y, -b.y, Math.max(-b.y, boundsH - b.y - b.h));

  if (origin.kind !== "arrow") {
    return { ...origin, points: origin.points.map((p) => ({ x: p.x + dx, y: p.y + dy })) };
  }

  return {
    ...origin,
    from: { x: origin.from.x + dx, y: origin.from.y + dy },
    to: { x: origin.to.x + dx, y: origin.to.y + dy },
  };
}

/** `indexes`의 주석을 함께 옮깁니다. 하나라도 이미지 끝에 닿으면 모두 거기서 멈춰 서로의 간격이 유지됩니다. */
export function moveObjects(
  ops: readonly EditorOp[],
  indexes: readonly number[],
  delta: Point,
  boundsW: number,
  boundsH: number,
): EditorOp[] {
  let [minX, maxX, minY, maxY] = [-Infinity, Infinity, -Infinity, Infinity];
  for (const i of indexes) {
    const op = ops[i];
    if (!op) continue;
    const b = boundsOfOp(op);
    minX = Math.max(minX, -b.x);
    maxX = Math.min(maxX, boundsW - b.x - b.w);
    minY = Math.max(minY, -b.y);
    maxY = Math.min(maxY, boundsH - b.y - b.h);
  }
  // 이미 밖으로 나가 있는 주석은 더 나가지만 않게 합니다.
  const dx = clampVal(delta.x, Math.min(0, minX), Math.max(0, maxX));
  const dy = clampVal(delta.y, Math.min(0, minY), Math.max(0, maxY));
  return ops.map((op, i) => (indexes.includes(i) ? translateOp(op, dx, dy) : op));
}

function translateOp(op: EditorOp, dx: number, dy: number): EditorOp {
  const shift = (p: Point): Point => ({ x: p.x + dx, y: p.y + dy });
  switch (op.kind) {
    case "stamp":
      return { ...op, at: shift(op.at) };
    case "rect":
    case "mosaic":
      return { ...op, rect: { ...op.rect, ...shift(op.rect) } };
    case "arrow":
      return { ...op, from: shift(op.from), to: shift(op.to) };
    default:
      return { ...op, points: op.points.map(shift) };
  }
}

/** 이동 한계를 잴 때 쓰는 사각형. 선 굵기는 넣지 않습니다. */
function boundsOfOp(op: EditorOp): Rect {
  switch (op.kind) {
    case "stamp":
      return { x: op.at.x - op.width / 2, y: op.at.y - op.width / 2, w: op.width, h: op.width };
    case "rect":
    case "mosaic":
      return op.rect;
    case "arrow":
      return boundsOfPoints([op.from, op.to]);
    default:
      return boundsOfPoints(op.points);
  }
}

export function resizeSelectedShape(
  origin: EditorOp,
  handle: Exclude<ShapeHandle, "move">,
  pt: Point,
  boundsW: number,
  boundsH: number,
  shiftKey: boolean,
): EditorOp {
  if (origin.kind !== "arrow" && origin.kind !== "rect" && origin.kind !== "mosaic") return origin;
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
