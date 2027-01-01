import { expect, test } from "@playwright/test";
import { exampleSession, openDesktop, showSide } from "./harness.ts";

const machineId = "build-box";
const machine = { id: machineId, name: machineId, online: true, can_host: true, seen_at: 1_000, version: "0.9.0", env: null, apps: [], gpus: [], capabilities: [], agents: 2, stats: null };
const project = { name: "example/widget", url: "https://example.test/example/widget", machine_id: machineId, machine_name: machineId, folder: "/srv/example/widget", cloned: true };

test("an idle native chat without a preview opens from one compact Board row", async ({ page }) => {
  const idle = exampleSession({ kind: "agent", machine_id: machineId, machine_name: machineId,
    id: "native-idle", agent: "claude", title: "Review experiment", cwd: project.folder, status: "waiting",
    external: true, last_activity: 2_000, started_at: 1_000, reply_html: null, changes: null });
  await openDesktop(page, false, { center_home: { machines: [machine], projects: [project], running: [idle], needs_you: [] } });
  await page.getByRole("radio", { name: "Review" }).click();
  const board = page.locator("#sec-running");
  await expect(board.locator(".bd-deck, .bd-tools")).toHaveCount(0);
  await expect(board.getByText("Review experiment", { exact: true })).toHaveCount(1);
  await board.getByRole("button", { name: /Review experiment/ }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_view").map(c => c.args.session))).toContain("native-idle");
});

test("Home Review deck shows diff counts, sends quick replies, and closes sessions", async ({ page }) => {
  const idle = {
    kind: "agent", machine_id: machineId, machine_name: machineId, id: "idle-one", agent: "codex",
    title: "Refactor token parser", cwd: project.folder, status: "idle", doing: null,
    reply_html: "Tests pass.", changes: { additions: 42, deletions: 11 },
    started_at: 1_000, last_activity: 2_000, external: false, question: null,
  };
  await openDesktop(page, false, { center_home: { machines: [machine], projects: [project], running: [idle], needs_you: [] }, agent_steer: [], agent_close: null });
  await page.getByRole("radio", { name: "Review" }).click();

  const deck = page.locator(".bd-deck");
  await expect(deck).toContainText("Refactor token parser");
  await expect(deck.locator(".rail-diff")).toContainText("+42");
  await expect(deck.locator(".rail-diff")).toContainText("-11");

  const reply = deck.getByRole("textbox", { name: "Quick reply" });
  await reply.fill("Please squash and push");
  await deck.getByRole("button", { name: "Send" }).click();

  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer").map(c => c.args))).toEqual([
    expect.objectContaining({ machineId, session: "idle-one", steer: { prompt: { text: "Please squash and push" } } }),
  ]);
  await expect(reply).toHaveValue("");

  await deck.getByRole("button", { name: "Close" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(c => c.command === "agent_steer" && c.args.session === "idle-one" && c.args.steer === "close"))).toBe(true);
  await expect(deck).toBeHidden();
});

