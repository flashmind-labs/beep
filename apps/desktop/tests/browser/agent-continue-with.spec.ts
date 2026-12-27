import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const base = { machine_id: "build-box", machine_name: "build-box", cwd: "/srv/project", external: false, doing: null, question: null, started_at: 1, last_activity: 1, assistant: false, persona: null };
const earlier = { ...base, id: "early", agent: "claude", title: "Plan the work", status: "ended" };
const later = { ...base, id: "late", agent: "codex", title: "Plan the work", status: "idle", continues: "early" };
const host = { machine_id: "build-box", machine_name: "build-box", agents: ["claude", "codex"], workspace: null, home: null, capabilities: [], assistant: false, moves_agy: true };
const view = (session: typeof earlier | typeof later) => ({
  session, model: null, plan: [], entries: [{ kind: "user", text: "Hello" }, { kind: "assistant", text: "Hi" }],
  earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1,
});
const models = { pick: "listed", current: null, models: [{ id: "test-model", name: "Test model", description: null }] };

test("a chat that continues another links back to it, and the earlier one links forward", async ({ page }) => {
  await openDesktop(page, false, { agent_sessions: [earlier, later], agent_view: view(later), agent_hosts: [host] });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), later);
  const line = page.locator(".dcontinued button");
  await expect(line).toHaveText("Continued from Plan the work · Claude Code");

  await page.evaluate(next => window.__navigation.respond("agent_view", next), view(earlier));
  await line.click();
  await expect(page.locator(".dcontinued button")).toHaveText("Continued in Codex");
});

test("Continue with in the session menu picks harness, model and thinking, then opens the continued session", async ({ page }) => {
  const idle = { ...earlier, status: "idle" };
  const started = { ...base, id: "new", agent: "codex", title: "Plan the work", status: "starting", continues: "early" };
  const home = { machines: [], projects: [], running: [{ ...idle, kind: "agent" as const }], needs_you: [] };
  await openDesktop(page, false, { agent_sessions: [idle], center_home: home, agent_view: view(idle), agent_hosts: [host], agent_models: models, agent_begin: { session: started, why: "" } });
  await page.locator(".cwin").getByText("Plan the work").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Continue with" }).click();
  await page.getByRole("menuitem", { name: "Codex" }).click();
  await page.getByRole("menuitem", { name: "Test model" }).click();
  await page.getByRole("menuitem", { name: "High", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_begin").map(c => c.args))).toMatchObject([
    { machineId: "build-box", agent: "codex", cwd: "/srv/project", model: "test-model", effort: "high", prompt: "Continue.", continues: "early" },
  ]);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_view").map(c => c.args.session))).toContain("new");
});

test("the next message starts the chat under the harness picked, naming the one it continues", async ({ page }) => {
  const idle = { ...earlier, status: "idle" };
  const started = { ...base, id: "new", agent: "codex", title: null, status: "starting", continues: "early" };
  await openDesktop(page, false, { agent_sessions: [idle], agent_view: view(idle), agent_hosts: [host], agent_models: models, agent_begin: { session: started, why: "" } });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), idle);
  await page.locator("#agmodelb").click();
  await page.locator('[data-agh="codex"]').click();
  await page.locator('[data-agmo="test-model"]').click();
  await page.locator("#agmsg").fill("Carry on");
  await page.locator("#agmsg").press("Enter");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_begin").map(c => c.args))).toMatchObject([
    { machineId: "build-box", agent: "codex", cwd: "/srv/project", model: "test-model", continues: "early" },
  ]);
});

test("an attached file uploads to the chat's folder and goes with the continued message", async ({ page }) => {
  const idle = { ...earlier, status: "idle" };
  const started = { ...base, id: "new", agent: "codex", title: null, status: "starting", continues: "early" };
  await openDesktop(page, false, { agent_sessions: [idle], agent_view: view(idle), agent_hosts: [host], agent_models: models, agent_begin: { session: started, why: "" }, agent_upload_send: "/srv/project/.cache/notes.txt" });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), idle);
  await page.locator("#agmodelb").click();
  await page.locator('[data-agh="codex"]').click();
  await page.locator('[data-agmo="test-model"]').click();
  await page.locator('#agfield input[type="file"]').setInputFiles({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("remember this") });
  await expect(page.locator("#agfield .attachment-count")).toHaveText("1 file");
  await page.locator("#agmsg").fill("Carry on");
  await page.locator("#agmsg").press("Enter");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_begin").map(c => c.args))).toMatchObject([
    { machineId: "build-box", agent: "codex", cwd: "/srv/project", continues: "early", prompt: expect.stringContaining("/srv/project/.cache/notes.txt") },
  ]);
  const uploads = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_upload_send").map(c => c.args));
  expect(uploads).toMatchObject([{ machineId: "build-box", root: "/srv/project", path: "notes.txt", agent: "claude" }]);
});

test("the picker offers only the harnesses the chat's project allows", async ({ page }) => {
  const idle = { ...earlier, status: "idle" };
  const home = {
    machines: [], running: [], coming_up: null, updates: null, needs_you: [],
    projects: [{ name: "example/app", url: "https://example.test/example/app", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true }],
  };
  await openDesktop(page, false, {
    agent_sessions: [idle], agent_view: view(idle), agent_models: models, center_home: home,
    agent_hosts: [{ ...host, agents: ["claude", "codex", "agy"] }], project_harnesses: ["claude", "codex"],
  });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), idle);
  await page.locator("#agmodelb").click();
  await expect(page.locator('[data-agh="codex"]')).toBeVisible();
  await expect(page.locator('[data-agh="agy"]')).toHaveCount(0);
  const asked = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "project_harnesses").map(c => c.args));
  expect(asked).toContainEqual({ project: "example/app" });
});
