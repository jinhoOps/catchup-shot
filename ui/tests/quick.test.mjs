import assert from "node:assert/strict";
import test from "node:test";
import { parseFrame, placeBar } from "../src/lib/editor/quick.ts";

const stage = { w: 1920, h: 1080 };
const bar = { w: 420, h: 88 };

test("toolbar sits centered below the region when there is room", () => {
  assert.deepEqual(placeBar({ x: 600, y: 200, w: 400, h: 300 }, bar, stage), { x: 590, y: 512, above: false });
});

test("toolbar flips above a region near the bottom edge", () => {
  assert.deepEqual(placeBar({ x: 600, y: 700, w: 400, h: 360 }, bar, stage), { x: 590, y: 600, above: true });
});

test("toolbar goes inside a full-screen region", () => {
  assert.deepEqual(placeBar({ x: 0, y: 0, w: 1920, h: 1080 }, bar, stage), { x: 750, y: 980, above: true });
});

test("toolbar never leaves the screen sideways", () => {
  assert.equal(placeBar({ x: 0, y: 100, w: 40, h: 40 }, bar, stage).x, 12);
  assert.equal(placeBar({ x: 1880, y: 100, w: 40, h: 40 }, bar, stage).x, 1920 - 420 - 12);
});

test("parses a frame and rejects a truncated one", () => {
  const bytes = new Uint8Array(8 + 2 * 1 * 4);
  new DataView(bytes.buffer).setUint32(0, 2, true);
  new DataView(bytes.buffer).setUint32(4, 1, true);
  bytes[8] = 200;
  const frame = parseFrame(bytes);
  assert.equal(frame.width, 2);
  assert.equal(frame.height, 1);
  assert.equal(frame.rgba.length, 8);
  assert.equal(frame.rgba[0], 200);
  assert.throws(() => parseFrame(bytes.slice(0, 12)));
});
