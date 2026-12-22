import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_LAYOUT,
  KEPT_TABS,
  SIDE_BY_SIDE_MIN,
  ZOOM_MAX,
  MEDIA_EXTENSIONS,
  mediaKind,
  baseName,
  isCloseKey,
  leavesTerminal,
  moveTab,
  paneSize,
  pinchStep,
  readLayout,
  reorderTabIds,
  resolvePath,
  splitTabs,
  tabDock,
  withDefaultDock,
  withFolded,
  withTabOrder,
  withWindowFold,
  zoomAt,
  type Touches,
} from "../src/stores/agentpane/media-state.ts";

test("a relative path is the session folder's", () => {
  assert.equal(resolvePath("/srv/project", "out/a.glb"), "/srv/project/out/a.glb");
  assert.equal(resolvePath("/srv/project/", "./out/./a.glb"), "/srv/project/out/a.glb");
  assert.equal(resolvePath("/srv/project/app", "../shared/a.pdf"), "/srv/project/shared/a.pdf");
  assert.equal(resolvePath("/srv/project", "/tmp/a.mp4"), "/tmp/a.mp4");
  assert.equal(resolvePath("/srv/project", "~/renders/a.mp4"), "~/renders/a.mp4");
  assert.equal(resolvePath("/srv", "../../../a.pdf"), "/a.pdf");
  assert.equal(baseName("/srv/project/out/a.glb"), "a.glb");
});

test("a stored layout that does not read is the default", () => {
  assert.deepEqual(readLayout(null), DEFAULT_LAYOUT);
  assert.deepEqual(readLayout("not json"), DEFAULT_LAYOUT);
  assert.deepEqual(readLayout("[1]"), { ...DEFAULT_LAYOUT });
  // One from before tabs had docks: folded is all docks folded.
  assert.deepEqual(readLayout('{"dock":"bottom","right":412.4,"bottom":-3,"hidden":true}'),
    { dock: "bottom", right: 412, rightBottom: null, bottom: null, hidden: { right: true, rightBottom: true, bottom: true }, tabs: {}, order: [] });
  assert.deepEqual(readLayout('{"dock":"left","right":"wide"}'), DEFAULT_LAYOUT);
  assert.deepEqual(readLayout('{"hidden":{"bottom":true},"tabs":{"files":"right","changes":"rightBottom","term:a":"bottom","x":"left","data:image/png;base64,AA":"bottom"}}'),
    { ...DEFAULT_LAYOUT, hidden: { right: false, rightBottom: false, bottom: true }, tabs: { files: "right", changes: "rightBottom", "term:a": "bottom" } });
  // What reads back is its own: changing it leaves the default alone.
  readLayout(null).hidden.right = true;
  assert.equal(DEFAULT_LAYOUT.hidden.right, false);
});

test("a tab dragged to a dock stays there", () => {
  const moved = moveTab({ ...DEFAULT_LAYOUT, hidden: { right: false, rightBottom: false, bottom: true } }, "term:fix-login", "bottom");
  assert.equal(tabDock(moved, "term:fix-login"), "bottom");
  assert.equal(tabDock(moved, "files"), "right");
  // The dock it went to unfolds.
  assert.equal(moved.hidden.bottom, false);
  assert.deepEqual(readLayout(JSON.stringify(moved)), moved);
  // Docks show their tabs, on a narrow window too, where the right pane folds to its
  // strip; a phone, laid out at width 0, shows them all at the bottom.
  const ids = ["files", "term:fix-login", "/srv/a.png"];
  assert.deepEqual(splitTabs(moved, ids, 1200), { right: ["files", "/srv/a.png"], rightBottom: [], bottom: ["term:fix-login"] });
  assert.deepEqual(splitTabs(moved, ids, SIDE_BY_SIDE_MIN - 1), { right: ["files", "/srv/a.png"], rightBottom: [], bottom: ["term:fix-login"] });
  assert.deepEqual(splitTabs(moved, ids, 0), { right: [], rightBottom: [], bottom: ids });
  // Back to the right: the bottom dock has no tabs, so it goes.
  const back = moveTab(moved, "term:fix-login", "right");
  assert.deepEqual(splitTabs(back, ids, 1200), { right: ids, rightBottom: [], bottom: [] });
});

