import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const project = (name: string, folder: string) => ({ display_name: null, name, url: `https://example.test/${name}`, machine_id: "build-box", machine_name: "build-box", folder, cloned: true });
const chat = (id: string, title: string, status: string, cwd = "/srv/project") => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title, cwd, status, doing: null, started_at: 1, last_activity: 1, external: false, question: null });
const home = (projects: unknown[], running: unknown[] = []) => ({ machines: [], projects, running, needs_you: [] });
const hosts = [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }];

const answerHome = (page: Page, view: unknown) => page.evaluate(answer => { window.__navigation.respond("center_home", answer); window.__navigation.notify("home"); }, view);
const closes = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer").map(call => [call.args.session, call.args.steer]));

test("the window opens on a new conversation with the task field focused", async ({ page }) => {
  await openDesktop(page, false, { center_pending: null, agent_hosts: hosts });
  await expect(page.locator("#agdraft .agc-intro")).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Task for a coding agent" })).toBeFocused();
  await expect(page.locator("#side").getByRole("button", { name: "New conversation", exact: true })).toHaveAttribute("aria-current", "true");
});

test("with no projects the window opens on the board", async ({ page }) => {
  await openDesktop(page, false, { center_pending: null, center_home: home([]) });
  await expect(page.locator("#title")).toHaveText("Board");
  await expect(page.locator("#agdraft")).toBeHidden();
});

test("picking another project in the heading keeps the typed task", async ({ page }) => {
  await openDesktop(page, false, { center_pending: null, agent_hosts: hosts, center_home: home([project(projectName, "/srv/project"), project("team/other", "/srv/other")]) });
  const input = page.getByRole("textbox", { name: "Task for a coding agent" }), heading = page.locator(".agc-project");
  await expect(heading).toHaveAttribute("title", projectName);
  await input.fill("Fix the login");
  await heading.click();
  await page.getByRole("menuitem", { name: "team/other" }).click();
  await expect(heading).toHaveAttribute("title", "team/other");
  await expect(input).toHaveValue("Fix the login");
});

test("with many projects the heading offers the last used, and all of them behind a search", async ({ page }) => {
  const many = Array.from({ length: 40 }, (_, i) => project(`team/p${i}`, `/srv/p${i}`));
  await openDesktop(page, false, { center_pending: null, agent_hosts: hosts, center_home: home(many) });
  await page.locator(".agc-project").click();
  await expect(page.getByRole("menuitem")).toHaveCount(7);
  await page.getByRole("menuitem", { name: /All projects/ }).click();
  await page.getByRole("searchbox").fill("p37");
  await page.getByRole("menuitem", { name: "team/p37" }).click();
  await expect(page.locator(".agc-project")).toHaveText("p37");
});

test("the sidebar lists conversations under their project, and opening one keeps the sidebar", async ({ page }) => {
  const running = [chat("asks", "Deploy notes", "asking"), chat("other", "Other work", "working", "/srv/other")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project"), project("team/other", "/srv/other")], running), agent_sessions: running });
  const rows = page.locator("#side .cc-grp.projects > div > .cc-si");
  await expect(rows.locator(".tt")).toHaveText([projectName, "Deploy notes", "team/other", "Other work"]);
  const asks = page.locator("#side .cc-conv").filter({ hasText: "Deploy notes" });
  await expect(asks).toContainText("Asks you");
  await expect(asks).not.toHaveAttribute("aria-current", "true");

  await asks.click();
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(page.locator("#side")).toBeVisible();
  await expect(page.locator("#rail")).toBeHidden();
  await expect(asks).toHaveAttribute("aria-current", "true");
});

// A working conversation counts as used now; one that asks keeps its last use.
test("a project's conversations list the busy ones first, then the idle, each by last use", async ({ page }) => {
  const at = (id: string, status: string, used: number) => ({ ...chat(id, id, status), last_activity: used });
  const running = [at("Old idle", "idle", 100), at("Old busy", "working", 50), at("New idle", "idle", 200), at("New busy", "asking", 80)];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running });
  await expect(page.locator("#side .cc-conv .tt")).toHaveText(["Old busy", "New busy", "New idle", "Old idle"]);
});

test("middle-click closes an idle conversation and not a working one, and a refused close keeps it", async ({ page }) => {
  const running = [chat("busy", "Busy work", "working"), chat("idle", "Idle work", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running, agent_steer: [] });
  const busy = page.locator("#side .cc-conv").filter({ hasText: "Busy work" }), idle = page.locator("#side .cc-conv").filter({ hasText: "Idle work" });
  await busy.click({ button: "middle" });
  expect(await closes(page)).toEqual([]);

  await page.evaluate(() => window.__navigation.rejectOnce("agent_steer", "Close refused"));
  await idle.click({ button: "middle" });
  await expect(page.getByRole("alert")).toContainText("Close refused");
  await expect(idle).toBeVisible();

  await idle.click({ button: "middle" });
  await expect(idle).toHaveCount(0);
  await expect(busy).toBeVisible();
  expect(await closes(page)).toEqual([["idle", "close"], ["idle", "close"]]);
});

test("project names and idle conversations read at full strength", async ({ page }) => {
  const running = [chat("busy", "Busy work", "working"), chat("idle", "Idle work", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running });
  const title = (text: string) => page.locator("#side .cc-grp.projects .tt").filter({ hasText: text }).evaluate(el => getComputedStyle(el).color);
  const strong = await page.evaluate(() => getComputedStyle(document.body).color);

  expect(await title(projectName)).toBe(strong);
  expect(await title("Idle work")).toBe(await title("Busy work"));
});

