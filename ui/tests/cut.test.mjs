import assert from "node:assert/strict";
import test from "node:test";
import { bandBetween, cutKept, cutOps, dragAxis, hitBand, keepAll, mapOcrLines, moveBand } from "../src/lib/editor/cut.ts";

const crop = { x: 0, y: 0, w: 200, h: 100 };
const band = { axis: "y", at: 40, len: 20 };
const column = { axis: "x", at: 40, len: 20 };
const cut = (op) => cutOps([op], band, 100)[0];

test("bandBetween stays in the crop and leaves a minimum height", () => {
  assert.deepEqual(bandBetween("y", 60, 30.4, crop), { axis: "y", at: 30, len: 30 });
  assert.deepEqual(bandBetween("y", 0, 500, crop), { axis: "y", at: 0, len: 84 });
  assert.deepEqual(bandBetween("y", 100, -50, crop), { axis: "y", at: 16, len: 84 });
  assert.deepEqual(bandBetween("y", 10, 40, { x: 0, y: 20, w: 200, h: 50 }), { axis: "y", at: 20, len: 20 });
  assert.deepEqual(bandBetween("x", 10, 500, crop), { axis: "x", at: 10, len: 184 });
});

test("moveBand and hitBand handle edges, interior and outside", () => {
  assert.deepEqual(moveBand(band, 500, crop), { axis: "y", at: 80, len: 20 });
  assert.deepEqual(moveBand(column, 500, crop), { axis: "x", at: 180, len: 20 });
  assert.equal(hitBand(null, { x: 0, y: 50 }, 5), "new");
  assert.equal(hitBand(band, { x: 0, y: 38 }, 5), "start");
  assert.equal(hitBand(band, { x: 0, y: 62 }, 5), "end");
  assert.equal(hitBand(band, { x: 0, y: 50 }, 10), "move");
  assert.equal(hitBand(band, { x: 50, y: 90 }, 5), "new");
  assert.equal(hitBand(column, { x: 50, y: 90 }, 5), "move");
  assert.equal(hitBand(column, { x: 62, y: 0 }, 5), "end");
});

test("the drag direction picks the band axis", () => {
  assert.equal(dragAxis({ x: 0, y: 0 }, { x: 5, y: 30 }), "y");
  assert.equal(dragAxis({ x: 50, y: 0 }, { x: 10, y: 20 }), "x");
});

test("cutKept composes repeated cuts on both axes in source coordinates", () => {
  const once = cutKept(keepAll(200, 100), band);
  assert.deepEqual(once, { rows: [{ at: 0, len: 40 }, { at: 60, len: 40 }], cols: [{ at: 0, len: 200 }] });
  // 이음매(40)를 걸친 두 번째 띠: 원본 30~40행과 60~70행이 빠집니다.
  const twice = cutKept(once, { axis: "y", at: 30, len: 20 });
  assert.deepEqual(twice.rows, [{ at: 0, len: 30 }, { at: 70, len: 30 }]);
  const both = cutKept(twice, column);
  assert.deepEqual(both, { rows: twice.rows, cols: [{ at: 0, len: 40 }, { at: 60, len: 140 }] });
  assert.deepEqual(cutKept(keepAll(200, 100), { axis: "y", at: 0, len: 20 }).rows, [{ at: 20, len: 80 }]);
});

test("a column cut moves annotations sideways the way a row cut moves them up", () => {
  const cutX = (op) => cutOps([op], column, 200)[0];
  const rect = (x, w) => ({ kind: "rect", rect: { x, y: 5, w, h: 50 }, color: "#000000", width: 2 });
  assert.deepEqual(cutX(rect(70, 10)).rect, { x: 50, y: 5, w: 10, h: 50 });
  assert.deepEqual(cutX(rect(30, 40)).rect, { x: 30, y: 5, w: 20, h: 50 });
  assert.equal(cutX(rect(42, 10)), undefined);

  const stamp = (x) => ({ kind: "stamp", at: { x, y: 50 }, n: 1, color: "#000000", width: 20 });
  assert.deepEqual(cutX(stamp(80)).at, { x: 60, y: 50 });
  assert.equal(cutX(stamp(50)), undefined);

  const arrow = cutX({ kind: "arrow", from: { x: 0, y: 0 }, to: { x: 100, y: 50 }, color: "#000000", width: 2 });
  assert.deepEqual([arrow.from, arrow.to], [{ x: 0, y: 0 }, { x: 80, y: 50 }]);
  const stroke = { kind: "mosaic-stroke", points: [{ x: 58, y: 10 }, { x: 58, y: 90 }], width: 10, blockSize: 6 };
  assert.deepEqual(cutX(stroke).points, [{ x: 40, y: 10 }, { x: 40, y: 90 }]);
});