test("splitting the right column places tabs in rightBottom and promotes them if right empties", () => {
  const split = moveTab({ ...DEFAULT_LAYOUT, hidden: { right: true, rightBottom: true, bottom: false } }, "changes", "rightBottom");
  // Moving to rightBottom unfolds both rightBottom and the right column.
  assert.deepEqual(split.hidden, { right: false, rightBottom: false, bottom: false });
  assert.deepEqual(splitTabs(split, ["files", "changes", "artifacts"], 1200), {
    right: ["files", "artifacts"],
    rightBottom: ["changes"],
    bottom: [],
  });
  // When no tabs remain in right (e.g. a session with only the tab in rightBottom), rightBottom promotes into right.
  assert.deepEqual(splitTabs(split, ["changes"], 1200), {
    right: ["changes"],
    rightBottom: [],
    bottom: [],
  });
  // On a phone (width 0), rightBottom joins bottom too.
  assert.deepEqual(splitTabs(split, ["files", "changes"], 0), {
    right: [],
    rightBottom: [],
    bottom: ["files", "changes"],
  });
});

test("reordering tabs within a strip persists keepable order and leaves newly added tabs at the end", () => {
  assert.deepEqual(reorderTabIds(["files", "changes", "artifacts"], "changes", 0), ["changes", "files", "artifacts"]);
  assert.deepEqual(reorderTabIds(["files", "changes", "artifacts"], "files", 3), ["changes", "artifacts", "files"]);
  const ordered = withTabOrder(DEFAULT_LAYOUT, ["changes", "files"]);
  assert.deepEqual(readLayout(JSON.stringify(ordered)).order, ["changes", "files"]);
  assert.deepEqual(splitTabs(ordered, ["files", "changes", "running"], 1200), {
    right: ["changes", "files", "running"],
    rightBottom: [],
    bottom: [],
  });
});

test("only the newest tab moves are kept, and none of a picture by its data", () => {
  let l = DEFAULT_LAYOUT;
  for (let i = 0; i < KEPT_TABS + 5; i++) l = moveTab(l, `term:t${i}`, "bottom");
  assert.equal(Object.keys(l.tabs).length, KEPT_TABS);
  assert.equal(tabDock(l, "term:t0"), "right");
  assert.equal(tabDock(l, `term:t${KEPT_TABS + 4}`), "bottom");
  assert.deepEqual(moveTab(DEFAULT_LAYOUT, "data:image/png;base64,AA", "bottom").tabs, {});
  // A move the window does not keep still counts while it is open.
  const m = new Map([["data:image/png;base64,AA", "bottom" as const]]);
  assert.deepEqual(splitTabs(DEFAULT_LAYOUT, ["files", "data:image/png;base64,AA"], 1200, m),
    { right: ["files"], rightBottom: [], bottom: ["data:image/png;base64,AA"] });
});

test("zooming keeps the point under the pointer in place", () => {
  const v = zoomAt({ scale: 1, x: 0, y: 0, fit: true }, 2, 100, 50);
  assert.deepEqual(v, { scale: 2, x: -100, y: -50, fit: false });
  // The picture point under (100, 50) is the same before and after.
  assert.equal((100 - v.x) / v.scale, 100);
  assert.equal(zoomAt({ scale: ZOOM_MAX, x: 0, y: 0, fit: false }, 2, 0, 0).scale, ZOOM_MAX);
});

test("Esc in a pane terminal leaves it, except for a program on the alternate screen", () => {
  const key = (over: Partial<Parameters<typeof leavesTerminal>[0]> = {}) => ({ key: "Escape", shiftKey: false, metaKey: false, ctrlKey: false, altKey: false, isComposing: false, ...over });
  assert.equal(leavesTerminal(key(), "normal"), true);
  assert.equal(leavesTerminal(key(), "alternate"), false, "vim, less and htop get Esc");
  assert.equal(leavesTerminal(key({ shiftKey: true }), "normal"), false, "shift-esc is the zoom");
  assert.equal(leavesTerminal(key({ altKey: true }), "normal"), false);
  assert.equal(leavesTerminal(key({ key: "a" }), "normal"), false);
  assert.equal(leavesTerminal(key({ isComposing: true }), "normal"), false);
});

test("cmd+w is the close key, typed in a terminal too", () => {
  assert.equal(isCloseKey({ key: "w", metaKey: true, shiftKey: false }), true);
  assert.equal(isCloseKey({ key: "W", metaKey: true, shiftKey: false }), true, "caps lock");
  assert.equal(isCloseKey({ key: "w", metaKey: false, shiftKey: false }), false, "the shell gets a plain w");
  assert.equal(isCloseKey({ key: "w", metaKey: true, shiftKey: true }), false);
});

