// 중간 잘라내기: 가로 띠(위아래를 이음)나 세로 띠(좌우를 이음)를 들어낼 때의 이미지, 주석, OCR 좌표 계산.
import type { OcrLine } from "../types";
import type { EditorOp, Point, Rect } from "./model";

/** 한 축 위의 구간. `at`부터 `len`픽셀입니다. */
export interface Span {
  at: number;
  len: number;
}

/** 들어낼 띠의 축. `y`는 폭 전체에 걸친 가로 띠, `x`는 높이 전체에 걸친 세로 띠입니다. */
export type CutAxis = "x" | "y";

export interface Band extends Span {
  axis: CutAxis;
}

/** 원본에서 남긴 행과 열. 띠는 늘 이미지 끝에서 끝까지라, 두 목록만으로 결과 이미지가 정해집니다. */
export interface Kept {
  rows: Span[];
  cols: Span[];
}

export type BandHandle = "start" | "end" | "move" | "new";

/** 이보다 얇은 띠는 고른 것으로 치지 않습니다(그냥 클릭한 경우). */
export const MIN_CUT_SIZE = 4;
/** 잘라낸 뒤 보이는 영역에 남겨야 하는 최소 길이. */
export const MIN_REMAINING_SIZE = 16;

const clamp = (v: number, min: number, max: number) => Math.max(min, Math.min(max, v));

/** 끈 방향으로 축을 고릅니다. 위아래로 끌면 가로 띠, 옆으로 끌면 세로 띠입니다. */
export function dragAxis(from: Point, to: Point): CutAxis {
  return Math.abs(to.x - from.x) > Math.abs(to.y - from.y) ? "x" : "y";
}

/** 사각형을 한 축으로 본 구간. */
export function spanOf(rect: Rect, axis: CutAxis): Span {
  return axis === "x" ? { at: rect.x, len: rect.w } : { at: rect.y, len: rect.h };
}

/** 두 좌표 사이의 띠. 보이는 영역(`crop`) 안에 두고, 최소 길이가 남도록 시작점에서 멀어지는 쪽을 줄입니다. */
export function bandBetween(axis: CutAxis, anchor: number, to: number, crop: Rect): Band {
  const { at: min, len } = spanOf(crop, axis);
  const max = min + len;
  const from = Math.round(clamp(anchor, min, max));
  const maxLen = Math.max(0, len - MIN_REMAINING_SIZE);
  const end = Math.round(clamp(clamp(to, min, max), from - maxLen, from + maxLen));
  return { axis, at: Math.min(from, end), len: Math.abs(end - from) };
}

export function moveBand(band: Band, delta: number, crop: Rect): Band {
  const { at: min, len } = spanOf(crop, band.axis);
  return { ...band, at: Math.round(clamp(band.at + delta, min, min + len - band.len)) };
}

export function hitBand(band: Band | null, pt: Point, tolerance: number): BandHandle {
  if (!band) return "new";
  const v = pt[band.axis];
  const end = band.at + band.len;
  const dStart = Math.abs(v - band.at);
  const dEnd = Math.abs(v - end);
  // 얇은 띠도 안쪽에서는 옮길 수 있게 가장자리로 치는 폭을 줄입니다.
  const inside = v > band.at && v < end;
  const tol = inside ? Math.min(tolerance, band.len / 4) : tolerance;
  if (Math.min(dStart, dEnd) <= tol) return dStart <= dEnd ? "start" : "end";
  return inside ? "move" : "new";
}

/** 띠를 들어낸 뒤의 좌표. 띠 안쪽은 이음매로 모입니다. */
function collapse(v: number, band: Span): number {
  if (v <= band.at) return v;
  return v >= band.at + band.len ? v - band.len : band.at;
}

