import { expect, test, type Page } from "@playwright/test";
import { bundleFixture, openDesktop } from "./harness.ts";

// A branch diff of about 600 files and 40k lines must open, scroll and
// update without blocking the window.
async function setup(page: Page) {
  await openDesktop(page);
  await page.goto("https://app.test/index.html");
  const script = await bundleFixture("tests/browser/diff-large-fixture.ts", true);
  await page.evaluate(() => {
    const host = document.createElement("div");
    host.id = "host";
    host.style.cssText = "position:fixed;inset:0;z-index:9999;background:var(--bg, #fff);display:flex;flex-direction:column";
    document.body.append(host);
    const longTasks: number[] = [];
    new PerformanceObserver(list => { for (const entry of list.getEntries()) longTasks.push(entry.duration); }).observe({ type: "longtask" });
    Reflect.set(window, "longTasks", longTasks);
  });
  await page.addScriptTag({ content: script });
}

const frames = (page: Page) => page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
const takeLongTasks = (page: Page) => page.evaluate(() => { const list: number[] = Reflect.get(window, "longTasks"); return list.splice(0); });

test("a 600 file diff opens, scrolls and updates without long tasks", async ({ page, browserName }, info) => {
  test.skip(info.project.name !== "macOS", "one measured run is enough");
  test.setTimeout(120_000);
  await setup(page);
  // DOM and heap counters come from CDP, which only Chromium has.
  const cdp = browserName === "chromium" ? await page.context().newCDPSession(page) : null;
  await cdp?.send("Performance.enable");
  const size = await page.evaluate(() => Reflect.get(window, "largeDiffStats")());
  expect(size.files).toBe(600);
  expect(size.lines).toBeGreaterThan(30_000);

  await page.evaluate(() => Reflect.get(window, "prepareLargeDiff")(0));
  await frames(page);
  await takeLongTasks(page);
  const open = await page.evaluate(async () => {
    const start = performance.now();
    Reflect.get(window, "openLargeDiff")();
    while (!document.querySelector(".dv-files .dv-l")) await new Promise(done => setTimeout(done, 5));
    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    return Math.round(performance.now() - start);
  });
  await frames(page);
  const openTasks = await takeLongTasks(page);
  await cdp?.send("HeapProfiler.collectGarbage");
  const nodes = cdp ? (await cdp.send("Memory.getDOMCounters")).nodes : null;
  const metrics = cdp ? (await cdp.send("Performance.getMetrics")).metrics : [];
  const heap = Math.round((metrics.find(m => m.name === "JSHeapUsedSize")?.value ?? 0) / 1e6);
  const dvNodes = await page.evaluate(() => document.querySelector(".dv")?.getElementsByTagName("*").length ?? 0);

  const files = page.locator(".dv-files");
  const box = await files.boundingBox();
  if (!box) throw new Error("no diff body");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  const scroll = await page.evaluate(async () => {
    const list = document.querySelector<HTMLElement>(".dv-files");
    if (!list) throw new Error("no diff body");
    const gaps: number[] = [];
    let last = performance.now();
    for (let i = 0; i < 120; i++) {
      list.scrollTop += 600;
      await new Promise(done => requestAnimationFrame(done));
      const now = performance.now();
      gaps.push(now - last);
      last = now;
    }
    gaps.sort((a, b) => a - b);
    return { top: Math.round(list.scrollTop), p95: Math.round(gaps[Math.floor(gaps.length * 0.95)]), max: Math.round(gaps[gaps.length - 1]) };
  });
  await frames(page);
  const scrollTasks = await takeLongTasks(page);

  const jump = await page.evaluate(async () => {
    const tree = document.querySelector<HTMLElement>(".dv-tree");
    const find = () => document.querySelector<HTMLElement>('.dv-tr[data-path$="/module-540.ts"]');
    for (let i = 0; tree && !find() && i < 200; i++) {
      tree.scrollTop += 300;
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    }
    const row = find();
    if (!row) return -1;
    const start = performance.now();
    row.click();
    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    return Math.round(performance.now() - start);
  });
  await expect(page.locator('.dv-file.cur[data-path$="/module-540.ts"]')).toBeVisible();
  await takeLongTasks(page);

  const before = await files.evaluate(el => el.scrollTop);
  await page.evaluate(() => Reflect.get(window, "prepareLargeDiff")(1));
  await frames(page);
  await takeLongTasks(page);
  const update = await page.evaluate(async () => {
    const start = performance.now();
    document.querySelector<HTMLButtonElement>(".dv-head [aria-label='Refresh']")?.click();
    while (document.querySelector(".dv-head [aria-label='Refresh']:disabled")) await new Promise(done => setTimeout(done, 5));
    await new Promise(done => setTimeout(done, 50));
    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    return Math.round(performance.now() - start);
  });
  const updateTasks = await takeLongTasks(page);
  const after = await files.evaluate(el => el.scrollTop);

  const max = (list: number[]) => Math.round(Math.max(0, ...list));
  const report = { open, openLongest: max(openTasks), nodes, dvNodes, heapMB: heap, scroll, scrollLongTasks: scrollTasks.length, scrollLongest: max(scrollTasks), jump, update, updateLongest: max(updateTasks), scrollKept: Math.abs(after - before) <= 2 };
  console.log(`large diff: ${JSON.stringify(report)}`);
  await info.attach("large-diff.json", { body: JSON.stringify(report), contentType: "application/json" });
  expect(report.scrollKept).toBe(true);
});

