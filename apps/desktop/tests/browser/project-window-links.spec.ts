import { expect, test, type Page, type Locator } from "@playwright/test";
import { openDesktop, projectName, showSide } from "./harness.ts";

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

test("machine project links open separate windows and keep Home", async ({ page }) => {
  const machine = { id: "build-box", name: "Build box", online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null };
  const sync = { project: projectName, machine_id: machine.id, status: "failed", files: 10, pending: 0, error: null };
  await openDesktop(page, false, { project_sync: [sync] });
  await page.evaluate(machine => {
    // Keep the fixture's project and sessions while adding a connected machine.
    window.__navigation.respond("center_home", { machines: [machine], projects: [{ name: "example/widget", url: "", machine_id: machine.id, machine_name: machine.name, folder: "/srv/project", cloned: true }], running: [], needs_you: [] });
    window.__navigation.notify("home");
  }, machine);
  await page.getByRole("tab", { name: "Machines", exact: true }).click();
  const card = page.locator("#m-build-box");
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

  // The Projects page marks the project's card, and hands off a click on its name.
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const rows = page.locator(".pj-box"), widgetRow = rows.filter({ hasText: projectName });
  await expect(widgetRow.locator(".cc-win-ic")).toBeVisible();
  await expect(rows.filter({ hasText: otherProject }).locator(".cc-win-ic")).toHaveCount(0);

  await widgetRow.locator(".open").click();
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

  // Right-clicking the conversation in the left column also offers Open in New Window.
  const before = (await opened(page)).length;
  await showSide(page);
  await page.locator("#rail .pj-li").first().click({ button: "right" });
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
