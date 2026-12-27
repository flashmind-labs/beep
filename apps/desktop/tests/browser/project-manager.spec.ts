import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName, startButton } from "./harness.ts";

const host = { machine_id: "build-box", machine_name: "build-box", agents: ["codex", "flsh"], workspace: null, home: "/srv", capabilities: [], assistant: true };
const base = { machine_id: "build-box", machine_name: "build-box", cwd: "/srv/project", external: false, question: null, doing: null as string | null, started_at: 1, last_activity: 1 };
const manager = { ...base, id: "manager-one", agent: "flsh", title: "Manager", status: "working", doing: "Splitting the goal", assistant: true, started_at: 2 };
const parent = { machine_id: "build-box", id: "manager-one", key: "manager-one" };
const agent = (id: string, title: string, status: string) => ({ ...base, id, agent: "codex", title, status, assistant: false, parent });
const agents = [agent("agent-one", "Dock strip UI", "working"), agent("agent-two", "Manager brief", "idle")];
const calls = (page: Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);

async function openProject(page: Page, responses: Record<string, unknown>) {
  await openDesktop(page, false, { agent_hosts: [host], ...responses });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  const form = page.locator(".cc-pjc:visible");
  await expect(form.locator(startButton)).toBeEnabled();
  return form;
}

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
