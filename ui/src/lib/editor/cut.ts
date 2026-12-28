// 중간 잘라내기: 가로 띠를 들어내고 위아래를 이어 붙일 때의 이미지 행, 주석, OCR 좌표 계산.
import type { OcrLine } from "../types";
import type { EditorOp, Point, Rect } from "./model";

/** 이미지 폭 전체에 걸친 가로 띠. `y`부터 `h`행입니다. */
export interface RowBand {
  y: number;
  h: number;
}

export type BandHandle = "top" | "bottom" | "move" | "new";

/** 이보다 얇은 띠는 고른 것으로 치지 않습니다(그냥 클릭한 경우). */
export const MIN_CUT_HEIGHT = 4;
/** 잘라낸 뒤 보이는 영역에 남겨야 하는 최소 높이. */
export const MIN_REMAINING_HEIGHT = 16;

const clamp = (v: number, min: number, max: number) => Math.max(min, Math.min(max, v));

/** 두 높이 사이의 띠. 보이는 영역(`crop`) 안에 두고, 최소 높이가 남도록 시작점에서 멀어지는 쪽을 줄입니다. */
export function bandBetween(anchorY: number, y: number, crop: Rect): RowBand {
  const top = crop.y;
  const bottom = crop.y + crop.h;
  const from = Math.round(clamp(anchorY, top, bottom));
  const maxH = Math.max(0, crop.h - MIN_REMAINING_HEIGHT);
  const to = Math.round(clamp(clamp(y, top, bottom), from - maxH, from + maxH));
  return { y: Math.min(from, to), h: Math.abs(to - from) };
}

export function moveBand(band: RowBand, dy: number, crop: Rect): RowBand {
  return { ...band, y: Math.round(clamp(band.y + dy, crop.y, crop.y + crop.h - band.h)) };
}

export function hitBand(band: RowBand | null, y: number, tolerance: number): BandHandle {
  if (!band) return "new";
  const dTop = Math.abs(y - band.y);
  const dBottom = Math.abs(y - (band.y + band.h));
  // 얇은 띠도 안쪽에서는 옮길 수 있게 가장자리로 치는 폭을 줄입니다.
  const inside = y > band.y && y < band.y + band.h;
  const tol = inside ? Math.min(tolerance, band.h / 4) : tolerance;
  if (Math.min(dTop, dBottom) <= tol) return dTop <= dBottom ? "top" : "bottom";
  return inside ? "move" : "new";
}

/** 띠를 들어낸 뒤의 높이 좌표. 띠 안쪽은 이음매로 모입니다. */
export function collapseY(y: number, band: RowBand): number {
  if (y <= band.y) return y;
  return y >= band.y + band.h ? y - band.h : band.y;
}

/** 원본에서 남길 행 목록(`kept`)에서, 지금 이미지 좌표의 `band`를 더 들어냅니다. */
export function cutRows(kept: readonly RowBand[], band: RowBand): RowBand[] {
  const next: RowBand[] = [];
  let offset = 0;
  for (const row of kept) {
    const above = clamp(band.y - offset, 0, row.h);
    const below = clamp(band.y + band.h - offset, 0, row.h);
    if (above > 0) next.push({ y: row.y, h: above });
    if (below < row.h) next.push({ y: row.y + below, h: row.h - below });
    offset += row.h;
  }
  return next;
}

/** 원본에서 `kept` 행만 이어 붙인 새 이미지. 정수 행을 그대로 옮기므로 화질이 바뀌지 않습니다. */
export function composeRows(source: ImageBitmap, kept: readonly RowBand[]): ImageBitmap | null {
  const canvas = new OffscreenCanvas(source.width, kept.reduce((sum, row) => sum + row.h, 0));
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.imageSmoothingEnabled = false;
  let y = 0;
  for (const row of kept) {
    ctx.drawImage(source, 0, row.y, source.width, row.h, 0, y, source.width, row.h);
    y += row.h;
  }
  return canvas.transferToImageBitmap();
}