/** 원본에서 남길 구간 목록에서, 지금 이미지 좌표의 `band`를 더 들어냅니다. */
function cutSpans(spans: readonly Span[], band: Span): Span[] {
  const next: Span[] = [];
  let offset = 0;
  for (const span of spans) {
    const before = clamp(band.at - offset, 0, span.len);
    const after = clamp(band.at + band.len - offset, 0, span.len);
    if (before > 0) next.push({ at: span.at, len: before });
    if (after < span.len) next.push({ at: span.at + after, len: span.len - after });
    offset += span.len;
  }
  return next;
}

/** 아무것도 잘라내지 않은 상태. */
export function keepAll(width: number, height: number): Kept {
  return { rows: [{ at: 0, len: height }], cols: [{ at: 0, len: width }] };
}

export function cloneKept(kept: Kept): Kept {
  const clone = (spans: readonly Span[]) => spans.map((span) => ({ ...span }));
  return { rows: clone(kept.rows), cols: clone(kept.cols) };
}

export function sameKept(a: Kept, b: Kept): boolean {
  const same = (p: readonly Span[], q: readonly Span[]) =>
    p.length === q.length && p.every((span, i) => span.at === q[i]?.at && span.len === q[i]?.len);
  return same(a.rows, b.rows) && same(a.cols, b.cols);
}

export function cutKept(kept: Kept, band: Band): Kept {
  return band.axis === "x"
    ? { rows: kept.rows, cols: cutSpans(kept.cols, band) }
    : { rows: cutSpans(kept.rows, band), cols: kept.cols };
}

const total = (spans: readonly Span[]) => spans.reduce((sum, span) => sum + span.len, 0);

/** 원본에서 `kept`만 이어 붙인 새 이미지. 정수 픽셀을 그대로 옮기므로 화질이 바뀌지 않습니다. */
export function composeKept(source: ImageBitmap, kept: Kept): ImageBitmap | null {
  const canvas = new OffscreenCanvas(total(kept.cols), total(kept.rows));
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.imageSmoothingEnabled = false;
  let y = 0;
  for (const row of kept.rows) {
    let x = 0;
    for (const col of kept.cols) {
      ctx.drawImage(source, col.at, row.at, col.len, row.len, x, y, col.len, row.len);
      x += col.len;
    }
    y += row.len;
  }
  return canvas.transferToImageBitmap();
}

/** 선이 띠의 위아래 가장자리와 만나는 곳에 점을 더합니다. 띠 바깥 부분의 모양을 지키기 위해서입니다. */
function splitAtBand(points: readonly Point[], band: Span): Point[] {
  const out: Point[] = [];
  points.forEach((p, i) => {
    const prev = points[i - 1];
    if (prev) {
      const edges = [band.at, band.at + band.len].filter((e) => (prev.y - e) * (p.y - e) < 0);
      if (p.y < prev.y) edges.reverse();
      for (const e of edges) {
        out.push({ x: prev.x + ((p.x - prev.x) * (e - prev.y)) / (p.y - prev.y), y: e });
      }
    }
    out.push(p);
  });
  return out;
}

