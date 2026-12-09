import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const base = { machine_id: "build-box", machine_name: "build-box", cwd: "/srv/project", external: false, question: null, doing: null as string | null, started_at: 1, last_activity: 1 };
const manager = { ...base, id: "manager-one", agent: "flsh", title: "Manager", status: "idle", assistant: true, started_at: 3 };
const loose = { ...base, id: "loose-one", agent: "codex", title: "Loose work", status: "working", assistant: false, started_at: 2 };
const child = { ...loose, id: "child-one", title: "Managed work", started_at: 1, parent: { machine_id: "build-box", id: "manager-one", key: "manager-one" } };
const project = { name: projectName, url: "https://example.test/example/widget", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
const calls = (page: Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);

async function openRunning(page: Page, rows: unknown[]) {
  const home = { machines: [], projects: [project], running: rows.map(row => ({ ...(row as object), kind: "agent" })), needs_you: [] };
  await openDesktop(page, false, { center_home: home, agent_sessions: rows, project_sessions: rows, agent_adopt: null, agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex", "flsh"], workspace: null, home: "/srv", capabilities: [], assistant: true }] });
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
}

const line = (page: Page, title: string) => page.locator("#sec-project-agents .cc-line").filter({ has: page.getByText(title, { exact: true }) });

test("a session with no parent can be given to the project's manager after a confirm", async ({ page }) => {
  await openRunning(page, [manager, loose, child]);
  await line(page, "Loose work").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Give to manager" }).click();
  const sheet = page.getByRole("dialog", { name: "Give this session to the manager?" });
  await expect(sheet).toContainText("The manager hears when it finishes or asks, and can message it. It will stop when the manager closes.");
  expect(await calls(page, "agent_adopt")).toHaveLength(0);

  await sheet.getByRole("button", { name: "Give to manager" }).click();
  await expect.poll(() => calls(page, "agent_adopt")).toEqual([{ machineId: "build-box", manager: "manager-one", machine: "build-box", session: "loose-one" }]);
});

test("a manager's own agent is not offered the item", async ({ page }) => {
  await openRunning(page, [manager, loose, child]);
  await line(page, "Managed work").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Close session" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Give to manager" })).toHaveCount(0);
});

test("a project with no running manager offers no item", async ({ page }) => {
  await openRunning(page, [loose]);
  await line(page, "Loose work").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Close session" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Give to manager" })).toHaveCount(0);
});

test("Home's session menu does not offer the item", async ({ page }) => {
  const rows = [manager, loose];
  const home = { machines: [], projects: [project], running: rows.map(row => ({ ...row, kind: "agent" })), needs_you: [] };
  await openDesktop(page, false, { center_home: home, agent_sessions: rows, project_sessions: rows });
  await page.locator(".bd-card").filter({ hasText: "Loose work" }).click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Close session" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Give to manager" })).toHaveCount(0);
});