test("shapes shift, shrink, or vanish with the band", () => {
  const rect = (y, h) => ({ kind: "rect", rect: { x: 5, y, w: 50, h }, color: "#000000", width: 2 });
  assert.deepEqual(cut(rect(70, 10)).rect, { x: 5, y: 50, w: 50, h: 10 });
  assert.deepEqual(cut(rect(30, 40)).rect, { x: 5, y: 30, w: 50, h: 20 });
  assert.deepEqual(cut(rect(50, 30)).rect, { x: 5, y: 40, w: 50, h: 20 });
  assert.equal(cut(rect(42, 10)), undefined);

  const stamp = (y) => ({ kind: "stamp", at: { x: 50, y }, n: 1, color: "#000000", width: 20 });
  assert.equal(cut(stamp(80)).at.y, 60);
  assert.equal(cut(stamp(50)), undefined);
});

test("strokes and arrows keep their slope outside the band", () => {
  const arrow = cut({ kind: "arrow", from: { x: 0, y: 0 }, to: { x: 50, y: 50 }, color: "#000000", width: 2 });
  assert.deepEqual([arrow.from, arrow.to], [{ x: 0, y: 0 }, { x: 40, y: 40 }]);

  const points = [{ x: 0, y: 0 }, { x: 50, y: 50 }, { x: 100, y: 100 }];
  const pen = cut({ kind: "pen", points, color: "#000000", width: 2 });
  assert.deepEqual(pen.points, [{ x: 0, y: 0 }, { x: 40, y: 40 }, { x: 60, y: 40 }, { x: 100, y: 80 }]);
});

test("mosaics never uncover pixels that remain", () => {
  const stroke = (y) => ({ kind: "mosaic-stroke", points: [{ x: 10, y }, { x: 90, y }], width: 10, blockSize: 6 });
  // 중심은 띠 안이지만 굵기가 띠 밖을 가리고 있으면 남깁니다.
  assert.deepEqual(cut(stroke(58)).points.map((p) => p.y), [40, 40]);
  assert.equal(cut(stroke(50)), undefined);

  const thin = cut({ kind: "mosaic", rect: { x: 0, y: 45, w: 50, h: 16 }, blockSize: 6 });
  assert.deepEqual(thin.rect, { x: 0, y: 40, w: 50, h: 2 });
});

test("mapOcrLines drops removed words and shifts the rest", () => {
  const word = (text, y) => ({ text, x: 0, y, width: 10, height: 10 });
  const kept = cutKept(keepAll(200, 100), band);
  const lines = [
    { text: "위 줄", words: [word("위", 10), word("줄", 10)] },
    { text: "사라짐", words: [word("사라짐", 45)] },
    { text: "반 남음", words: [word("반", 45), word("남음", 58)] },
  ];
  assert.deepEqual(mapOcrLines(lines, kept), [
    lines[0],
    { text: "남음", words: [{ ...word("남음", 40), height: 8 }] },
  ]);

  // 세로 띠: 띠 안의 단어는 빠지고 오른쪽 단어는 왼쪽으로 옮겨집니다.
  const row = { text: "가 나 다", words: [0, 45, 80].map((x, i) => ({ ...word("가나다"[i], 10), x })) };
  const [side] = mapOcrLines([row], cutKept(keepAll(200, 100), column));
  assert.equal(side.text, "가 다");
  assert.deepEqual(side.words.map((w) => w.x), [0, 60]);
});