test("two fingers spreading apart zoom about their midpoint; one finger does not", () => {
  const touches: Touches = new Map([[1, { x: 0, y: 0 }]]);
  assert.equal(pinchStep(touches, 1, 0, 0), null);

  touches.set(2, { x: 100, y: 0 });
  assert.deepEqual(pinchStep(touches, 2, 200, 0), { factor: 2, x: 100, y: 0, dx: 50, dy: 0 });
  assert.equal(pinchStep(touches, 3, 0, 0), null);
});

test("SVG files use the image viewer and appear among media links", () => {
  assert.equal(mediaKind("out/diagram.svg"), "image");
  assert.equal(mediaKind("out/diagram.SVG"), "image");
  assert.equal(mediaKind("out/diagram.svg.txt"), null);
  assert.ok(MEDIA_EXTENSIONS.includes("svg"));
});

test("Excel and CSV files use the sheet viewer and appear among media links", () => {
  assert.equal(mediaKind("budget/plan.xlsx"), "sheet");
  assert.equal(mediaKind("budget/PLAN.XLSX"), "sheet");
  assert.equal(mediaKind("budget/plan.xlsx.bak"), null);
  assert.equal(mediaKind("data/metrics.csv"), "sheet");
  assert.equal(mediaKind("data/METRICS.CSV"), "sheet");
  assert.equal(mediaKind("data/export.tsv"), "sheet");
  assert.equal(mediaKind("data/export.tsv.gz"), null);
  assert.ok(MEDIA_EXTENSIONS.includes("xlsx"));
  assert.ok(MEDIA_EXTENSIONS.includes("csv"));
  assert.ok(MEDIA_EXTENSIONS.includes("tsv"));
});

test("folding a dock leaves the layout it came from as it was", () => {
  const folded = withFolded(DEFAULT_LAYOUT, "right", true);
  assert.deepEqual(folded.hidden, { right: true, rightBottom: false, bottom: false });
  assert.deepEqual(DEFAULT_LAYOUT.hidden, { right: false, rightBottom: false, bottom: false });

  const sessionLayout = { ...moveTab(DEFAULT_LAYOUT, "term:shell", "bottom"), right: 420 };
  const windowLayout = { ...DEFAULT_LAYOUT, hidden: { right: true, rightBottom: false, bottom: true } };
  const merged = withWindowFold(sessionLayout, windowLayout);
  assert.equal(merged.right, 420);
  assert.equal(tabDock(merged, "term:shell"), "bottom");
  assert.deepEqual(merged.hidden, { right: true, rightBottom: false, bottom: true });
  assert.deepEqual(sessionLayout.hidden, { right: false, rightBottom: false, bottom: false });
});


test("the right dock starts narrow and respects a saved width when space allows", () => {
  assert.equal(paneSize("right", null, 1172), 340);
  assert.equal(paneSize("right", 540, 1172), 540);
  assert.equal(paneSize("right", 540, 800), 440);
});

test("default pane dock applies to unset and non-custom layouts while preserving explicit overrides", () => {
  assert.equal(readLayout(null, "bottom").dock, "bottom");
  assert.equal(readLayout('{"dock":"right"}', "bottom").dock, "bottom");
  assert.equal(readLayout('{"dock":"bottom"}', "right").dock, "bottom");
  assert.deepEqual(readLayout('{"dock":"bottom","customDock":false}', "right").dock, "right");
  assert.deepEqual(readLayout('{"dock":"right","customDock":true}', "bottom").dock, "right");
  assert.deepEqual(readLayout('{"dock":"bottom","customDock":true}', "right").dock, "bottom");

  const split = { ...moveTab(moveTab(DEFAULT_LAYOUT, "changes", "rightBottom"), "term:a", "bottom"), customDock: true };
  const toBottom = withDefaultDock(split, "bottom");
  assert.equal(toBottom.dock, "bottom");
  assert.equal(toBottom.customDock, false);
  assert.deepEqual(toBottom.tabs, {});

  const toRight = withDefaultDock(split, "right");
  assert.equal(toRight.dock, "right");
  assert.equal(toRight.customDock, false);
  assert.deepEqual(toRight.tabs, { changes: "rightBottom" });
});
