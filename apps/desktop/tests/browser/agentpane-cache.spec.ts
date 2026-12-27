import { expect, test, type Page } from "@playwright/test";
import { followsTopic, openDesktop } from "./harness.ts";

const listing = (names: string[]) => ({ folders: [{ path: "", entries: names.map(name => ({ name, folder: false, size: 1, ignored: false, change: null })), more: 0 }], truncated: false });
const session = (id: string) => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id, cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false });
/// The `files` topic of the sessions' folder.
const FOLDER = "files.%2Fsrv%2Fproject";

/// Past the spacing of the diff's reads (`SLOW_MS`), so a read a change asked for has been made.
const AT_MOST = 2_500;

const reads = (page: Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).length, command);
/// The diff's reads after a moment more, so a spaced read is waited for no longer than it takes.
async function readsAsTimeRuns(page: Page) {
  await page.clock.runFor(100);
  return reads(page, "work_diff");
}
const open = (page: Page, id: string) => page.evaluate(value => window.__navigation.open({ agent: value }), session(id));

test("a files event reads the shown diff once and the tree once it shows", async ({ page }) => {
  await page.clock.install();
  await openDesktop(page, true, { agent_tree: listing(["a.txt"]) });
  await open(page, "notice-one");
  const files = page.getByRole("tab", { name: "Files", exact: true }), changes = page.getByRole("tab", { name: "Changes", exact: true });
  await expect(page.locator('[data-fpath="a.txt"]')).toBeVisible();
  await changes.click();
  await expect(page.locator('.dv-file[data-path="sample.ts"]')).toBeVisible();
  await followsTopic(page, FOLDER);
  const diffs = await reads(page, "work_diff"), trees = await reads(page, "agent_tree");

  await page.evaluate(topic => window.__navigation.publish(topic, 100), FOLDER);
  await expect.poll(() => reads(page, "work_diff"), { timeout: 1000 }).toBe(diffs + 1);
  // The same revision again, as a new subscription is primed with it, is no change.
  await page.evaluate(topic => window.__navigation.publish(topic, 100), FOLDER);
  await page.clock.runFor(AT_MOST);
  expect(await reads(page, "work_diff")).toBe(diffs + 1);
  expect(await reads(page, "agent_tree")).toBe(trees);

  // Git files the diff never reads change nothing in it; a file of the checkout does.
  await page.evaluate(topic => window.__navigation.publish(topic, 101, { Sessions: { Tree: { changed: [".git/FETCH_HEAD"] } } }), FOLDER);
  await page.clock.runFor(AT_MOST);
  expect(await reads(page, "work_diff")).toBe(diffs + 1);
  // Nor does a write Git ignores.
  await page.evaluate(topic => window.__navigation.publish(topic, 101.5, { Sessions: { Tree: { changed: ["build.log"], ignored: ["build.log"] } } }), FOLDER);
  await page.clock.runFor(AT_MOST);
  expect(await reads(page, "work_diff")).toBe(diffs + 1);
  await page.evaluate(topic => window.__navigation.publish(topic, 102, { Sessions: { Tree: { changed: ["sample.ts"] } } }), FOLDER);
  await expect.poll(() => readsAsTimeRuns(page), { intervals: [10] }).toBe(diffs + 2);

  // A burst of writes soon after is one read, and Refresh stays lit while it runs.
  await page.evaluate(() => window.__navigation.hold("work_diff"));
  for (const revision of [103, 104, 105]) await page.evaluate(([topic, at]) => window.__navigation.publish(topic, at), [FOLDER, revision] as const);
  await expect.poll(() => readsAsTimeRuns(page), { intervals: [10] }).toBe(diffs + 3);
  await expect(page.getByRole("button", { name: "Refresh" })).toBeEnabled();
  await page.evaluate(() => window.__navigation.release("work_diff"));
  await page.clock.runFor(AT_MOST);
  expect(await reads(page, "work_diff")).toBe(diffs + 3);

  // Refresh dims only for the read it asked for.
  const refresh = page.getByRole("button", { name: "Refresh" });
  await page.evaluate(() => window.__navigation.hold("work_diff"));
  await refresh.click();
  await expect(refresh).toBeDisabled();
  await page.evaluate(() => window.__navigation.release("work_diff"));
  await expect(refresh).toBeEnabled();

  const folder = { name: "src", folder: true, size: 0, ignored: false, change: null };
  const changed = listing(["a.txt", "new.txt"]);
  changed.folders[0].entries.push(folder);
  await page.evaluate(value => window.__navigation.respond("agent_tree", value), changed);
  await files.click();
  await expect(page.locator('[data-fpath="new.txt"]')).toBeVisible();
  expect(await reads(page, "agent_tree")).toBe(trees + 1);
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree").at(-1)?.args.fresh)).toBe(true);

  // Only that read went past the native cache: opening a folder uses it again.
  await page.locator('[data-fpath="src"]').click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree").at(-1)?.args)).toMatchObject({ path: "src", fresh: false });
  await changes.click();
  expect(await reads(page, "work_diff")).toBe(diffs + 4);
});
