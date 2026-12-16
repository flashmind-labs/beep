import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const host = { machine_id: "build-box", machine_name: "build-box", agents: ["codex", "flsh"], workspace: null, home: "/srv", capabilities: [], assistant: true };
const base = { machine_id: "build-box", machine_name: "build-box", cwd: "/srv/project", external: false, question: null, doing: null as string | null, started_at: 1, last_activity: 1 };
const manager = { ...base, id: "manager-one", agent: "flsh", title: "Manager", status: "working", doing: "Splitting the goal", assistant: true, started_at: 2 };
const parent = { machine_id: "build-box", id: "manager-one", key: "manager-one" };
const agent = (id: string, title: string, status: string) => ({ ...base, id, agent: "codex", title, status, assistant: false, parent });
const agents = [agent("agent-one", "Dock strip UI", "working"), agent("agent-two", "Manager brief", "idle")];
const view = (row: typeof manager, text: string) => ({ session: row, plan: [], entries: [{ kind: "user", text }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 0 });
const calls = (page: Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);

async function openProject(page: Page, responses: Record<string, unknown>) {
  await openDesktop(page, false, { agent_hosts: [host], ...responses });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  const form = page.locator(".cc-pjc:visible");
  await expect(form.locator('[data-composer="folder"]')).toBeEnabled();
  return form;
}

test("Manager mode starts the project's manager with the bar's harness in its folder and opens it as a project session", async ({ page }) => {
  const start = { ...manager, id: "start:one", status: "starting", doing: "Starting flsh on build-box" };
  const form = await openProject(page, { agent_begin: { session: start, why: "" }, agent_view: view(start, "Ship the dock") });
  const input = form.getByRole("textbox", { name: "Task for a coding agent" });
  await expect(input).toHaveAttribute("placeholder", /Describe the task|task/i);

  await form.getByRole("button", { name: "Manager", exact: true }).click();
  await expect(input).toHaveAttribute("placeholder", `Describe a goal. The manager splits it into agents in ${projectName}`);
  await expect(page.locator(".pm-bar")).toHaveCount(0);
  expect(await form.ariaSnapshot()).toMatchSnapshot("manager-idle.txt");

  await input.fill("Ship the dock");
  await input.press("Enter");
  await expect.poll(() => calls(page, "agent_begin")).toEqual([
    { machineId: "build-box", agent: "codex", cwd: "/srv/project", prompt: "Ship the dock", images: [], model: null, effort: null, fast: null, checkout: null, assistant: true, account: null },
  ]);
  // The manager shows as the project's session: the Assistant's chats stay off.
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(page.locator(".asst-list")).toBeHidden();
});

test("a running manager shows its bar and agents, and the next message goes to it", async ({ page }) => {
  const form = await openProject(page, { agent_sessions: [manager, ...agents], project_sessions: [manager, ...agents], agent_steer: [], agent_view: view(manager, "Ship the dock") });
  const bar = page.locator(".pm-bar");
  await expect(bar).toBeVisible();
  await expect(bar).toContainText("2 agents");
  await expect(bar).toContainText("Splitting the goal");
  await expect(bar.locator(".pm-kid")).toHaveText(["Dock strip UI", "Manager brief"]);
  expect(await bar.innerText()).toMatchSnapshot("manager-running.txt");

  // The manager is no board card; its agents carry the tag.
  await expect(page.locator(".bd-card").filter({ hasText: "Splitting the goal" })).toHaveCount(0);
  await expect(page.locator(".bd-card .pm-tag")).toHaveCount(2);

  // Tab in the field switches to Manager, and back.
  const input = form.getByRole("textbox", { name: "Task for a coding agent" });
  const managerMode = form.getByRole("button", { name: "Manager", exact: true });
  await input.press("Tab");
  await expect(managerMode).toHaveAttribute("aria-pressed", "true");
  await expect(input).toBeFocused();
  await input.press("Tab");
  await expect(managerMode).toHaveAttribute("aria-pressed", "false");
  await input.press("Tab");
  await input.fill("Also add a browser test");
  await input.press("Enter");
  await expect.poll(() => calls(page, "agent_steer")).toEqual([
    expect.objectContaining({ machineId: "build-box", agent: "flsh", session: "manager-one", steer: { steer: { text: "Also add a browser test" } } }),
  ]);
  expect(await calls(page, "agent_begin")).toHaveLength(0);
  await expect(page.locator("#agshell")).toBeVisible();
});

test("opening one of the manager's agents keeps the project's framing", async ({ page }) => {
  await openProject(page, { agent_sessions: [manager, ...agents], project_sessions: [manager, ...agents], agent_view: view(manager, "Ship the dock") });
  await page.locator(".pm-bar .pm-kid").first().click();
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(page.locator(".asst-list")).toBeHidden();
});

test("closing a manager from the project's Running list asks before its agents stop", async ({ page }) => {
  const project = { name: projectName, url: "https://example.test/example/widget", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
  const home = { machines: [], projects: [project], running: [manager, ...agents].map(row => ({ ...row, kind: "agent" })), needs_you: [] };
  await openProject(page, { center_home: home, agent_sessions: [manager, ...agents], project_sessions: [manager, ...agents], agent_steer: [] });
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  await page.locator("#sec-project-agents .cc-line").filter({ has: page.getByText("Manager", { exact: true }) }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Close session" }).click();
  const sheet = page.getByRole("dialog", { name: "Stop 1 running agent?" });
  await expect(sheet).toBeVisible();
  expect(await calls(page, "agent_steer")).toHaveLength(0);

  await sheet.getByRole("button", { name: "Stop and close" }).click();
  await expect.poll(() => calls(page, "agent_steer")).toEqual([expect.objectContaining({ session: "manager-one", steer: "close" })]);
});

test("a send while the manager is starting waits for its machine to name it", async ({ page }) => {
  const start = { ...manager, id: "start:one", status: "starting", doing: "Starting flsh on build-box" };
  const form = await openProject(page, { agent_sessions: [start], project_sessions: [start], agent_steer: [] });
  await form.getByRole("button", { name: "Manager", exact: true }).click();
  await expect(form.getByText("The manager is starting")).toBeVisible();
  await expect(form.locator('button[type="submit"]')).toBeDisabled();

  const input = form.getByRole("textbox", { name: "Task for a coding agent" });
  await input.fill("Also add a test");
  await input.press("Enter");
  expect(await calls(page, "agent_steer")).toHaveLength(0);
  expect(await calls(page, "agent_begin")).toHaveLength(0);

  // Its machine names the session: the note goes and the message can be sent.
  await page.evaluate(row => { window.__navigation.respond("agent_sessions", [row]); window.__navigation.notify("home"); }, { ...manager, doing: null });
  await expect(form.getByText("The manager is starting")).toHaveCount(0);
  await input.press("Enter");
  await expect.poll(() => calls(page, "agent_steer")).toHaveLength(1);
});

test("project managers show on Home and Projects overview with the manager tag", async ({ page }) => {
  const project = { name: projectName, url: "https://example.test/example/widget", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
  const workingManager = { ...manager, title: "Build coordinator" };
  const idleManager = { ...manager, id: "manager-two", title: "Release coordinator", status: "idle", doing: null, reply_html: "Waiting on checks", started_at: 1, last_activity: Date.now() - 60_000 };
  const rows = [workingManager, idleManager];
  const home = { machines: [], projects: [project], running: rows.map(row => ({ ...row, kind: "agent" })), needs_you: [] };

  await openDesktop(page, false, { center_home: home, agent_sessions: rows, projects_sessions: [] });
  await expect(page.locator(".bd-lanes .bd-card").filter({ hasText: "Build coordinator" }).locator(".pm-tag")).toHaveText("manager");
  await expect(page.locator(".bd-lanes .bd-card").filter({ hasText: "Release coordinator" }).locator(".pm-tag")).toHaveText("manager");

  await page.getByRole("radio", { name: "Review" }).click();
  await expect(page.locator(".bd-runs .bd-card").filter({ hasText: "Build coordinator" }).locator(".pm-tag")).toHaveText("manager");
  await expect(page.locator(".bd-deck").filter({ hasText: "Release coordinator" }).locator(".pm-tag")).toHaveText("manager");
  await expect(page.locator(".bd-log .cc-line").filter({ hasText: "Release coordinator" }).locator(".pm-tag")).toHaveText("manager");

  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(page.locator(".bd-projects .cc-line").filter({ hasText: "Build coordinator" }).locator(".pm-tag")).toHaveText("manager");
});

test("a phone shows no manager switch, bar or tag", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page, false, { agent_hosts: [host], agent_sessions: [manager, ...agents], project_sessions: [manager, ...agents] });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await expect(page.locator("body")).toHaveClass(/mobile/);
  await expect(page.locator(".cc-view[data-project]")).toBeVisible();
  await expect(page.locator(".pm-mode:visible, .pm-bar:visible, .pm-tag:visible")).toHaveCount(0);
});
