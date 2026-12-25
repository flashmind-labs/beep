import { expect, test } from "@playwright/test";
import type { CenterTarget } from "../../src/stores/project/projectwindow.ts";
import { openDesktop, projectName } from "./harness.ts";

const note = (id: string, at: number) => ({ id, at, kind: "finished", title: id, text: "", source: "build-box", read: false, done: false, target: null });
test("notification keyboard focus survives updates and dismissals", { tag: "@windows" }, async ({ page }) => {
  const notes = [note("first", 3), note("second", 2), note("third", 1)];
  await openDesktop(page, false, { notes_list: notes });
  await page.getByRole("button", { name: "Search", exact: true }).focus();
  const shortcut = test.info().project.name === "macOS" ? "Meta+b" : "Control+b";
  await page.keyboard.press(shortcut);
  const second = page.locator('.nt-row[data-id="second"]');
  await expect(page.locator('.nt-row[data-id="first"]')).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(second).toBeFocused();
  await second.evaluate(el => Reflect.set(window, "noticeRow", el));
  await page.evaluate(value => window.__navigation.emit("notes", value), [note("new", 4), ...notes]);
  await expect(second).toBeFocused();
  expect(await second.evaluate(el => el === Reflect.get(window, "noticeRow"))).toBe(true);
  await page.keyboard.press("ArrowDown");
  await page.locator('.nt-row[data-id="third"]').getByRole("button", { name: "Dismiss" }).click();
  await expect(second.getByRole("button", { name: "Dismiss" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator(".nt-pop")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Search", exact: true })).toBeFocused();
});

test("x dismisses the focused notification and focuses the next", async ({ page }) => {
  await openDesktop(page, false, { notes_list: [note("first", 2), note("second", 1)] });
  await page.keyboard.press(test.info().project.name === "macOS" ? "Meta+b" : "Control+b");
  await expect(page.locator('.nt-row[data-id="first"]')).toBeFocused();
  await page.keyboard.press("x");
  await expect(page.locator('.nt-row[data-id="first"]')).toHaveCount(0);
  await expect(page.locator('.nt-row[data-id="second"]')).toBeFocused();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "notes_dismiss").map(call => call.args))).toEqual([{ ids: ["first"] }]);
});

test("opening a build dismisses its notification and keeps the others", async ({ page }) => {
  const target = { projects: { project: "example/widget", run: { id: 7, host: "example.test" } } };
  const build = { ...note("build:7", 2), kind: "run", title: "Build passed", target };
  await openDesktop(page, false, { notes_list: [build, note("other", 1)] });
  await page.getByRole("button", { name: /Notifications/ }).click();
  await page.locator('.nt-row[data-id="build:7"]').press("Enter");
  await expect(page.locator(".nt-pop")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "notes_dismiss").map(call => call.args))).toEqual([{ ids: ["build:7"] }]);
  await page.getByRole("button", { name: /Notifications/ }).click();
  await expect(page.getByText("Build passed")).toHaveCount(0);
  await expect(page.locator('.nt-row[data-id="other"]')).toBeVisible();
});

test("an empty open pane focuses notifications that arrive later", { tag: "@windows" }, async ({ page }) => {
  await openDesktop(page, false, { notes_list: [] });
  const shortcut = test.info().project.name === "macOS" ? "Meta+b" : "Control+b";
  await page.keyboard.press(shortcut);
  await expect(page.locator(".nt-pop")).toBeFocused();
  await page.evaluate(value => window.__navigation.emit("notes", value), [note("first", 1)]);
  await expect(page.locator('.nt-row[data-id="first"]')).toBeFocused();
});

