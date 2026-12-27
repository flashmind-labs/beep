import test from "node:test";
import assert from "node:assert/strict";
import { parsePlacements } from "../src/stores/plugins/plugins-state.ts";

const ref = (digit: string, mime = "image/png") => ({ hash: digit.repeat(64), mime });
const image = { kind: "image", asset: ref("a"), width: 60, height: 48, pixelated: true };
const placement = { plugin: "composer-cat", slot: "composer", instance: "composer", position: { kind: "edge", align: "end", offset: 84, sink: 3 }, enter: "none", leave: "none", node: image };
const text = (value: string, tone = "normal") => ({ kind: "text", text: value, tone });
const inline = (slot: string, instance: string, node: unknown) => ({ plugin: "session-notes", slot, instance, position: { kind: "inline" }, enter: "none", leave: "none", node });

test("invalid placements are dropped and the rest kept", () => {
  const bad = [
    { ...placement, slot: "sidebar" },
    { ...placement, position: { ...placement.position, align: "middle" } },
    { ...placement, position: { ...placement.position, offset: -1 } },
    { ...placement, position: { ...placement.position, sink: 1.5 } },
    { ...placement, position: { kind: "inline" } },
    { ...placement, instance: "" },
    { ...placement, position: null },
    { ...placement, plugin: 4 },
    { ...placement, node: { ...image, asset: "https://example.com/cat.png" } },
    { ...placement, node: { ...image, asset: ref("A") } },
    { ...placement, node: { ...image, asset: ref("a", "text/html") } },
    { ...placement, node: { ...image, asset: { hash: "abc", mime: "image/png" } } },
    { ...placement, node: { ...image, asset: null } },
    { ...placement, node: { ...image, width: "60" } },
    { ...placement, node: { ...image, pixelated: 1 } },
    { ...placement, node: { kind: "script" } },
    { ...placement, node: { kind: "row", gap: 2, children: [{ kind: "text" }] } },
    { ...placement, node: { kind: "text", text: "x", tone: "loud" } },
    { ...inline("session.row", "a", text("x")), position: { kind: "edge", align: "end", offset: 0, sink: 0 } },
    null,
    "placement",
  ];
  assert.deepEqual(parsePlacements([...bad, placement]), [placement]);
});