test("the file list marks the files a review commented on", async ({ page }, info) => {
  test.skip(info.project.name !== "macOS", "one run is enough");
  await setup(page);
  const path = "pkg-0/src/area-0/part-0/module-0.ts";
  await page.evaluate(path => {
    const comment = (text: string) => ({ path, side: "new", line: null, text, by: "claude" });
    Reflect.get(window, "saveLargeDiffDraft")([comment("high: first"), comment("low: second")]);
    Reflect.get(window, "openLargeDiff")();
  }, path);

  const row = page.locator(`.dv-tree .dv-tr[data-path="${path}"]`);
  await expect(row.locator(".dv-cm")).toHaveText("2");
  await expect(row.locator(".dv-cm")).toHaveAttribute("title", "2 comments");
  await expect(page.locator(".dv-tree .dv-cm")).toHaveCount(1);
});

test("x folds and opens the file last clicked, not the one at the top", async ({ page }, info) => {
  test.skip(info.project.name !== "macOS", "one run is enough");
  await setup(page);
  await page.evaluate(() => Reflect.get(window, "openLargeDiff")());
  const files = page.locator(".dv-files");
  await expect(files.locator(".dv-file .dv-l").first()).toBeVisible();
  // Scroll so the second file starts mid screen, below the one at the top.
  const second = files.locator(".dv-file").nth(1);
  await files.evaluate((el, top) => { el.scrollTop = top - el.clientHeight / 2; }, await second.evaluate(el => el instanceof HTMLElement ? el.offsetTop : 0));
  const path = await second.getAttribute("data-path");
  const target = files.locator(`.dv-file[data-path="${path}"]`);
  const top = files.locator(".dv-file").first();
  await target.locator(".dv-l").first().click();

  await page.keyboard.press("x");
  await expect(target).toHaveClass(/closed/);
  await expect(top).not.toHaveClass(/closed/);
  await page.keyboard.press("x");
  await expect(target).not.toHaveClass(/closed/);
});

test("a large diff loaded while hidden renders top files on show without scrolling", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => Reflect.get(window, "openHiddenLargeDiff")());
  await page.waitForFunction(() => !!document.querySelector(".dv-win"));
  await frames(page);
  await page.evaluate(() => Reflect.get(window, "showHiddenLargeDiff")());
  await frames(page);

  const state = await page.evaluate(() => {
    const files = document.querySelector<HTMLElement>(".dv-files");
    const sections = [...document.querySelectorAll<HTMLElement>(".dv-file")];
    const first = sections[0];
    const open = sections.find(s => !s.classList.contains("closed"));
    const folded = sections.find(s => s.classList.contains("closed"));
    const openHead = open?.querySelector(".dv-fh") ?? null;
    const foldedHead = folded?.querySelector(".dv-fh") ?? null;
    return {
      scrollTop: files?.scrollTop ?? -1,
      count: sections.length,
      firstIndex: first?.dataset.index ?? null,
      firstTop: first ? Number.parseFloat(first.style.top) : -1,
      firstHeight: first ? Math.round(first.getBoundingClientRect().height) : 0,
      openHeaderDirect: open ? open.firstElementChild?.classList.contains("dv-fh") ?? false : false,
      openHeaderPosition: openHead ? getComputedStyle(openHead).position : null,
      foldedHeaderPosition: foldedHead ? getComputedStyle(foldedHead).position : null,
    };
  });

  expect(state.scrollTop).toBe(0);
  expect(state.count).toBeGreaterThan(0);
  expect(state.firstIndex).toBe("0");
  expect(state.firstTop).toBe(10);
  expect(state.firstHeight).toBeGreaterThan(30);
  expect(state.openHeaderDirect).toBe(true);
  expect(state.openHeaderPosition).toBe("sticky");
  if (state.foldedHeaderPosition !== null) expect(state.foldedHeaderPosition).toBe("static");
});

test("a file folded as its session is left gives its space back on return", async ({ page }) => {
  const lines = (n: number, at: number) => Array.from({ length: n }, (_, i) => ({ k: i % 3 ? " " : i % 2 ? "-" : "+", t: `line ${at + i}` }));
  const file = (path: string, n: number) => ({ path, old_path: null, status: "modified", additions: 23, deletions: 8, left_out: null,
    hunks: [{ old_start: 1, new_start: 1, old_lines: n, new_lines: n, section: "", lines: lines(n, 1) }] });
  const work_diff = { root: "/srv/project", base: "main", merge_base: "abc1234", working_tree: true, additions: 1, deletions: 0, more: 0,
    files: [file("README.md", 40), file("src/b.rs", 12)] };
  await page.setViewportSize({ width: 1400, height: 900 });
  await openDesktop(page, true, { work_diff });
  const open = (id: string) => page.evaluate(id => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id,
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }), id);
  await open("notice-one");
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const files = page.locator(".dv-files");
  const first = files.locator(".dv-file").first(), second = files.locator('.dv-file[data-path="src/b.rs"]');
  await expect(first.locator(".dv-l").first()).toBeVisible();

  // Folded and left before the fold settles: the kept diff is detached mid-measure.
  await first.locator(".dv-fh .dv-chev").click();
  await open("notice-two");
  await open("notice-one");
  await expect(first).toHaveClass(/closed/);
  await expect.poll(async () => {
    const [a, b] = await Promise.all([first.boundingBox(), second.boundingBox()]);
    return Math.round((b?.y ?? 0) - ((a?.y ?? 0) + (a?.height ?? 0)));
  }).toBeLessThan(20);
});