test("Home Review deck expands inline wide, loads the full last reply, and collapses on Escape", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const first = {
    kind: "agent", machine_id: machineId, machine_name: machineId, id: "idle-one", agent: "codex",
    title: "Refactor token parser", cwd: project.folder, status: "idle", doing: null,
    reply_html: "Short preview snippet that cuts off", changes: { additions: 12, deletions: 4 },
    started_at: 1_000, last_activity: 3_000, external: false, question: null,
  };
  const second = exampleSession({ machine_id: machineId, machine_name: machineId, id: "idle-two", agent: "claude", title: "Tighten cache eviction", cwd: project.folder, status: "idle", reply_html: "Second short preview", changes: null, started_at: 1_000, last_activity: 2_000, question: null });
  const viewOne = {
    session: first, plan: [], error: null, earlier: 0, queued: 0, queued_messages: [], turns: 1, usage: null,
    entries: [
      { kind: "user", text: "Check the parser" },
      { kind: "agent", text: "Full reply one", html: "<p>Full reply with <code>parser.rs</code> details and benchmarks.</p>" },
    ],
  };
  const viewTwo = {
    session: second, plan: [], error: null, earlier: 0, queued: 0, queued_messages: [], turns: 1, usage: null,
    entries: [
      { kind: "agent", text: "Full reply two", html: "<p>Eviction cap lowered and verified across 40k entries.</p>" },
    ],
  };
  await openDesktop(page, false, {
    center_home: { machines: [machine], projects: [project], running: [first, second], needs_you: [] },
    agent_views: { "idle-one": viewOne, "idle-two": viewTwo },
    agent_steer: [],
  });
  await page.getByRole("radio", { name: "Review" }).click();

  const deck = page.locator(".bd-deck");
  const narrowBox = await deck.boundingBox();
  expect(narrowBox).not.toBeNull();
  expect(await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_view").length)).toBe(0);

  await deck.getByRole("button", { name: "Expand card" }).click();
  await expect(deck).toHaveClass(/expanded/);
  await expect(deck.locator(".reply-full")).toContainText("Full reply with parser.rs details and benchmarks.");
  const wideBox = await deck.boundingBox();
  expect(wideBox).not.toBeNull();
  expect(wideBox!.width).toBeGreaterThan(narrowBox!.width + 200);

  // Stepping keeps expanded mode and loads the next session's full reply.
  await deck.getByRole("button", { name: "Next" }).click();
  await expect(deck).toHaveClass(/expanded/);
  await expect(deck.locator(".reply-full")).toContainText("Eviction cap lowered and verified across 40k entries.");

  // Expanded quick reply uses a textarea and submits on Enter.
  const area = deck.locator("textarea.bd-reply-area");
  await area.fill("Ship it");
  await area.press("Enter");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer").map(c => c.args))).toEqual([
    expect.objectContaining({ machineId, session: "idle-two", steer: { prompt: { text: "Ship it" } } }),
  ]);

  // Escape collapses back to the side-by-side layout, and E expands again.
  await page.keyboard.press("Escape");
  await expect(deck).not.toHaveClass(/expanded/);
  await page.keyboard.press("e");
  await expect(deck).toHaveClass(/expanded/);
  await deck.getByRole("button", { name: "Collapse card" }).click();
  await expect(deck).not.toHaveClass(/expanded/);
});

