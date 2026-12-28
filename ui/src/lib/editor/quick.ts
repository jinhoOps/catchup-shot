// 영역 캡처(빠른 편집)에서만 쓰는 계산: 도구 모음 자리와 얼린 화면 해석.
import type { Rect } from "./model";

export interface Size {
  w: number;
  h: number;
}

export interface BarPlace {
  x: number;
  y: number;
  /** 고른 영역 위쪽에 놓였는지. 옵션 줄을 도구 모음 위로 뒤집습니다. */
  above: boolean;
}

/** 고른 영역과 도구 모음 사이, 화면 가장자리와의 간격(px). */
const GAP = 12;

/**
 * 도구 모음을 고른 영역 바로 아래 가운데에 놓습니다. 아래가 좁으면 위에, 위도 좁으면(거의 전체 화면)
 * 영역 안쪽 아래에 놓고, 좌우로는 화면 밖으로 나가지 않게 당깁니다.
 */
export function placeBar(region: Rect, bar: Size, stage: Size): BarPlace {
  const centered = region.x + region.w / 2 - bar.w / 2;
  const x = Math.max(GAP, Math.min(stage.w - bar.w - GAP, centered));
  const below = region.y + region.h + GAP;
  if (below + bar.h + GAP <= stage.h) return { x, y: below, above: false };
  const above = region.y - GAP - bar.h;
  if (above >= GAP) return { x, y: above, above: true };
  return { x, y: Math.max(GAP, Math.min(region.y + region.h, stage.h) - GAP - bar.h), above: true };
}

/** `get_capture_frame` 응답(너비·높이 u32 LE + RGBA)을 풉니다. 길이가 맞지 않으면 에러를 던집니다. */
export function parseFrame(bytes: Uint8Array<ArrayBuffer>): {
  width: number;
  height: number;
  rgba: Uint8ClampedArray<ArrayBuffer>;
} {
  if (bytes.byteLength < 8) throw new Error("capture frame is too short");
  const view = new DataView(bytes.buffer, bytes.byteOffset, 8);
  const width = view.getUint32(0, true);
  const height = view.getUint32(4, true);
  const size = width * height * 4;
  if (size === 0 || bytes.byteLength !== 8 + size) throw new Error("capture frame size mismatch");
  return { width, height, rgba: new Uint8ClampedArray(bytes.buffer, bytes.byteOffset + 8, size) };
}
