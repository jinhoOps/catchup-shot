// 숫자 스탬프: 번호 매기기, 적중 판정, 숫자 색 고르기, 그리기.
import type { EditorOp, Point } from "./model";

export type StampOp = Extract<EditorOp, { kind: "stamp" }>;

const INK_DARK = "#1D1715";
const INK_LIGHT = "#FFFFFF";
const FONT_FAMILY = '"Pretendard Variable", "Segoe UI", sans-serif';

/** 다음에 찍을 번호. 남아 있는 가장 큰 번호 다음이라, 실행 취소하거나 마지막 것을 지우면 번호도 되돌아갑니다. */
export function nextStampNumber(ops: readonly EditorOp[]): number {
  return ops.reduce((max, op) => (op.kind === "stamp" ? Math.max(max, op.n) : max), 0) + 1;
}

export function hitTestStamp(op: StampOp, pt: Point, tolerance: number): boolean {
  return Math.hypot(pt.x - op.at.x, pt.y - op.at.y) <= op.width / 2 + tolerance;
}

/** `pt`에 놓인 스탬프 가운데 가장 위에 그려진 것의 인덱스. */
export function findStampAt(ops: readonly EditorOp[], pt: Point, tolerance: number): number | null {
  for (let i = ops.length - 1; i >= 0; i -= 1) {
    const op = ops[i];
    if (op?.kind === "stamp" && hitTestStamp(op, pt, tolerance)) return i;
  }
  return null;
}

/** 원 색(`#RRGGBB`) 위에서 잘 읽히는 숫자 색. */
export function stampInk(hex: string): string {
  const channel = (start: number) => {
    const v = parseInt(hex.slice(start, start + 2), 16) / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  const luminance = 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
  return luminance > 0.35 ? INK_DARK : INK_LIGHT;
}

/** 스탬프 테두리 굵기. */
export function stampRing(width: number): number {
  return Math.max(1.5, width * 0.06);
}

/** 자릿수가 늘어도 원 안에 들어가는 숫자 크기. */
export function stampFontSize(n: number, width: number): number {
  const digits = String(n).length;
  return width * (digits === 1 ? 0.62 : digits === 2 ? 0.5 : 0.36);
}

export function drawStamp(ctx: CanvasRenderingContext2D, op: StampOp) {
  const { at, width, color } = op;
  const ink = stampInk(color);
  const text = String(op.n);
  const ring = stampRing(width);

  ctx.save();
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.arc(at.x, at.y, width / 2, 0, Math.PI * 2);
  ctx.fill();

  // 같은 색 배경 위에서도 보이도록 숫자와 같은 색 테두리를 두릅니다.
  ctx.strokeStyle = ink;
  ctx.lineWidth = ring;
  ctx.beginPath();
  ctx.arc(at.x, at.y, width / 2 - ring / 2, 0, Math.PI * 2);
  ctx.stroke();

  ctx.fillStyle = ink;
  ctx.font = `700 ${stampFontSize(op.n, width)}px ${FONT_FAMILY}`;
  ctx.textAlign = "center";
  ctx.textBaseline = "alphabetic";
  // 글꼴 기준선이 아니라 실제 숫자 모양의 가운데를 원 중심에 맞춥니다.
  const m = ctx.measureText(text);
  ctx.fillText(text, at.x, at.y + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
  ctx.restore();
}
