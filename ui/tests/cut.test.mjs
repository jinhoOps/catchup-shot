import assert from "node:assert/strict";
import test from "node:test";
import { bandBetween, cutOps, cutRows, hitBand, mapOcrLines, moveBand } from "../src/lib/editor/cut.ts";

const crop = { x: 0, y: 0, w: 200, h: 100 };
const band = { y: 40, h: 20 };
const cut = (op) => cutOps([op], band, 100)[0];

test("bandBetween stays in the crop and leaves a minimum height", () => {
  assert.deepEqual(bandBetween(60, 30.4, crop), { y: 30, h: 30 });
  assert.deepEqual(bandBetween(0, 500, crop), { y: 0, h: 84 });
  assert.deepEqual(bandBetween(100, -50, crop), { y: 16, h: 84 });
  assert.deepEqual(bandBetween(10, 40, { x: 0, y: 20, w: 200, h: 50 }), { y: 20, h: 20 });
});

test("moveBand and hitBand handle edges, interior and outside", () => {
  assert.deepEqual(moveBand(band, 500, crop), { y: 80, h: 20 });
  assert.equal(hitBand(null, 50, 5), "new");
  assert.equal(hitBand(band, 38, 5), "top");
  assert.equal(hitBand(band, 62, 5), "bottom");
  assert.equal(hitBand(band, 50, 10), "move");
  assert.equal(hitBand(band, 90, 5), "new");
});

test("cutRows composes repeated cuts in source coordinates", () => {
  const once = cutRows([{ y: 0, h: 100 }], band);
  assert.deepEqual(once, [{ y: 0, h: 40 }, { y: 60, h: 40 }]);
  // 이음매(40)를 걸친 두 번째 띠: 원본 30~40행과 60~70행이 빠집니다.
  assert.deepEqual(cutRows(once, { y: 30, h: 20 }), [{ y: 0, h: 30 }, { y: 70, h: 30 }]);
  assert.deepEqual(cutRows([{ y: 0, h: 100 }], { y: 0, h: 20 }), [{ y: 20, h: 80 }]);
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
  const kept = cutRows([{ y: 0, h: 100 }], band);
  const lines = [
    { text: "위 줄", words: [word("위", 10), word("줄", 10)] },
    { text: "사라짐", words: [word("사라짐", 45)] },
    { text: "반 남음", words: [word("반", 45), word("남음", 58)] },
  ];
  assert.deepEqual(mapOcrLines(lines, kept), [
    lines[0],
    { text: "남음", words: [{ ...word("남음", 40), height: 8 }] },
  ]);
});
