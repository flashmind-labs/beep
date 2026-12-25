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

test("a running manager is no board card, and its agents carry the manager tag", async ({ page }) => {
  await openProject(page, { agent_sessions: [manager, ...agents], project_sessions: [manager, ...agents], agent_view: view(manager, "Ship the dock") });
  await expect(page.locator(".bd-card .pm-tag")).toHaveCount(2);
  await expect(page.locator(".bd-card").filter({ hasText: "Splitting the goal" })).toHaveCount(0);
});

test("opening one of the manager's agents keeps the project's framing", async ({ page }) => {
  await openProject(page, { agent_sessions: [manager, ...agents], project_sessions: [manager, ...agents], agent_view: view(manager, "Ship the dock") });
  await page.locator(".bd-card").filter({ hasText: "Dock strip UI" }).click();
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

test("a phone shows no manager tag", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page, false, { agent_hosts: [host], agent_sessions: [manager, ...agents], project_sessions: [manager, ...agents] });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await expect(page.locator("body")).toHaveClass(/mobile/);
  await expect(page.locator(".cc-view[data-project]")).toBeVisible();
  await expect(page.locator(".pm-tag:visible")).toHaveCount(0);
});