/** 가로 띠를 들어낼 때의 주석 하나. 세로 띠는 [`transposeOp`]으로 x와 y를 맞바꿔 이 계산을 그대로 씁니다. */
function cutOp(op: EditorOp, band: Span, height: number): EditorOp | null {
  const top = band.at;
  const bottom = band.at + band.len;
  const inside = (y: number) => y > top && y < bottom;
  const swallowed = (y1: number, y2: number) => Math.min(y1, y2) >= top && Math.max(y1, y2) <= bottom;
  const collapsePt = (p: Point): Point => ({ x: p.x, y: collapse(p.y, band) });

  switch (op.kind) {
    case "pen":
    case "highlighter": {
      const ys = op.points.map((p) => p.y);
      if (swallowed(Math.min(...ys), Math.max(...ys))) return null;
      return {
        ...op,
        points: splitAtBand(op.points, band)
          .filter((p) => !inside(p.y))
          .map(collapsePt),
      };
    }
    case "mosaic-stroke": {
      // 가린 내용이 드러나지 않게, 굵기까지 모두 띠 안에 있을 때만 지우고 나머지는 이음매로 모읍니다.
      const ys = op.points.map((p) => p.y);
      const r = op.width / 2;
      if (swallowed(Math.max(0, Math.min(...ys) - r), Math.min(height, Math.max(...ys) + r))) return null;
      return { ...op, points: splitAtBand(op.points, band).map(collapsePt) };
    }
    case "arrow": {
      if (swallowed(op.from.y, op.to.y)) return null;
      const line = splitAtBand([op.from, op.to], band).filter((p) => !inside(p.y));
      const from = line[0];
      const to = line[line.length - 1];
      if (!from || !to) return null;
      return { ...op, from: collapsePt(from), to: collapsePt(to) };
    }
    case "stamp": {
      if (inside(op.at.y)) return null;
      const h = height - band.len;
      const r = op.width / 2;
      const y = clamp(collapse(op.at.y, band), Math.min(r, h / 2), Math.max(h - r, h / 2));
      return { ...op, at: { x: op.at.x, y } };
    }
    case "rect":
    case "mosaic": {
      if (swallowed(op.rect.y, op.rect.y + op.rect.h)) return null;
      let y = collapse(op.rect.y, band);
      let h = collapse(op.rect.y + op.rect.h, band) - y;
      if (op.kind === "mosaic" && h < 2) {
        // 2px보다 얇은 모자이크는 그려지지 않으므로, 가린 줄이 드러나지 않게 두께를 지킵니다.
        y = clamp(Math.floor(y), 0, Math.max(0, height - band.len - 2));
        h = 2;
      }
      return { ...op, rect: { ...op.rect, y, h } };
    }
  }
}

const transposePt = (p: Point): Point => ({ x: p.y, y: p.x });

function transposeOp(op: EditorOp): EditorOp {
  switch (op.kind) {
    case "pen":
    case "highlighter":
    case "mosaic-stroke":
      return { ...op, points: op.points.map(transposePt) };
    case "arrow":
      return { ...op, from: transposePt(op.from), to: transposePt(op.to) };
    case "stamp":
      return { ...op, at: transposePt(op.at) };
    case "rect":
    case "mosaic":
      return { ...op, rect: { x: op.rect.y, y: op.rect.x, w: op.rect.h, h: op.rect.w } };
  }
}

/**
 * 띠를 들어낸 이미지에 맞게 주석을 옮깁니다. 띠 안에만 있던 주석은 함께 사라집니다.
 * `size`는 자르기 전 이미지의 띠 축 방향 길이(가로 띠면 높이, 세로 띠면 너비)입니다.
 */
export function cutOps(ops: readonly EditorOp[], band: Band, size: number): EditorOp[] {
  return ops.flatMap((op) => {
    if (band.axis === "y") return cutOp(op, band, size) ?? [];
    const cut = cutOp(transposeOp(op), band, size);
    return cut ? transposeOp(cut) : [];
  });
}

/** 원본 좌표의 OCR 줄을 `kept`만 남은 이미지 좌표로 옮깁니다. 어느 방향으로든 절반 넘게 잘린 단어는 뺍니다. */
export function mapOcrLines(lines: readonly OcrLine[], kept: Kept): OcrLine[] {
  const map = (spans: readonly Span[], at: number, len: number): Span | null => {
    const toCut = (v: number) => spans.reduce((sum, span) => sum + clamp(v - span.at, 0, span.len), 0);
    const start = toCut(at);
    const left = toCut(at + len) - start;
    return left > 0 && left >= len / 2 ? { at: start, len: left } : null;
  };
  const out: OcrLine[] = [];
  for (const line of lines) {
    const words = line.words.flatMap((word) => {
      const row = map(kept.rows, word.y, word.height);
      const col = map(kept.cols, word.x, word.width);
      return row && col ? [{ ...word, x: col.at, y: row.at, width: col.len, height: row.len }] : [];
    });
    if (words.length === line.words.length) out.push({ ...line, words });
    else if (words.length) out.push({ text: words.map((w) => w.text).join(" "), words });
  }
  return out;
}
