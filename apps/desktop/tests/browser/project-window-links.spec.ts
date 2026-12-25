import { expect, test, type Page, type Locator } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const opened = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "center_open_window").map(call => call.args.alone));

async function gestures(page: Page, link: Locator) {
  const before = (await opened(page)).length;
  await link.click({ modifiers: ["Meta"] });
  await expect.poll(() => opened(page)).toHaveLength(before + 1);
  await expect(link).toBeVisible();
  await link.click({ button: "middle" });
  await expect.poll(() => opened(page)).toHaveLength(before + 2);
  await expect(link).toBeVisible();
  expect((await opened(page)).slice(before)).toEqual([{ kind: "project", project: projectName }, { kind: "project", project: projectName }]);
}

for (const active of [false, true]) {
  test(`machine ${active ? "active" : "folded"} project links open separate windows and keep Home`, async ({ page }) => {
    const machine = { id: "build-box", name: "Build box", online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null };
    const sync = { project: projectName, machine_id: machine.id, status: active ? "failed" : "in_sync", files: 10, pending: 0, error: null };
    await openDesktop(page, false, { project_sync: [sync] });
    await page.evaluate(machine => {
      // Keep the fixture's project and sessions while adding a connected machine.
      window.__navigation.respond("center_home", { machines: [machine], projects: [{ name: "example/widget", url: "", machine_id: machine.id, machine_name: machine.name, folder: "/srv/project", cloned: true }], running: [], needs_you: [] });
      window.__navigation.notify("home");
    }, machine);
    await page.getByRole("tab", { name: "Machines", exact: true }).click();
    const card = page.locator("#m-build-box");
    if (!active) await card.getByRole("button", { name: /1 project here/ }).click();
    const link = card.getByRole("button", { name: /example\/widget/ });
    await gestures(page, link);
    await link.click({ button: "right" });
    await expect(page.getByRole("menuitem", { name: "Open in New Window" })).toBeVisible();
    await page.getByRole("menuitem", { name: "Open in New Window" }).click();
    await expect.poll(() => opened(page)).toHaveLength(3);
    await expect(link).toBeVisible();
    await link.click();
    await expect(page.locator(".pj-strip")).toBeVisible();
  });
}

test("session breadcrumbs keep their current page", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await gestures(page, page.locator("#agproj"));
});

test("palette project results open a separate window and close search", async ({ page }) => {
  const index = { actions: [], settings: [], code: [], projects: [{ kind: "project", id: projectName, title: "Widget", detail: "Project", keys: ["widget"] }], sessions: [], machines: [] };
  await openDesktop(page, false, { center_palette_index: index, center_find_prompts: [] });
  for (const middle of [false, true]) {
    await page.getByRole("button", { name: /^Search/ }).click();
    await page.getByRole("combobox").fill("Widget");
    await page.getByRole("option", { name: /Widget/ }).click(middle ? { button: "middle" } : { modifiers: ["Meta"] });
    await expect(page.getByRole("dialog", { name: "Search" })).toHaveCount(0);
  }
  expect(await opened(page)).toEqual([{ kind: "project", project: projectName }, { kind: "project", project: projectName }]);
  await expect(page.getByRole("tab", { name: "Board", exact: true })).toBeVisible();
});


test("draft project breadcrumbs support window gestures", { tag: "@windows" }, async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await expect(page.locator(".pj-strip")).toBeVisible();
  await page.keyboard.press(test.info().project.name === "Windows" ? "Control+n" : "Meta+n");
  await gestures(page, page.locator("#agproj"));
});

test("Git Open project buttons keep the repository list in place", async ({ page }) => {
  const item = { host: "example.test", repo: projectName, number: 1, title: "Example change", kind: "issue", url: "https://example.test/example/widget/issues/1", updated_at: 1, authored: false, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [] };
  await openDesktop(page, false, { git_items: { hosts: [{ error: null }], items: [item] } });
  await page.getByRole("tab", { name: /^Issues/ }).click();
  await page.locator("#sec-issues .pj-active h4").hover();
  await gestures(page, page.getByRole("button", { name: `Open ${projectName}`, exact: true }));
});