test("a window that opens before it knows any project starts a conversation once it does", async ({ page }) => {
  // As after an update, which drops what the last version kept.
  await openDesktop(page, false, { center_pending: null, center_cached: null, center_home: null, agent_hosts: hosts });
  const task = page.getByRole("textbox", { name: "Task for a coding agent" });
  await expect(page.locator("#title")).toHaveText("Board");
  // A first answer may name no project yet.
  await answerHome(page, home([]));
  await expect(page.locator("#view")).toContainText("Add a project");
  await expect(task).toHaveCount(0);
  await answerHome(page, home([project(projectName, "/srv/project")]));
  await expect(task).toBeFocused();
});

test("a window still waiting for its projects leaves a user who went elsewhere where they are", async ({ page }) => {
  await openDesktop(page, false, { center_pending: null, center_cached: null, center_home: null, agent_hosts: hosts });
  await expect(page.locator("#title")).toHaveText("Board");
  await page.locator(".cc-foot .machines").click();
  await answerHome(page, home([project(projectName, "/srv/project")]));
  await expect(page.locator("#side .cc-chat").filter({ hasText: projectName })).toBeVisible();
  await expect(page.locator("#title")).toHaveText("Machines");
  await expect(page.locator("#agdraft")).toBeHidden();
});

test("Needs you shows only while a conversation asks, and walks those that do", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "asking"), chat("two", "Fix the build", "asking"), chat("three", "Quiet work", "idle")];
  const need = (id: string, title: string) => ({ machine_id: "build-box", machine: "build-box", agent: "codex", session: id, title, question: { id: 1, text: "Go on?", detail: null, options: [] } });
  const asked = { ...home([project(projectName, "/srv/project")], running), needs_you: [need("one", "Deploy notes"), need("two", "Fix the build")] };
  await openDesktop(page, false, { center_pending: null, agent_hosts: hosts, center_home: asked, agent_sessions: running });
  const needs = page.locator("#side").getByRole("button", { name: /^Needs you/ }), row = (title: string) => page.locator("#side .cc-conv").filter({ hasText: title });

  await expect(needs).toContainText("2");
  for (const title of ["Deploy notes", "Fix the build", "Deploy notes"]) {
    await needs.click();
    await expect(row(title)).toHaveAttribute("aria-current", "true");
  }

  // One answered as another asks leaves the count, and the walk follows the new list.
  await answerHome(page, { ...asked, running: [running[0], { ...running[1], status: "idle" }, { ...running[2], status: "asking" }], needs_you: [need("one", "Deploy notes"), need("three", "Quiet work")] });
  await expect(row("Quiet work")).toContainText("Asks you");
  await needs.click();
  await expect(row("Quiet work")).toHaveAttribute("aria-current", "true");

  await answerHome(page, { ...asked, needs_you: [] });
  await expect(needs).toHaveCount(0);
});

test("Needs you walks on past a conversation that opens in its project's own window", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "asking", "/srv/other"), chat("two", "Fix the build", "asking"), chat("three", "Write the notes", "asking")];
  const need = (row: typeof running[number]) => ({ machine_id: "build-box", machine: "build-box", agent: "codex", session: row.id, title: row.title, question: { id: 1, text: "Go on?", detail: null, options: [] } });
  await openDesktop(page, false, { center_pending: null, agent_hosts: hosts, agent_sessions: running, center_open_windows: [{ kind: "project", project: "team/other" }], center_open_other: true,
    center_home: { ...home([project(projectName, "/srv/project"), project("team/other", "/srv/other")], running), needs_you: running.map(need) } });
  const needs = page.locator("#side").getByRole("button", { name: /^Needs you/ }), row = (title: string) => page.locator("#side .cc-conv").filter({ hasText: title });
  const elsewhere = (opened: boolean) => page.evaluate(value => window.__navigation.respond("center_open_other", value), opened);
  const handed = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "center_open_other" && JSON.stringify(call.args).includes("Deploy notes")).length);

  await needs.click();
  await expect.poll(handed).toBe(1);
  await elsewhere(false);
  await needs.click();
  await expect(row("Fix the build")).toHaveAttribute("aria-current", "true");
  await needs.click();
  await expect(row("Write the notes")).toHaveAttribute("aria-current", "true");
  await elsewhere(true);
  await needs.click();
  await expect.poll(handed).toBe(2);
  await elsewhere(false);
  await needs.click();
  await expect(row("Fix the build")).toHaveAttribute("aria-current", "true");
});

test("Esc on Projects or Machines goes to a new conversation", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts, center_home: home([project(projectName, "/srv/project")]) });
  const task = page.getByRole("textbox", { name: "Task for a coding agent" });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(page.locator("#title")).toHaveText("Projects");
  await page.keyboard.press("Escape");
  await expect(task).toBeFocused();
  await page.locator(".cc-foot .machines").click();
  await expect(page.locator("#title")).toHaveText("Machines");
  await page.keyboard.press("Escape");
  await expect(task).toBeFocused();
});

test("with no project Esc leaves Machines for the board", async ({ page }) => {
  await openDesktop(page, false, { center_home: { ...home([]), machines: [{ id: "build-box", name: "build-box", online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null }] } });
  await page.locator(".cc-foot .machines").click();
  await expect(page.locator("#title")).toHaveText("Machines");
  await page.keyboard.press("Escape");
  await expect(page.locator("#title")).toHaveText("Board");
});

test("the sidebar follows a window that moves between the phone layout and the desktop's", async ({ page }) => {
  await page.setViewportSize({ width: 500, height: 900 });
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")]) });
  await expect(page.locator("body")).toHaveClass(/mobile/);
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(page.locator("#side .cc-foot").getByRole("button", { name: "Board", exact: true })).toBeVisible();
  await expect(page.locator("#side .cc-nav")).not.toContainText("Home");
});
