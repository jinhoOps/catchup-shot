import assert from "node:assert/strict";
import test from "node:test";
import {
  cursorForShapeHandle,
  hitTestSelectedShape,
  moveObjects,
  moveSelectedShape,
  opsInMarquee,
  pickObject,
  resizeSelectedShape,
  toggleSelection,
} from "../src/lib/editor/selection.ts";

test("hitTestSelectedShape detects rect corners, interior move, and outside null", () => {
  const rectOp = { kind: "rect", rect: { x: 100, y: 80, w: 120, h: 60 }, color: "#D63A24", width: 4.5 };

  assert.equal(hitTestSelectedShape(rectOp, { x: 100, y: 80 }, 1), "nw");
  assert.equal(hitTestSelectedShape(rectOp, { x: 220, y: 80 }, 1), "ne");
  assert.equal(hitTestSelectedShape(rectOp, { x: 220, y: 140 }, 1), "se");
  assert.equal(hitTestSelectedShape(rectOp, { x: 100, y: 140 }, 1), "sw");

  assert.equal(hitTestSelectedShape(rectOp, { x: 160, y: 110 }, 1), "move");
  assert.equal(hitTestSelectedShape(rectOp, { x: 160, y: 80 }, 1), "move");
  assert.equal(hitTestSelectedShape(rectOp, { x: 40, y: 40 }, 1), null);
});

test("hitTestSelectedShape detects arrow endpoints, shaft move, and outside null", () => {
  const arrowOp = { kind: "arrow", from: { x: 20, y: 30 }, to: { x: 120, y: 30 }, color: "#D63A24", width: 4.5 };

  assert.equal(hitTestSelectedShape(arrowOp, { x: 20, y: 30 }, 1), "from");
  assert.equal(hitTestSelectedShape(arrowOp, { x: 120, y: 30 }, 1), "to");
  assert.equal(hitTestSelectedShape(arrowOp, { x: 70, y: 33 }, 1), "move");
  assert.equal(hitTestSelectedShape(arrowOp, { x: 70, y: 80 }, 1), null);
});

test("moveSelectedShape clamps rect and arrow within image bounds", () => {
  const rectOp = { kind: "rect", rect: { x: 50, y: 40, w: 100, h: 50 }, color: "#D63A24", width: 4.5 };
  const movedRect = moveSelectedShape(rectOp, { x: 200, y: -100 }, 200, 150);
  assert.deepEqual(movedRect.rect, { x: 100, y: 0, w: 100, h: 50 });

  const arrowOp = { kind: "arrow", from: { x: 20, y: 30 }, to: { x: 80, y: 60 }, color: "#D63A24", width: 4.5 };
  const movedArrow = moveSelectedShape(arrowOp, { x: -50, y: 100 }, 200, 120);
  assert.deepEqual(movedArrow.from, { x: 0, y: 90 });
  assert.deepEqual(movedArrow.to, { x: 60, y: 120 });
});

test("resizeSelectedShape enforces min size and Shift constraints", () => {
  const rectOp = { kind: "rect", rect: { x: 50, y: 50, w: 80, h: 60 }, color: "#D63A24", width: 4.5 };
  const shrunk = resizeSelectedShape(rectOp, "se", { x: 51, y: 51 }, 300, 300, false);
  assert.equal(shrunk.rect.x, 50);
  assert.equal(shrunk.rect.y, 50);
  assert.ok(shrunk.rect.w >= 4 && shrunk.rect.h >= 4);

  const squared = resizeSelectedShape(rectOp, "se", { x: 150, y: 90 }, 300, 300, true);
  assert.equal(squared.rect.w, squared.rect.h);
  assert.equal(squared.rect.w, 100);

  const arrowOp = { kind: "arrow", from: { x: 100, y: 100 }, to: { x: 150, y: 100 }, color: "#D63A24", width: 4.5 };
  const snapped = resizeSelectedShape(arrowOp, "to", { x: 140, y: 135 }, 300, 300, true);
  const dx = snapped.to.x - snapped.from.x;
  const dy = snapped.to.y - snapped.from.y;
  assert.ok(Math.abs(dx - dy) < 1e-6);
});

test("cursorForShapeHandle maps handles to CSS cursors", () => {
  assert.equal(cursorForShapeHandle("nw"), "nwse-resize");
  assert.equal(cursorForShapeHandle("se"), "nwse-resize");
  assert.equal(cursorForShapeHandle("ne"), "nesw-resize");
  assert.equal(cursorForShapeHandle("sw"), "nesw-resize");
  assert.equal(cursorForShapeHandle("from"), "grab");
  assert.equal(cursorForShapeHandle("to"), "grab");
  assert.equal(cursorForShapeHandle("move"), "move");
  assert.equal(cursorForShapeHandle(null), "crosshair");
});

const box = (x, y, w, h) => ({ kind: "rect", rect: { x, y, w, h }, color: "#D63A24", width: 4 });
const pen = { kind: "pen", points: [{ x: 50, y: 50 }, { x: 90, y: 50 }], color: "#D63A24", width: 5 };

