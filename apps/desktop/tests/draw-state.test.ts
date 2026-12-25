import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { addStroke, clearDrawing, drawing, fitScale, forgetDrawing, inkBounds, outline, redo, sentArea, undo, type Stroke } from "../src/stores/chat/draw-state.ts";

const line = (points: [number, number][], more: Partial<Stroke> = {}): Stroke => ({ tool: "pen", color: "#000", size: 8, pressed: false, points: points.map(([x, y]) => [x, y, .5]), ...more });
const strokes = () => drawing.getState().strokes;
beforeEach(forgetDrawing);

test("undo and redo go through strokes and a clear", () => {
  const one = line([[0, 0]]), two = line([[9, 9]]);
  addStroke(one); addStroke(two); clearDrawing();
  assert.deepEqual(strokes(), []);
  undo(); assert.deepEqual(strokes(), [one, two]);
  undo(); assert.deepEqual(strokes(), [one]);
  redo(); assert.deepEqual(strokes(), [one, two]);
  undo(); addStroke(line([[5, 5]]));
  redo(); assert.equal(strokes().length, 2);
});

test("nothing happens with nothing to undo, redo or clear", () => {
  undo(); redo(); clearDrawing();
  assert.deepEqual(drawing.getState(), { strokes: [], past: [], future: [] });
});

test("what is sent holds the ink, not the eraser", () => {
  const drawn = [line([[100, 100], [500, 300]]), line([[900, 900]], { tool: "eraser" })];
  assert.deepEqual(inkBounds(drawn), { x: 96, y: 96, width: 408, height: 208 });
  assert.deepEqual(sentArea(drawn), { x: 72, y: 72, width: 456, height: 256 });
  assert.equal(sentArea([drawn[1]]), null);
});

test("a dot is drawn, and sent with paper around it", () => {
  assert.ok(outline(line([[50, 50]])).length > 2);
  assert.deepEqual(sentArea([line([[50, 50]])]), { x: -70, y: -70, width: 240, height: 240 });
});

test("a drawing shrinks to fit a smaller paper and never grows", () => {
  const drawn = [line([[0, 0], [796, 100]])];
  assert.equal(fitScale(drawn, { width: 400, height: 400 }), .5);
  assert.equal(fitScale(drawn, { width: 2000, height: 2000 }), 1);
  assert.equal(fitScale([], { width: 10, height: 10 }), 1);
});
