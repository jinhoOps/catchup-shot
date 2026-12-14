import assert from "node:assert/strict";
import test from "node:test";
import {
  convexHull,
  getHighlighterCursorPath,
  getHighlighterNib,
  subdivideStrokePoints,
} from "../src/lib/editor/highlighter.ts";

test("getHighlighterNib produces a horizontal-top rounded parallelogram matching height", () => {
  const nib = getHighlighterNib(24);
  assert.equal(nib.r, Math.max(1.5, 24 * 0.14));
  assert.equal(nib.verts.length, 4);

  const [tl, tr, br, bl] = nib.verts;
  // Top and bottom edges are horizontal
  assert.equal(tl.y, tr.y);
  assert.equal(bl.y, br.y);
  assert.ok(Math.abs((br.y - tr.y) + 2 * nib.r - 24) < 1e-6);

  // Slanted '/' shape: top vertices are shifted right relative to bottom vertices
  assert.ok(tl.x > bl.x);
  assert.ok(tr.x > br.x);
  assert.ok(tr.x > tl.x);
  assert.ok(br.x > bl.x);
});

test("getHighlighterCursorPath builds a closed rounded-corner path with 4 arcs", () => {
  const d = getHighlighterCursorPath(24);
  assert.ok(d.startsWith("M "));
  assert.ok(d.endsWith(" Z"));
  const arcCount = (d.match(/\bA\s/g) ?? []).length;
  const lineCount = (d.match(/\bL\s/g) ?? []).length;
  assert.equal(arcCount, 4);
  assert.equal(lineCount, 4);
});

test("convexHull computes CCW/CW hull of 8 points for segment sweep", () => {
  const nib = getHighlighterNib(24);
  const a = { x: 10, y: 20 };
  const b = { x: 110, y: 20 };
  const pts = [
    ...nib.verts.map((v) => ({ x: a.x + v.x, y: a.y + v.y })),
    ...nib.verts.map((v) => ({ x: b.x + v.x, y: b.y + v.y })),
  ];
  const hull = convexHull(pts);
  assert.equal(hull.length, 4);
  const xs = hull.map((p) => p.x);
  assert.equal(Math.min(...xs), a.x + nib.verts[3].x);
  assert.equal(Math.max(...xs), b.x + nib.verts[1].x);
});

test("subdivideStrokePoints preserves 1-point and 2-point lines and densifies curves", () => {
  assert.deepEqual(subdivideStrokePoints([{ x: 5, y: 6 }]), [{ x: 5, y: 6 }]);
  assert.deepEqual(
    subdivideStrokePoints([
      { x: 0, y: 0 },
      { x: 100, y: 0 },
    ]),
    [
      { x: 0, y: 0 },
      { x: 100, y: 0 },
    ],
  );
  const dense = subdivideStrokePoints([
    { x: 0, y: 0 },
    { x: 40, y: 40 },
    { x: 80, y: 0 },
  ]);
  assert.ok(dense.length > 6);
  assert.deepEqual(dense[0], { x: 0, y: 0 });
  assert.deepEqual(dense.at(-1), { x: 80, y: 0 });
});