test("a session beside folds its turn when it ends, unless the reader has scrolled up, and follows on after a turn is closed", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const first = exampleSession({ machine_id: machineId, machine_name: machineId, id: "sess-a", title: "Primary session", cwd: project.folder, status: "idle", started_at: 1_000, last_activity: Date.now(), question: null, assistant: false, persona: null });
  const second = { ...first, id: "sess-b", title: "Secondary session", status: "working" };
  const view = (session: unknown, entries: unknown[]) => ({ session, plan: [], entries, earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null });
  const long = Array.from({ length: 60 }, (_, i) => `Line ${i}`).join("\n\n");
  const agent = (text: string) => ({ kind: "agent", text, html: text.split("\n\n").map(line => `<p>${line}</p>`).join("") });
  const steps = Array.from({ length: 30 }, (_, i) => ({ kind: "tool", text: `make step-${i} [completed]` }));
  const one = [{ kind: "user", text: "Check" }, agent("Looking first."), ...steps];
  await openDesktop(page, false, {
    center_home: { machines: [machine], projects: [project], running: [first, second], needs_you: [] },
    agent_sessions: [first, second],
    project_sessions: [first, second],
    agent_views: { "sess-a": view(first, [agent("Primary ready.")]), "sess-b": view(second, one) },
  });
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command !== "agent_follow" || args.session !== "sess-b") return invoke<T>(command, args);
      const channel = args.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: args.session });
      Reflect.set(window, "push", (status: string, entries: unknown[]) => channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: `${status}${entries.length}` }, page: { ...base, session: { ...(base.session as object), status }, entries, earlier: 0 }, modes: null, tasks: [] }));
      return new Promise<never>(() => {});
    };
  });
  // Read once in the main view, its page is there as it opens beside: at its end.
  await page.evaluate(target => window.__navigation.open({ agent: target }), second);
  await page.waitForFunction(() => "push" in window);
  await page.evaluate(entries => (Reflect.get(window, "push") as (status: string, entries: unknown[]) => void)("working", entries), one);
  await expect(page.locator("#agbody")).toContainText("Looking first.");
  await page.evaluate(target => window.__navigation.open({ agent: target }), first);
  await expect(page.getByText("Primary ready.")).toBeVisible();
  await showSide(page);
  await page.locator("#rail .pj-li").filter({ hasText: "Secondary session" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Open beside" }).click();

  const split = page.locator("#agpane-right .agsplit"), body = split.locator(".agsplit-body"), turn = split.locator("[data-split-turn]");
  const push = async (status: string, entries: unknown[]) => { await page.waitForFunction(() => "push" in window); await page.evaluate(([status, entries]) => (Reflect.get(window, "push") as (status: unknown, entries: unknown) => void)(status, entries), [status, entries]); };
  const fromEnd = () => body.evaluate(el => Math.round(el.scrollHeight - el.clientHeight - el.scrollTop));
  await expect(split).toContainText("Looking first.");
  await expect.poll(fromEnd).toBe(0);

  // The reader is up in the turn as it ends: it stays open under them.
  await body.hover();
  await page.mouse.wheel(0, -400);
  await expect.poll(fromEnd).toBeGreaterThan(100);
  const done = [...one, agent("The check passes.")];
  await push("idle", done);
  await expect(turn).toHaveAttribute("aria-expanded", "true");
  await expect(split).toContainText("Looking first.");

  // Closed, and opened and closed again at the end, it keeps messages and folds tool steps.
  await turn.click();
  await expect(split).toContainText("Looking first.");
  await expect(split).not.toContainText("make step-29");
  await turn.click();
  await expect(split).toContainText("make step-29");
  await turn.click();
  await expect(split).toContainText("Looking first.");
  await expect(split).not.toContainText("make step-29");
  await push("working", [...done, { kind: "user", text: "Go on" }, agent(long)]);
  await expect(split).toContainText("Line 59");
  await expect.poll(fromEnd).toBe(0);

  // At the end, a turn that ends folds its commands and keeps its messages.
  await push("idle", [...done, { kind: "user", text: "Go on" }, agent(long), { kind: "tool", text: "make all [completed]" }, agent("All done.")]);
  await expect(split).toContainText("All done.");
  await expect(split).toContainText("Line 59");
  await expect(split).not.toContainText("make all");
});

test("Open beside mounts a second session in the right dock and sends messages", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const first = exampleSession({ machine_id: machineId, machine_name: machineId, id: "sess-a", title: "Primary session", cwd: project.folder, status: "idle", started_at: 1_000, last_activity: Date.now(), question: null, assistant: false, persona: null });
  const second = { ...first, id: "sess-b", title: "Secondary session", agent: "claude" };
  const viewA = { session: first, plan: [], entries: [{ kind: "agent", text: "Primary ready." }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null };
  const viewB = { session: second, plan: [], entries: [{ kind: "agent", text: "Secondary output here." }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null };

  await openDesktop(page, false, {
    center_home: { machines: [machine], projects: [project], running: [first, second], needs_you: [] },
    agent_sessions: [first, second],
    project_sessions: [first, second],
    agent_views: { "sess-a": viewA, "sess-b": viewB },
    agent_steer: [],
  });

  await page.evaluate(target => window.__navigation.open({ agent: target }), first);
  await expect(page.getByText("Primary ready.")).toBeVisible();
  await showSide(page);

  const secondRow = page.locator("#rail .pj-li").filter({ hasText: "Secondary session" });
  await expect(secondRow).toBeVisible();
  await secondRow.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Open beside" }).click();

  const split = page.locator("#agpane-right .agsplit");
  await expect(split).toBeVisible();
  await expect(split).toContainText("Secondary output here.");
  expect(await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_view" && c.args.session === "sess-b").length)).toBe(1);

  const box = split.getByRole("textbox", { name: /Message Secondary session/ });
  await box.fill("Check edge cases");
  await box.press("Enter");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer" && c.args.session === "sess-b").map(c => c.args.steer))).toEqual([
    { prompt: { text: "Check edge cases" } },
  ]);

  await split.getByRole("button", { name: "Open main" }).click();
  await expect(page.locator(".ag-head")).toContainText("Secondary session");
});
