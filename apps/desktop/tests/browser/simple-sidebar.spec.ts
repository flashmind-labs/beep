import { expect, test, type Page } from "@playwright/test";
import { openDesktop, openNewConversation, projectName, showSide } from "./harness.ts";

const project = (name: string, folder: string) => ({ display_name: null, name, url: `https://example.test/${name}`, machine_id: "build-box", machine_name: "build-box", folder, cloned: true });
const now = Date.now();
const chat = (id: string, title: string, status: string, cwd = "/srv/project") => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title, cwd, status, doing: null, started_at: 1, last_activity: now, external: false, question: null });
const home = (projects: unknown[], running: unknown[] = []) => ({ machines: [], projects, running, needs_you: [] });
const hosts = [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }];

const closes = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer").map(call => [call.args.session, call.args.steer]));

test("the window opens on Home, and New conversation starts one with the task field focused", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts });
  const side = page.locator("#side");
  await expect(page.locator("#title")).toHaveText("Home");
  await expect(page.getByRole("tab", { name: "Board" })).toBeVisible();
  await expect(side.getByRole("button", { name: "Home", exact: true })).toHaveAttribute("aria-current", "true");

  await side.getByRole("button", { name: "New conversation", exact: true }).click();
  await expect(page.locator("#agdraft .agc-intro")).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Task for a coding agent" })).toBeFocused();
  await showSide(page);
  await page.locator("#rail").getByRole("button", { name: "All projects", exact: true }).click();
  await expect(page.locator("#title")).toHaveText("Projects");
  await expect(side).toBeVisible();
});

test("picking another project in the heading keeps the typed task", async ({ page }) => {
  await openNewConversation(page, { agent_hosts: hosts, center_home: home([project(projectName, "/srv/project"), project("team/other", "/srv/other")]) });
  const input = page.getByRole("textbox", { name: "Task for a coding agent" }), heading = page.locator(".agc-project");
  await expect(heading).toHaveAttribute("title", projectName);
  // One of the start sentences stands over it.
  await expect(page.locator(".agc-intro h3")).toHaveText(/\S+ .+\?$/);
  await input.fill("Fix the login");
  await heading.click();
  await page.getByRole("menuitem", { name: "team/other" }).click();
  await expect(heading).toHaveAttribute("title", "team/other");
  await expect(input).toHaveValue("Fix the login");
});

test("a conversation has its project's sessions beside it once the column is brought back", async ({ page }) => {
  const running = [chat("asks", "Deploy notes", "asking"), chat("idle", "Fix the build", "idle"), chat("other", "Other work", "working", "/srv/other")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project"), project("team/other", "/srv/other")], running), agent_sessions: running, project_sessions: running.slice(0, 2) });
  const rail = page.locator("#rail");
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), running[1]);
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(page.locator("#side")).toBeHidden();
  await expect(rail).toBeHidden();
  // Hidden, it reads and follows nothing.
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => ["project_sessions", "follow_project"].includes(call.command)).length);
  expect(await reads()).toBe(0);
  await showSide(page);
  await expect(rail.locator(".pj-li .t b")).toHaveText(["Deploy notes", "Fix the build"]);
  await expect(rail.locator('.pj-li[aria-current="true"]')).toContainText("Fix the build");

  // Its plus starts another in the project, and All projects brings the sidebar back.
  await rail.getByRole("button", { name: `New conversation in ${projectName}`, exact: true }).click();
  await expect(page.locator(".agc-project")).toHaveAttribute("title", projectName);
  await expect(rail).toBeVisible();

  // Another project's conversation has its own beside it, without the filter typed here.
  await rail.getByPlaceholder("Filter sessions").fill("deploy");
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), running[2]);
  await expect(rail.locator(".pj-active-name")).toHaveText("team/other");
  await expect(rail.getByPlaceholder("Filter sessions")).toHaveValue("");

  await rail.getByRole("button", { name: "All projects", exact: true }).click();
  await expect(page.locator("#title")).toHaveText("Projects");
  await expect(page.locator("#side")).toBeVisible();
  await expect(rail).toBeHidden();
});

