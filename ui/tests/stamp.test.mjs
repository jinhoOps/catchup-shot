import assert from "node:assert/strict";
import test from "node:test";
import {
  hitTestSelectedShape,
  isSelectableShape,
  moveSelectedShape,
  resizeSelectedShape,
} from "../src/lib/editor/selection.ts";
import { findStampAt, nextStampNumber, stampInk } from "../src/lib/editor/stamp.ts";

const stamp = (n, x, y) => ({ kind: "stamp", at: { x, y }, n, color: "#D63A24", width: 40 });
const rect = { kind: "rect", rect: { x: 0, y: 0, w: 200, h: 200 }, color: "#D63A24", width: 4.5 };

test("nextStampNumber continues after the largest remaining number", () => {
  assert.equal(nextStampNumber([]), 1);
  assert.equal(nextStampNumber([rect, stamp(1, 50, 50), stamp(2, 90, 50)]), 3);
  assert.equal(nextStampNumber([stamp(1, 50, 50), stamp(3, 90, 50)]), 4);
  assert.equal(nextStampNumber([stamp(1, 50, 50)]), 2);
});

test("findStampAt picks the topmost stamp and ignores other shapes", () => {
  const ops = [stamp(1, 50, 50), stamp(2, 60, 50), rect];
  assert.equal(findStampAt(ops, { x: 55, y: 50 }, 0), 1);
  assert.equal(findStampAt(ops, { x: 32, y: 50 }, 0), 0);
  assert.equal(findStampAt(ops, { x: 150, y: 150 }, 0), null);
});

test("stamps are selectable, move-only, and stay fully inside the image", () => {
  const op = stamp(1, 50, 50);
  assert.ok(isSelectableShape(op));
  assert.equal(hitTestSelectedShape(op, { x: 65, y: 50 }, 1), "move");
  assert.equal(hitTestSelectedShape(op, { x: 80, y: 50 }, 1), null);
  assert.deepEqual(moveSelectedShape(op, { x: 10, y: -5 }, 200, 100).at, { x: 60, y: 45 });
  assert.deepEqual(moveSelectedShape(op, { x: 500, y: -500 }, 200, 100).at, { x: 180, y: 20 });
  // 스탬프보다 작은 이미지에서는 가운데에 둡니다.
  assert.deepEqual(moveSelectedShape(op, { x: 500, y: 0 }, 30, 100).at, { x: 15, y: 50 });
  assert.equal(resizeSelectedShape(op, "se", { x: 90, y: 90 }, 200, 100, false), op);
});

test("stampInk keeps numbers readable on light and dark colors", () => {
  assert.equal(stampInk("#D63A24"), "#FFFFFF");
  assert.equal(stampInk("#1D1715"), "#FFFFFF");
  assert.equal(stampInk("#E5A000"), "#1D1715");
  assert.equal(stampInk("#FFFFFF"), "#1D1715");
});
