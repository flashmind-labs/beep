import { expect, test } from "@playwright/test";
import { frames, openDesktop } from "./harness.ts";

const session = {
  machine_id: "build-box", machine_name: "build-box", id: "imported-session", agent: "codex",
  title: "Imported conversation", cwd: "/srv/project", status: "ended", external: true,
  doing: null, question: null, started_at: 1, last_activity: 1,
};
const view = (row = session) => ({
  session: row, model: null, plan: [], entries: Array.from({ length: 40 }, (_, i) => ({ kind: i % 2 ? "assistant" : "user", text: `Message ${i}\n${"Conversation text. ".repeat(30)}` })),
  earlier: 0, error: null, queued: 0, queued_messages: [], turns: 20,
});

test("opening a transcript reads earlier messages until the view is full, then as the reader nears the top", async ({ page }) => {
  const active = { ...session, status: "idle", external: false };
  const entries = [{ kind: "other", text: "[conversation compacted]\nEarlier context." }, { kind: "agent", text: "Latest reply" }];
  await openDesktop(page, false, { agent_older: { earlier: 202, entries: [], at_start: false } });
  await page.evaluate(({ loading, active }) => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = <T>(command: string, args?: Record<string, unknown>) => {
      if (command === "agent_follow") {
        const channel = args?.onEvent as { onmessage(value: unknown): void };
        const push = (page: unknown, fingerprint: string) => channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 202, next: 204, fingerprint }, page, modes: null, tasks: [] });
        push(loading, "loading");
        Reflect.set(window, "loaded", () => {
          Reflect.set(window, "older", true);
          push(active, "loaded");
        });
        return new Promise<T>(() => {});
      }
      if (command === "agent_older" && Reflect.get(window, "older")) {
        const batch = args?.before === 202
          ? { earlier: 2, entries: Array.from({ length: 200 }, (_, i) => ({ kind: i % 2 ? "agent" : "user", text: `Earlier ${i}\n${"Conversation text. ".repeat(30)}` })) }
          : { earlier: 0, entries: [{ kind: "user", text: "First prompt" }, { kind: "agent", text: "First reply" }] };
        window.__navigation.respond(command, batch);
      }
      return invoke<T>(command, args);
    };
  }, { loading: { ...view({ ...active, status: "starting" }), entries, earlier: 202 }, active: { ...view(active), entries, earlier: 202 } });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), active);
  const body = page.locator("#agbody");
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_older").map(c => c.args.before));
  await expect(body).toContainText("Latest reply");
  expect(await body.evaluate(b => b.scrollHeight === b.clientHeight)).toBe(true);
  await expect.poll(reads).toEqual([202]);

  // The session was still loading and had none to give: they are asked for again once it has loaded.
  await frames(page, 10);
  await expect(body).not.toContainText("no longer keeps");
  await page.evaluate(() => { window.__navigation.holdNext("agent_older"); Reflect.get(window, "loaded")(); });
  await expect.poll(reads).toEqual([202, 202]);

  // One page fills the view with room above it: no more is read until the reader nears the top.
  await page.evaluate(() => window.__navigation.release("agent_older"));
  await expect(body).toContainText("Latest reply");
  await expect.poll(() => body.evaluate(b => b.scrollTop)).toBeGreaterThan(900);
  await frames(page, 10);
  expect(await reads()).toEqual([202, 202]);

  await body.evaluate(b => { b.scrollTop = 0; });
  await expect.poll(reads).toEqual([202, 202, 2]);
  await expect(body).toContainText("First prompt");
  await body.evaluate(b => { b.scrollTop = b.scrollHeight; });
  await body.getByText("Context summarized", { exact: true }).click();
  await expect(body.getByText("Earlier context.", { exact: true })).toBeVisible();
});

test("a resumed session takes the model sent with the message, the pick the app says it applied, not one picked after Enter", async ({ page }) => {
  const resumed = { ...session, id: "resumed-session", external: false, status: "idle" };
  const models = [{ id: "test-model", name: "Test model", description: null }, { id: "later-model", name: "Later model", description: null }];
  await openDesktop(page, false, { agent_view: view(), agent_resume: { session: resumed, why: "" }, agent_steer: [], agent_models: { pick: "listed", current: null, models } });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), session);
  await page.locator("#agmodelb").click();
  await page.locator('[data-agmo="test-model"]').click();
  await page.locator("#agmsg").fill("Continue with this model");
  await page.locator("#agmsg").press("Enter");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer").length)).toBe(1);

  // Another pick before the app says it resumed the session does not change what was sent.
  await page.locator("#agmodelb").click();
  await page.locator('[data-agmo="later-model"]').click();
  await expect(page.locator("#agmodelb")).toContainText("Later model");
  await page.evaluate(({ session, resumed, next }) => {
    window.__navigation.respond("agent_view", next);
    window.__navigation.emit("outbox-changed", { machine_id: session.machine_id, agent: session.agent, session: session.id, revision: 1, rows: [], sent: [], resumed, pick: { model: "test-model", effort: null, fast: null } });
  }, { session, resumed, next: view(resumed) });
  await expect(page.locator("#agmodelb")).toContainText("Test model");
});

