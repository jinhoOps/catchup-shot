import assert from "node:assert/strict";
import test from "node:test";
import {
  cursorForShapeHandle,
  hitTestSelectedShape,
  moveSelectedShape,
  resizeSelectedShape,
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