/** 선이 띠의 위아래 가장자리와 만나는 곳에 점을 더합니다. 띠 바깥 부분의 모양을 지키기 위해서입니다. */
function splitAtBand(points: readonly Point[], band: RowBand): Point[] {
  const out: Point[] = [];
  points.forEach((p, i) => {
    const prev = points[i - 1];
    if (prev) {
      const edges = [band.y, band.y + band.h].filter((e) => (prev.y - e) * (p.y - e) < 0);
      if (p.y < prev.y) edges.reverse();
      for (const e of edges) {
        out.push({ x: prev.x + ((p.x - prev.x) * (e - prev.y)) / (p.y - prev.y), y: e });
      }
    }
    out.push(p);
  });
  return out;
}

function cutOp(op: EditorOp, band: RowBand, height: number): EditorOp | null {
  const top = band.y;
  const bottom = band.y + band.h;
  const inside = (y: number) => y > top && y < bottom;
  const swallowed = (y1: number, y2: number) => Math.min(y1, y2) >= top && Math.max(y1, y2) <= bottom;
  const collapse = (p: Point): Point => ({ x: p.x, y: collapseY(p.y, band) });

  switch (op.kind) {
    case "pen":
    case "highlighter": {
      const ys = op.points.map((p) => p.y);
      if (swallowed(Math.min(...ys), Math.max(...ys))) return null;
      return {
        ...op,
        points: splitAtBand(op.points, band)
          .filter((p) => !inside(p.y))
          .map(collapse),
      };
    }
    case "mosaic-stroke": {
      // 가린 내용이 드러나지 않게, 굵기까지 모두 띠 안에 있을 때만 지우고 나머지는 이음매로 모읍니다.
      const ys = op.points.map((p) => p.y);
      const r = op.width / 2;
      if (swallowed(Math.max(0, Math.min(...ys) - r), Math.min(height, Math.max(...ys) + r))) return null;
      return { ...op, points: splitAtBand(op.points, band).map(collapse) };
    }
    case "arrow": {
      if (swallowed(op.from.y, op.to.y)) return null;
      const line = splitAtBand([op.from, op.to], band).filter((p) => !inside(p.y));
      const from = line[0];
      const to = line[line.length - 1];
      if (!from || !to) return null;
      return { ...op, from: collapse(from), to: collapse(to) };
    }
    case "stamp": {
      if (inside(op.at.y)) return null;
      const h = height - band.h;
      const r = op.width / 2;
      const y = clamp(collapseY(op.at.y, band), Math.min(r, h / 2), Math.max(h - r, h / 2));
      return { ...op, at: { x: op.at.x, y } };
    }
    case "rect":
    case "mosaic": {
      if (swallowed(op.rect.y, op.rect.y + op.rect.h)) return null;
      let y = collapseY(op.rect.y, band);
      let h = collapseY(op.rect.y + op.rect.h, band) - y;
      if (op.kind === "mosaic" && h < 2) {
        // 2px보다 얇은 모자이크는 그려지지 않으므로, 가린 줄이 드러나지 않게 두께를 지킵니다.
        y = clamp(Math.floor(y), 0, Math.max(0, height - band.h - 2));
        h = 2;
      }
      return { ...op, rect: { ...op.rect, y, h } };
    }
  }
}

/** 띠를 들어낸 이미지에 맞게 주석을 옮깁니다. 띠 안에만 있던 주석은 함께 사라집니다. `height`는 자르기 전 높이입니다. */
export function cutOps(ops: readonly EditorOp[], band: RowBand, height: number): EditorOp[] {
  return ops.map((op) => cutOp(op, band, height)).filter((op) => op !== null);
}

/** 원본 좌표의 OCR 줄을 `kept` 행만 남은 이미지 좌표로 옮깁니다. 절반 넘게 잘린 단어는 뺍니다. */
export function mapOcrLines(lines: readonly OcrLine[], kept: readonly RowBand[]): OcrLine[] {
  const toCut = (y: number) => kept.reduce((sum, row) => sum + clamp(y - row.y, 0, row.h), 0);
  const out: OcrLine[] = [];
  for (const line of lines) {
    const words = line.words.flatMap((word) => {
      const y = toCut(word.y);
      const height = toCut(word.y + word.height) - y;
      return height > 0 && height >= word.height / 2 ? [{ ...word, y, height }] : [];
    });
    if (words.length === line.words.length) out.push({ ...line, words });
    else if (words.length) out.push({ text: words.map((w) => w.text).join(" "), words });
  }
  return out;
}