test("project notifications open windows without dismissing the row", async ({ page }) => {
  const note = { id: "build:1", at: 1, kind: "run", title: "Build passed", text: "", source: "build-box", read: false, done: false, target: { projects: { kind: "project", project: projectName } } };
  await openDesktop(page, false, { notes_list: [note] });
  await page.getByRole("button", { name: /Notifications/ }).click();
  await gestures(page, page.locator('.nt-row[data-id="build:1"]'));
  await page.locator(".nt-row").getByRole("button", { name: "Dismiss", exact: true }).click({ modifiers: ["Meta"] });
  await expect(page.locator(".nt-row")).toHaveCount(0);
  expect(await opened(page)).toHaveLength(2);
});

test("the project window back button reuses the project window", async ({ page }) => {
  // Too narrow for the project's sessions, which go back to the project with its name.
  await page.setViewportSize({ width: 640, height: 800 });
  await openDesktop(page, false, { center_window_alone: { kind: "project", project: projectName } });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await gestures(page, page.locator("#pw-back"));
});


test("conflict cards and their Resolve buttons support window gestures", async ({ page }) => {
  const machine = { machine_id: "build-box", machine_name: "Build box", folder: "/srv/project", status: "in_sync", files: 18, bytes: 0, pending: 0, conflicts: ["notes (conflict 12345678).txt"], error: null, hint: null, paused: false, progress: null, waiting: [], can_resolve: true, can_start_over: false, git_only: false };
  await openDesktop(page, false, { project_sync: [{ project: projectName, machine_id: machine.machine_id, status: "in_sync", files: 18, pending: 0, error: null }], project_sync_detail: { project: projectName, pinned: false, paused: false, machines: [machine] } });
  // A row of Home's queue, then a card on the project's board.
  const card = page.locator(":is(#sec-needs .cc-row, .bd-card):visible").filter({ hasText: machine.conflicts[0] });
  await gestures(page, card);
  await gestures(page, card.getByRole("button", { name: "Resolve", exact: true }));
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await gestures(page, card);
  await gestures(page, card.getByRole("button", { name: "Resolve", exact: true }));
});

test("a restored project window returns to its conversation and divider size", async ({ page, context }) => {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const label = "project-sample";
  await openDesktop(page, false, { center_window_alone: { kind: "project", project: projectName } }, label);
  await expect(page.locator("body")).toHaveClass(/\bpw\b/);
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  const divider = page.locator("#agdiv-right");
  await expect(divider).toBeVisible();
  await divider.press("ArrowLeft");
  const width = await page.locator("#agpane-right").evaluate(el => el.getBoundingClientRect().width);

  const other = await context.newPage();
  await other.setViewportSize({ width: 1600, height: 1000 });
  await openDesktop(other, false, { center_window_alone: { kind: "project", project: projectName } }, "project-other");
  await other.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  const seeded = await other.evaluate(() => window.__navigation.storage()["beep.mediaPane.window"]);
  await other.locator("#agdiv-right").press("ArrowRight");
  expect(await other.evaluate(() => window.__navigation.storage()["beep.mediaPane.window"])).toBe(seeded);
  await page.addInitScript(() => { window.__BEEP_RESTORING_WINDOW__ = true; });
  await page.reload();
  await expect(divider).toBeVisible();
  await expect.poll(() => page.locator("#agpane-right").evaluate(el => el.getBoundingClientRect().width)).toBe(width);
  await expect(page.locator("#rail .pj-li[aria-current=true]")).toContainText("First notification");
});