test("approval buttons submit once and can retry an error", async ({ page }) => {
  const approval = { ...note("approval", 1), kind: "asks", title: "Permission required", allow_deny: true };
  await openDesktop(page, false, { notes_list: [approval] });
  await page.getByRole("button", { name: /Notifications/ }).click();
  const row = page.locator('.nt-row[data-id="approval"]');
  await page.evaluate(() => window.__navigation.rejectOnce("notes_answer"));
  await row.getByRole("button", { name: "Allow" }).click();
  await expect(row.locator(".nt-err")).toContainText("Requested test failure");
  await page.evaluate(() => window.__navigation.hold("notes_answer"));
  await row.getByRole("button", { name: "Deny" }).click();
  await expect(row.getByRole("button", { name: "Allow" })).toBeDisabled();
  await expect(row.getByRole("button", { name: "Deny" })).toBeDisabled();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "notes_answer").map(call => call.args))).toEqual([{ id: "approval", allow: true }, { id: "approval", allow: false }]);
  await page.evaluate(() => window.__navigation.release("notes_answer"));
});

test("project notifications hand off to an open project window and keep the current page", async ({ page, context }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  const agentTarget = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: null, cwd: "", status: "idle", doing: null, started_at: 0, last_activity: 0, external: false };
  const sessionNote = { ...note("agent:1", 3), kind: "finished", title: `${projectName}: First notification`, target: { agent: agentTarget } };
  const conflictNote = { ...note(`conflict:${projectName}:build-box`, 2), kind: "conflict", title: `Sync conflict in ${projectName}` };
  const buildNote = { ...note("build:7", 1), kind: "run", title: "Build failed on main", target: { projects: { project: projectName, run: { id: 7, host: "example.test" } } } };

  await openDesktop(page, false, { notes_list: [sessionNote, conflictNote, buildNote], center_open_other: true });
  const other = await context.newPage();
  await other.setViewportSize({ width: 1400, height: 900 });
  await openDesktop(other, false, { center_window_alone: { kind: "project", project: projectName } }, "project-sample");

  const handoffTarget = (page_: typeof page) => page_.evaluate((): { project: string | null; target: CenterTarget } | null => {
    const args = window.__navigation.calls().filter(c => c.command === "center_open_other").at(-1)?.args;
    if (!args || (args.project !== null && typeof args.project !== "string") || !args.target) return null;
    if (typeof args.target === "object" && ("agent" in args.target || "projects" in args.target)) {
      return { project: args.project, target: args.target as CenterTarget };
    }
    return null;
  });

  // Agent notification opens the session in the project window without navigating the main window.
  await page.getByRole("button", { name: /Notifications/ }).click();
  await page.locator('.nt-row[data-id="agent:1"]').click();
  await expect(page.locator(".nt-pop")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "center_open_other").length)).toBe(1);
  const firstHandoff = await handoffTarget(page);
  expect(firstHandoff?.project).toBe(projectName);
  await expect(page.locator("#title")).toHaveText("All work");
  if (!firstHandoff) throw new Error("missing session handoff");
  await other.evaluate(target => window.__navigation.open(target), firstHandoff.target);
  await expect(other.locator("#rail .pj-li[aria-current=true]")).toContainText("First notification");
  expect(await other.evaluate(() => window.__navigation.calls().filter(c => c.command === "center_open"))).toEqual([]);

  // Sync conflict notification opens Machines in the project window.
  await page.getByRole("button", { name: /Notifications/ }).click();
  await page.locator(`.nt-row[data-id="conflict:${projectName}:build-box"]`).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "center_open_other").length)).toBe(2);
  const conflictHandoff = await handoffTarget(page);
  expect(conflictHandoff).toEqual({ project: projectName, target: { projects: { project: projectName, tile: "machines" } } });
  await expect(page.locator("#title")).toHaveText("All work");
  if (!conflictHandoff) throw new Error("missing conflict handoff");
  await other.evaluate(target => window.__navigation.open(target), conflictHandoff.target);
  await expect(other.getByRole("article", { name: "build-box", exact: true })).toBeVisible();

  // Build notification dismisses the row and opens Actions in the project window.
  await page.getByRole("button", { name: /Notifications/ }).click();
  await page.locator('.nt-row[data-id="build:7"]').click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "center_open_other").length)).toBe(3);
  const buildHandoff = await handoffTarget(page);
  expect(buildHandoff).toEqual({ project: projectName, target: { projects: { project: projectName, run: { id: 7, host: "example.test" } } } });
  await expect(page.locator("#title")).toHaveText("All work");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "notes_dismiss").map(c => c.args))).toEqual([{ ids: ["build:7"] }]);
});
