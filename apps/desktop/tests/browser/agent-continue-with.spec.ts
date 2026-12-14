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

test("a model of another harness waits for the next message instead of switching in place", async ({ page }) => {
  await openDesktop(page, false, { agent_sessions: [earlier], agent_view: view({ ...earlier, status: "idle" }), agent_hosts: [host], agent_steer: [], agent_models: models });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), { ...earlier, status: "idle" });
  await page.locator("#agmodelb").click();
  await page.locator('[data-agh="codex"]').first().click();
  await page.locator('[data-agmo="test-model"]').click();
  await expect(page.locator("#agmodelb")).toContainText("Test model");
  await expect(page.locator("#agmodelb")).toHaveAttribute("title", /continues this chat with/);
  await expect(page.locator("#agmsg")).toHaveAttribute("placeholder", "Message Codex to continue");
  await expect(page.locator("#agmsg")).toBeFocused();
  const steers = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer"));
  expect(steers).toEqual([]);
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

test("Retry with another model starts a continued session when another harness is chosen", async ({ page }) => {
  const failed = { ...earlier, status: "ended" };
  const started = { ...base, id: "new", agent: "codex", title: "Plan the work", status: "starting", continues: "early" };
  const failedView = {
    ...view(failed),
    entries: [{ kind: "user", text: "<beep-context>\nContext\n</beep-context>\nCheck the staging format" }],
    error: "the agent did not stop within 10 s, so Beep stopped it; send a message to continue",
  };
  await openDesktop(page, false, { agent_sessions: [failed], agent_view: failedView, agent_hosts: [host], agent_models: models, agent_begin: { session: started, why: "" } });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), failed);
  await page.getByRole("button", { name: "Retry with another model" }).click();
  await page.locator('[data-agh="codex"]').click();
  await page.locator('[data-agmo="test-model"]').click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_begin").map(c => c.args))).toMatchObject([
    { machineId: "build-box", agent: "codex", cwd: "/srv/project", model: "test-model", prompt: "Check the staging format", continues: "early" },
  ]);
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

test("a long model list stays inside its menu and can be searched", async ({ page }) => {
  const idle = { ...earlier, status: "idle" };
  const started = { ...base, id: "new", agent: "codex", title: "Plan the work", status: "starting", continues: "early" };
  const home = { machines: [], projects: [], running: [{ ...idle, kind: "agent" as const }], needs_you: [] };
  const many = { ...models, models: Array.from({ length: 40 }, (_, i) => ({ id: `model-${i}`, name: `A rather long model name number ${i}`, description: null })).concat({ id: "needle", name: "Needle", description: null }) };
  await page.setViewportSize({ width: 900, height: 600 });
  await openDesktop(page, false, { agent_sessions: [idle], center_home: home, agent_view: view(idle), agent_hosts: [host], agent_models: many, agent_begin: { session: started, why: "" } });
  await page.locator(".cwin").getByText("Plan the work").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Continue with" }).click();
  await page.getByRole("menuitem", { name: "Codex" }).click();

  const menu = page.locator(".cc-menu");
  await expect(menu.getByRole("menuitem", { name: /number 39/ })).toBeAttached();
  const box = await menu.boundingBox();
  expect(box && box.y + box.height).toBeLessThanOrEqual(600);
  const overflow = await menu.evaluate(el => [...el.querySelectorAll('[role="menuitem"]')].some(item => item.getBoundingClientRect().right > el.getBoundingClientRect().right));
  expect(overflow).toBe(false);

  await expect(menu.getByRole("searchbox")).toBeFocused();
  await page.keyboard.type("needle");
  await expect(menu.getByRole("menuitem")).toHaveCount(1);
  await page.keyboard.press("Enter");
  await page.getByRole("menuitem", { name: "High", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_begin").map(c => c.args))).toMatchObject([
    { agent: "codex", model: "needle", effort: "high" },
  ]);
});