test("each window remembers whether its tabs were collapsed or expanded", async ({ page, context }) => {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const label = "project-sample";
  const agent_tree = { folders: [{ path: "", entries: [{ name: "sample.ts", folder: false, size: 10, ignored: false, change: null }], more: 0 }], truncated: false };
  await openDesktop(page, false, { center_window_alone: { kind: "project", project: projectName }, agent_tree }, label);
  const openIn = (target: Page, id: string) => target.evaluate(id => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id,
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }), id);
  await openIn(page, "notice-one");
  await page.locator('[data-fpath="sample.ts"]').click();
  await expect(page.locator("#agpane-right").getByRole("tab", { name: /^sample.ts Close/ })).toBeVisible();
  await page.locator("#agpane-right").getByRole("button", { name: "Hide the pane", exact: true }).click();
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right")).toBeVisible();

  // Another window viewing the same session keeps its own expanded state.
  const other = await context.newPage();
  await other.setViewportSize({ width: 1600, height: 1000 });
  await openDesktop(other, false, { center_window_alone: { kind: "project", project: projectName }, agent_tree }, "project-other");
  await openIn(other, "notice-one");
  await expect(other.locator("#agpane-right")).toBeVisible();
  await expect(other.locator("#agpstrip-right")).toBeHidden();

  // Switching sessions and reloading the project window keeps its tabs collapsed, even with a saved file tab.
  await openIn(page, "notice-two");
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right")).toBeVisible();
  await openIn(page, "notice-one");
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right").getByRole("tab", { name: /^sample.ts Close/ })).toBeVisible();

  await page.addInitScript(() => { window.__BEEP_RESTORING_WINDOW__ = true; });
  await page.reload();
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right").getByRole("tab", { name: /^sample.ts Close/ })).toBeVisible();
  await expect(other.locator("#agpane-right")).toBeVisible();
});

test("items whose project already has a window open show an open-window icon and hand off", async ({ page, context }) => {
  const otherProject = "other/repo";
  const projects = [
    { display_name: null, name: projectName, url: "https://example.test/example/widget", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true },
    { display_name: null, name: otherProject, url: "https://example.test/other/repo", machine_id: "build-box", machine_name: "build-box", folder: "/srv/other", cloned: true },
  ];
  const running = [
    { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "s-widget", agent: "codex", title: "Widget session", cwd: "/srv/project", status: "working", doing: "Building", started_at: 2, last_activity: 2, external: false, question: null },
    { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "s-other", agent: "codex", title: "Other session", cwd: "/srv/other", status: "working", doing: "Testing", started_at: 1, last_activity: 1, external: false, question: null },
  ];
  const note = { id: "build:1", at: 1, kind: "run", title: "Build passed", text: "", source: "build-box", read: false, done: false, target: { projects: { project: projectName } } };
  const palette = {
    actions: [], settings: [], code: [], machines: [],
    projects: [
      { kind: "project", id: projectName, title: "example/widget", detail: "build-box", keys: ["widget"] },
      { kind: "project", id: otherProject, title: "other/repo", detail: "build-box", keys: ["other"] },
    ],
    sessions: [
      { kind: "agent_session", id: "build-box s-widget", title: "Widget session", detail: projectName, keys: ["widget session"], project: projectName, session: running[0] },
    ],
  };

  await openDesktop(page, false, {
    center_home: { machines: [], projects, running, needs_you: [] },
    center_open_windows: [{ kind: "project", project: projectName }],
    center_open_other: true,
    notes_list: [note],
    center_palette_index: palette,
    center_find_prompts: [],
  });

  // Sidebar marks only the project whose detached window is open.
  await expect(page.locator("#side .cc-chat").filter({ hasText: "widget" }).locator(".cc-win-ic")).toBeVisible();
  await expect(page.locator("#side .cc-chat").filter({ hasText: "repo" }).locator(".cc-win-ic")).toHaveCount(0);

  // Home board marks the session in example/widget, not the one in other/repo.
  await expect(page.locator(".bd-card").filter({ hasText: "Widget session" }).locator(".cc-win-ic")).toBeVisible();
  await expect(page.locator(".bd-card").filter({ hasText: "Other session" }).locator(".cc-win-ic")).toHaveCount(0);

  // Notifications and search palette mark items belonging to example/widget.
  await page.getByRole("button", { name: /Notifications/ }).click();
  await expect(page.locator('.nt-row[data-id="build:1"] .cc-win-ic')).toBeVisible();
  await page.keyboard.press("Escape");

  await page.getByRole("button", { name: /^Search/ }).click();
  await page.getByRole("combobox").fill("widget");
  await expect(page.getByRole("option", { name: /^example\/widget/ }).locator(".cc-win-ic")).toBeVisible();
  await expect(page.getByRole("option", { name: /^Widget session/ }).locator(".cc-win-ic")).toBeVisible();
  await page.keyboard.press("Escape");

  // Projects overview marks the active project group, its session row, and its overview card, and hands off card clicks.
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const activeWidget = page.locator(".pj-active").filter({ hasText: projectName });
  const activeOther = page.locator(".pj-active").filter({ hasText: otherProject });
  await expect(activeWidget.locator(".pj-visit .cc-win-ic")).toBeVisible();
  await expect(activeWidget.locator(".cc-line .cc-win-ic")).toBeVisible();
  await expect(activeOther.locator(".cc-win-ic")).toHaveCount(0);

  const widgetCard = page.locator('.pj-card[title="example/widget"]');
  const otherCard = page.locator('.pj-card[title="other/repo"]');
  await expect(widgetCard.locator(".cc-win-ic")).toBeVisible();
  await expect(otherCard.locator(".cc-win-ic")).toHaveCount(0);

  await widgetCard.click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "center_open_other").at(-1)?.args.project)).toBe(projectName);
  await expect(page.locator(".pj-strip")).toHaveCount(0);

  // Closing the detached window clears every icon immediately.
  await page.evaluate(() => window.__navigation.emit("center-windows", []));
  await expect(page.locator(".cc-win-ic")).toHaveCount(0);

  // Inside the detached window itself, its own items are not marked as opening elsewhere.
  const detached = await context.newPage();
  await openDesktop(detached, false, {
    center_home: { machines: [], projects, running, needs_you: [] },
    center_window_alone: { kind: "project", project: projectName },
    center_open_windows: [{ kind: "project", project: projectName }],
  }, "project-sample");
  await expect(detached.locator("body")).toHaveClass(/\bpw\b/);
  await expect(detached.locator(".cc-win-ic")).toHaveCount(0);
});