test("pickObject prefers drawn objects, then the smallest enclosing rect", () => {
  const ops = [box(20, 20, 60, 60), pen, box(0, 0, 200, 200)];
  assert.deepEqual(pickObject(ops, null, { x: 60, y: 51 }, 1), { index: 1, handle: "move" });
  assert.deepEqual(pickObject(ops, 2, { x: 60, y: 51 }, 1), { index: 1, handle: "move" });
  assert.deepEqual(pickObject(ops, null, { x: 40, y: 68 }, 1), { index: 0, handle: "move" });
  assert.deepEqual(pickObject(ops, null, { x: 150, y: 150 }, 1), { index: 2, handle: "move" });
  assert.equal(pickObject(ops, null, { x: 300, y: 300 }, 1), null);
});

test("pickObject can treat the inside of a rect as empty", () => {
  const ops = [box(0, 0, 200, 200), pen];
  assert.equal(pickObject(ops, null, { x: 150, y: 150 }, 1, false), null);
  assert.equal(pickObject(ops, 0, { x: 150, y: 150 }, 1, false), null);
  assert.deepEqual(pickObject(ops, null, { x: 0, y: 150 }, 1, false), { index: 0, handle: "move" });
  assert.deepEqual(pickObject(ops, 0, { x: 200, y: 200 }, 1, false), { index: 0, handle: "se" });
  assert.deepEqual(pickObject(ops, null, { x: 60, y: 51 }, 1, false), { index: 1, handle: "move" });
});

test("pickObject keeps the selected object's resize handle on top", () => {
  const ops = [box(50, 50, 100, 100), pen];
  assert.deepEqual(pickObject(ops, null, { x: 50, y: 50 }, 1), { index: 1, handle: "move" });
  assert.deepEqual(pickObject(ops, 0, { x: 50, y: 50 }, 1), { index: 0, handle: "nw" });
});

test("strokes move as a whole within bounds and mosaic areas resize", () => {
  const moved = moveSelectedShape(pen, { x: 500, y: -10 }, 200, 100);
  assert.deepEqual(moved.points, [{ x: 160, y: 40 }, { x: 200, y: 40 }]);
  assert.equal(resizeSelectedShape(pen, "se", { x: 1, y: 1 }, 200, 100, false), pen);

  const mosaic = { kind: "mosaic", rect: { x: 10, y: 10, w: 40, h: 40 }, blockSize: 10 };
  const resized = resizeSelectedShape(mosaic, "se", { x: 80, y: 60 }, 200, 100, false);
  assert.deepEqual(resized.rect, { x: 10, y: 10, w: 70, h: 50 });
});

test("opsInMarquee takes every object the area touches, but not a rect it sits inside", () => {
  const stamp = { kind: "stamp", at: { x: 150, y: 50 }, n: 1, color: "#D63A24", width: 20 };
  const arrow = { kind: "arrow", from: { x: 0, y: 200 }, to: { x: 200, y: 0 }, color: "#D63A24", width: 4 };
  const mosaic = { kind: "mosaic", rect: { x: 40, y: 80, w: 20, h: 20 }, blockSize: 10 };
  const ops = [box(0, 0, 300, 300), pen, stamp, arrow, mosaic];

  assert.deepEqual(opsInMarquee(ops, { x: 60, y: 40, w: 10, h: 20 }), [1]);
  assert.deepEqual(opsInMarquee(ops, { x: 45, y: 40, w: 100, h: 50 }), [1, 2, 3, 4]);
  // 화살표를 감싸는 사각형 안이어도 선에 닿지 않으면 고르지 않습니다.
  assert.deepEqual(opsInMarquee(ops, { x: 150, y: 150, w: 40, h: 40 }), []);
  assert.deepEqual(opsInMarquee(ops, { x: 250, y: 250, w: 100, h: 100 }), [0]);
  // 스탬프는 원으로 봅니다(모서리만 스친 것은 제외).
  assert.deepEqual(opsInMarquee([stamp], { x: 158, y: 58, w: 10, h: 10 }), []);
  assert.deepEqual(opsInMarquee([{ ...pen, points: [{ x: 5, y: 5 }] }], { x: 0, y: 0, w: 4, h: 4 }), [0]);
});

test("moveObjects keeps spacing when one object reaches the edge", () => {
  const ops = [box(10, 10, 20, 20), box(150, 10, 20, 20), pen];
  const moved = moveObjects(ops, [0, 1], { x: 100, y: -50 }, 200, 100);
  assert.deepEqual(moved[0].rect, { x: 40, y: 0, w: 20, h: 20 });
  assert.deepEqual(moved[1].rect, { x: 180, y: 0, w: 20, h: 20 });
  assert.equal(moved[2], pen);
});

test("toggleSelection adds and removes one object", () => {
  assert.deepEqual(toggleSelection([0], 2), [0, 2]);
  assert.deepEqual(toggleSelection([0, 2], 0), [2]);
});