test("a failed turn runs its prompt again on the model picked from its error", async ({ page }) => {
  const idle = { ...session, agent: "claude", status: "idle", external: false, subagents: 2 };
  const limit = "You've hit your 5-hour limit · resets 4:40pm (UTC)";
  const prompt = { kind: "user", text: "<beep-context>\nContext\n</beep-context>\nCheck the alerts" };
  const entries = [prompt, { kind: "agent", text: limit }];
  const rawError = `${limit}: {\n  "poolId": "plan",\n  "meterId": "five_hour",\n  "errorKind": "rate_limit"\n}`;
  await openDesktop(page, false, {
    agent_view: { ...view(idle), entries, error: rawError }, agent_steer: [],
    agent_models: { pick: "listed", current: null, models: [{ id: "test-model", name: "Test model", description: null }] },
  });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), idle);
  const card = page.locator("#agbody .derrcard");
  await expect(card.locator("> b")).toHaveText("The turn did not finish");
  await expect(card.locator("> span")).toHaveText(limit);
  await expect(page.locator("#agbody .dcoderen.agent")).toHaveCount(0);
  await expect(page.locator("#agbody .dlive")).toHaveCount(0);

  const [promptBox, cardBox] = await Promise.all([
    page.locator("#agbody .dcoderen.user").boundingBox(),
    card.boundingBox(),
  ]);
  expect(promptBox).not.toBeNull();
  expect(cardBox).not.toBeNull();
  expect(Math.round(cardBox?.x ?? -1)).toBe(Math.round(promptBox?.x ?? -2));
  expect(Math.round(cardBox?.width ?? -1)).toBe(Math.round(promptBox?.width ?? -2));

  await page.getByRole("button", { name: "Retry with another model" }).click();
  await page.locator('[data-agmo="test-model"]').click();

  const steers = () => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer").map(c => c.args.steer));
  await expect.poll(steers).toEqual([
    { configure: { model: "test-model", effort: null, fast: null } },
    { prompt: { text: "Check the alerts" } },
  ]);

  // The prompt shows once, where it ran. One the agent answered, or sent again by hand, shows each time.
  const ran = [prompt, { kind: "other", text: "Switched to test-model from the next turn" }, { kind: "user", text: "Check the alerts" },
    { kind: "agent", text: "No alerts." }, { kind: "user", text: "Check the alerts" }, { kind: "user", text: "Check the alerts" }];
  await page.evaluate(({ agent, next }) => {
    window.__navigation.respond("agent_view", next);
    window.__navigation.open({ agent: { ...agent, id: "retried-session", kind: "agent" } });
  }, { agent: idle, next: { ...view({ ...idle, id: "retried-session" }), entries: ran } });
  await expect(page.locator("#agbody .dcoderen")).toContainText(["Switched to test-model", "Check the alerts", "No alerts.", "Check the alerts", "Check the alerts"]);
  await expect(page.locator("#agbody .dcoderen.user")).toHaveCount(3);
});

test("reopening the desktop window returns the conversation to the latest message", async ({ page }) => {
  const active = { ...session, status: "idle", external: false };
  await openDesktop(page, false, { agent_view: view(active) });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), active);
  const body = page.locator("#agbody");
  const jump = page.getByRole("button", { name: "Scroll to bottom" });
  await expect(body).toContainText("Message 39");
  await expect(body.getByText("Message 39", { exact: false })).toBeInViewport();
  await page.keyboard.press("Home");
  await expect.poll(() => body.evaluate((el: HTMLElement & { top?: number }) => el.top)).toBe(0);
  await expect(jump).toBeVisible();

  await page.evaluate(() => {
    window.__navigation.emit("center-hidden", null);
    window.__navigation.emit("center-shown", null);
  });
  await expect(jump).toBeVisible();

  await page.evaluate(() => window.__navigation.emit("center-reopened", null));
  await expect(body.getByText("Message 39", { exact: false })).toBeInViewport();
  await expect.poll(() => body.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)).toBeLessThan(2);
  await expect(jump).toBeHidden();
});

test("a pending attachment send finishes in its original conversation after navigation", async ({ page }) => {
  const active = { ...session, status: "idle", external: false };
  const other = { ...active, id: "other-session", title: "Another conversation" };
  await openDesktop(page, false, { agent_view: view(active), agent_upload_send: "/cache/uploads/notes.txt", agent_steer: [] });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), active);
  await expect(page.locator("#agbody")).toContainText("Message 39");
  await page.locator('#agfield input[type="file"]').setInputFiles({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("Notes for the original conversation") });
  await expect(page.locator("#agfield .attachment-count")).toHaveText("1 file");
  await page.locator("#agmsg").fill("Use these notes");
  await page.locator("#agmsg").press("Enter");
  await expect(page.locator("#agmsg")).toHaveValue("");
  await page.evaluate(({ other, next }) => { window.__navigation.respond("agent_view", next); window.__navigation.open({ agent: { ...other, kind: "agent" } }); }, { other, next: view(other) });
  await page.locator("#agmsg").fill("Draft for the other conversation");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer").length)).toBe(1);
  const sends = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer"));
  expect(sends[0].args).toMatchObject({ session: active.id, steer: { steer: { text: expect.stringContaining("Use these notes") } } });
  await expect(page.locator("#agmsg")).toHaveValue("Draft for the other conversation");
  await expect(page.locator("#agfield .attachment-count")).toHaveCount(0);
});