test("Cmd+Shift+N detaches the current project conversation and opens it directly in the project window", { tag: "@windows" }, async ({ page, context }, info) => {
  const session = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false };
  const mod = info.project.name === "Windows" ? "Control" : "Meta";

  await openDesktop(page);
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await expect(page.locator("#agmsg")).toBeVisible();

  await page.keyboard.press(`${mod}+Shift+n`);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "center_open_window").at(-1)?.args)).toMatchObject({
    alone: { kind: "project", project: projectName },
    target: { agent: { machine_id: "build-box", id: "notice-one", cwd: "/srv/project" } },
  });
  // The main window keeps its current conversation open.
  await expect(page.locator("#agmsg")).toBeVisible();

  // Right-clicking the conversation in the sidebar also offers Open in New Window.
  const before = (await opened(page)).length;
  await page.locator("#side .cc-conv").first().click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Open in New Window" })).toBeVisible();
  await page.getByRole("menuitem", { name: "Open in New Window" }).click();
  await expect.poll(() => opened(page)).toHaveLength(before + 1);

  // Opening the detached project window with that pending agent opens directly on the conversation.
  const detached = await context.newPage();
  await openDesktop(detached, false, {
    center_window_alone: { kind: "project", project: projectName },
    center_pending: { agent: session },
  }, "project-detached-session");
  await expect(detached.locator("body")).toHaveClass(/\bpw\b/);
  await expect(detached.locator("#agmsg")).toBeVisible();
  await expect(detached.locator("#rail")).toBeVisible();

  // Inside the detached window, Cmd+Shift+N neither opens another window nor opens a new chat draft.
  await detached.keyboard.press(`${mod}+Shift+n`);
  await expect(detached.locator("#agmsg")).toBeVisible();
  expect(await detached.evaluate(() => window.__navigation.calls().filter(c => c.command === "center_open_window").length)).toBe(0);
});