test("with Hide sidebar in conversations off, the column stays beside a conversation as the user left it", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "idle"), chat("two", "Fix the build", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running, project_sessions: running, settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, list_machines: [] });
  const side = page.locator("#side"), rail = page.locator("#rail"), setting = page.getByRole("switch", { name: "Hide sidebar in conversations" });
  const open = async (to: unknown) => { await page.evaluate(target => window.__navigation.open(target as never), to); };
  const flip = async () => {
    await page.keyboard.press("Meta+,");
    await page.getByRole("dialog", { name: "Settings" }).getByRole("button", { name: "Appearance", exact: true }).click();
    await setting.click();
    await page.keyboard.press("Escape");
    await expect(setting).toHaveCount(0);
  };

  // Turned off beside a conversation, it brings the column back with the project's sessions.
  await open({ agent: running[0] });
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(rail).toBeHidden();
  await flip();
  await expect(rail.locator('.pj-li[aria-current="true"]')).toContainText("Deploy notes");

  await open("home");
  await expect(side).toBeVisible();
  await open({ agent: running[1] });
  await expect(rail.locator('.pj-li[aria-current="true"]')).toContainText("Fix the build");

  // Hidden there, it is hidden on every page until it is brought back.
  await rail.getByRole("button", { name: "Hide sidebar", exact: true }).click();
  await expect(rail).toBeHidden();
  await open("home");
  await expect(side).toBeHidden();
  await showSide(page);
  await expect(side).toBeVisible();
  await open({ agent: running[0] });
  await expect(rail).toBeVisible();

  // Turned on again, the conversation takes the window.
  await flip();
  await expect(rail).toBeHidden();
  await open("home");
  await expect(side).toBeVisible();
});

test("with the column hidden, Control+Tab and a close pass over a conversation that ended elsewhere", async ({ page }) => {
  const one = chat("one", "Deploy notes", "idle"), gone = { ...chat("gone", "Ended on the phone", "idle"), started_at: 3 }, two = { ...chat("two", "Fix the build", "idle"), started_at: 0 };
  const projects = [project(projectName, "/srv/project")];
  await openDesktop(page, false, { center_home: home(projects, [one, gone, two]), agent_sessions: [one, gone, two], project_sessions: [one, gone, two], agent_steer: [] });
  // Its project's page reads the list, which nothing keeps current once the conversation hides the column.
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await expect(page.locator("#main")).toContainText("Ended on the phone");
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), one);
  await expect(page.locator("#agshell")).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "project_sessions_forget"))).toBe(true);

  // Home hears that it ended. The new project shows that the push is in.
  const now = home([...projects, project("team/sentinel", "/srv/sentinel")], [one, two]);
  await page.evaluate(({ now, sessions }) => {
    window.__navigation.respond("center_home", now);
    window.__navigation.respond("agent_sessions", sessions);
    window.__navigation.notify("home");
  }, { now, sessions: [one, two] });
  await expect(page.locator("#side").getByTitle("team/sentinel").first()).toBeAttached();
  const opened = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_view").map(call => call.args.session));
  await page.keyboard.press("Control+Tab");
  await expect.poll(opened).toContain("two");
  await page.keyboard.press("Control+Tab");
  await expect(page.locator("#agshell")).toBeVisible();
  await page.keyboard.press("Meta+Shift+w");
  await expect.poll(() => closes(page)).toHaveLength(1);
  await expect(page.locator("#agshell")).toBeVisible();
  expect(await opened()).not.toContain("gone");
});

test("middle-click on a project card closes an idle conversation and not a working one, and a refused close keeps it", async ({ page }) => {
  const running = [chat("busy", "Busy work", "working"), chat("idle", "Idle work", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running, agent_steer: [] });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const busy = page.locator(".pj-box .cc-conv").filter({ hasText: "Busy work" }), idle = page.locator(".pj-box .cc-conv").filter({ hasText: "Idle work" });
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
