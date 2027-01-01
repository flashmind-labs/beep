import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const outside = {
  machine_id: "build-box", machine_name: "build-box", id: "outside-session", agent: "claude",
  title: "Started in a terminal", cwd: "/srv/project", status: "working", external: true,
  doing: null, question: null, started_at: 1, last_activity: 1,
};
const view = (status: string) => ({
  session: { ...outside, status }, model: null, plan: [], entries: [{ kind: "user", text: "Fix the parser" }],
  earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1,
});
const closes = (page: import("@playwright/test").Page) => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_close_external"));

test("an idle session closes from the confirm sheet, which shows why it could not", async ({ page }) => {
  await openDesktop(page, false, { agent_view: view("waiting") });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), outside);
  await page.evaluate(() => window.__navigation.rejectOnce("agent_close_external"));
  await page.locator("#agcontinue").click();
  const confirm = page.locator(".am-sheet").getByRole("button", { name: "Continue here" });
  await confirm.click();
  await expect(page.locator(".am-sheet")).toContainText("Requested test failure");

  await confirm.click();
  await expect(page.locator(".am-sheet")).toHaveCount(0);
  expect((await closes(page)).length).toBe(2);
});

test("replying to a live Codex thread keeps its owner and never forks or retries the message", async ({ page }) => {
  const session = { ...outside, agent: "codex", id: "01234567-1234-4567-8901-012345678901", status: "ended" };
  await openDesktop(page, false, { agent_view: { ...view("ended"), session }, native_thread: true, agent_upload_send: "/cache/uploads/test.txt",
    native_controls: { model: "one", effort: "low", fast: false, used: 12500, size: 50000,
      models: ["one","two"].map(id => ({ id, label: id, efforts: ["low","high"], default_effort: "low", fast: true })) } });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), session);
  const input = page.getByRole("textbox", { name: "Message live Codex thread" });
  const send = page.getByRole("button", { name: "Send to live Codex thread" });
  await expect(send).toBeDisabled();
  await expect(input).toHaveAttribute("placeholder", "Message Codex");
  const composer = page.locator("#agfield");
  const tools = page.getByRole("group", { name: "Session controls" });
  await expect(tools).toContainText("25%");
  for (const [name, item] of [["Model", "two"], ["Reasoning", "High"], ["Speed", "Fast"]]) {
    await tools.getByRole("button", { name: new RegExp(name) }).click();
    await page.getByRole("menuitemradio", { name: new RegExp(item) }).click();
  }
  await composer.locator('input[type=file]').setInputFiles({ name: "test.txt", mimeType: "text/plain", buffer: Buffer.from("hello") });
  await expect(page.locator(".live-files")).toContainText("test.txt");
  await page.locator(".live-files button").click();
  await expect(page.locator(".live-files")).toHaveCount(0);
  await composer.locator('input[type=file]').setInputFiles({ name: "test.txt", mimeType: "text/plain", buffer: Buffer.from("hello") });
  await input.fill("Same thread");
  await expect(send).toBeEnabled();
  const layout = await composer.evaluate(box => {
    const button = box.querySelector(".live-send")?.getBoundingClientRect();
    const text = box.querySelector("textarea")?.getBoundingClientRect();
    if (!text || !button) throw new Error("Missing reply controls");
    return { offset: Math.abs(text.top + text.height / 2 - button.top - button.height / 2), inset: box.getBoundingClientRect().right - button.right };
  });
  const centers = await page.evaluate(() => {
    const middle = (selector: string) => {
      const box = document.querySelector(selector)?.getBoundingClientRect();
      if (!box) throw new Error("Missing " + selector);
      return box.x + box.width / 2;
    };
    return { pane: middle(".dagmain"), chat: middle(".dagmain .dcoderlog"), field: middle("#agfield"), tools: middle(".live-tools") };
  });
  for (const center of [centers.chat, centers.field, centers.tools]) expect(Math.abs(center - centers.pane)).toBeLessThan(3);
  expect(layout.offset).toBeLessThan(2);
  expect(layout.inset).toBeLessThan(16);
  await page.evaluate(() => window.__navigation.rejectOnce("native_thread"));
  await input.press("Enter");
  await expect(page.getByRole("alert")).toContainText("Requested test failure");
  await expect(input).toHaveValue("Same thread");
  await send.click();
  await expect(input).toHaveValue("");
  await expect(send).toBeDisabled();
  expect(await closes(page)).toHaveLength(0);
  const writes = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "native_thread" && c.args.prompt !== null).map(c => c.args));
  expect(writes).toEqual([1, 2].map(() => ({ machineId: session.machine_id, agent: "codex", session: session.id, prompt: "Same thread\n\n@/cache/uploads/test.txt", choice: { model: "two", effort: "high", fast: true } })));
});

for (const { agent, native, args } of [
  { agent: "claude", native: true, args: "claude attach 01234567" },
  { agent: "agy", native: true, args: "agy --server --conversation 01234567-1234-4567-8901-012345678901" },
  { agent: "codex", native: { socket: "test-server", pid: 123, pane: 7 }, args: "tmux -L 'test-server' attach-session -f ignore-size -t %7" },
  { agent: "claude", native: { terminal: 7, pid: 123 }, args: "hc attach t7" },
  { agent: "agy", native: { terminal: 5, pid: 456 }, args: "hc attach t5" },
]) {
  test(`native ${agent} opens the same chat on its paired machine with ${args.split(" ")[0]}`, async ({ page }) => {
    const session = { ...outside, agent, id: "01234567-1234-4567-8901-012345678901", status: "waiting" };
    await openDesktop(page, false, { agent_view: { ...view("waiting"), session }, native_thread: native, native_controls: { model: "Test model", models: [], used: 2300, size: null, effort: null, fast: null }, terminals_for_session: [] });
    await page.evaluate(s => window.__navigation.open({ agent: { ...s, kind: "agent" } }), session);
    await expect(page.getByRole("group", { name: "Session controls" })).toContainText("Test model");
    if (typeof native === "object" && "terminal" in native) {
      const input = page.getByRole("textbox", { name: /Message live/ });
      await input.fill("Continue the original thread");
      await page.evaluate(() => window.__navigation.respond("native_thread", false));
      await input.press("Enter");
      await expect(page.getByRole("alert")).toContainText("no longer live");
      await expect(input).toHaveValue("Continue the original thread");
      const sent = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "native_thread" && c.args.prompt).map(c => c.args));
      expect(sent).toEqual([{ machineId: session.machine_id, agent, session: session.id, terminal: [native.terminal, native.pid], prompt: "Continue the original thread" }]);
      await page.evaluate(() => window.__navigation.respond("native_thread", true));
      await page.getByRole("button", { name: /Send to live/ }).click();
      await expect(input).toHaveValue("");
      await page.evaluate(value => window.__navigation.respond("native_thread", value), native);
    }
    await page.evaluate(() => window.__navigation.hold("terminal_open"));
    await page.locator("#agcontinue").waitFor({ state: "hidden" });
    await page.getByRole("button", { name: /^Open (Claude Code|Antigravity|Codex)$/ }).click();
    await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "terminal_open").map(c => c.args.terminal)))
      .toEqual([expect.objectContaining({ command: expect.stringContaining(args), machineId: session.machine_id, sessionId: session.id, cwd: session.cwd })]);
    expect(await closes(page)).toHaveLength(0);
  });
}

test("a live owner blocks takeover and a changed terminal is never attached", async ({ page }) => {
  const session = { ...outside, agent: "agy", id: "01234567-1234-4567-8901-012345678901", status: "ended" };
  await openDesktop(page, false, { agent_view: { ...view("ended"), session }, native_thread: { busy: true } });
  await page.evaluate(s => window.__navigation.open({ agent: { ...s, kind: "agent" } }), session);
  await expect(page.getByText(/Following this chat/)).toBeVisible();
  await expect(page.locator("#agmsg, #agcontinue")).toHaveCount(0);
  await page.evaluate(() => window.__navigation.respond("native_thread", { terminal: 1, pid: 456 }));
  await page.getByRole("button", { name: "Retry" }).click();
  const open = page.getByRole("button", { name: "Open Antigravity" });
  await expect(open).toBeVisible();
  await page.evaluate(() => window.__navigation.respond("native_thread", { busy: true }));
  await open.click();
  await expect(page.getByText(/Following this chat/)).toBeVisible();
  expect(await page.evaluate(() => window.__navigation.calls().filter(c =>
    ["agent_close_external", "terminal_open", "agent_start", "agent_resume"].includes(c.command)))).toEqual([]);
});

test("a paired Antigravity folder can be pinned and reopened without importing its files", async ({ page }) => {
  const machine = { id: "build-box", name: "Build box", online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null };
  const session = { ...outside, agent: "agy", id: "01234567-1234-4567-8901-012345678901", status: "ended", title: "Explore existing work", cwd: "/srv/existing" };
  await openDesktop(page, false, { center_home: { machines: [machine], projects: [
      { name: "org/managed", machine_id: machine.id, machine_name: machine.name, display_name: null, folder: "/srv/managed", url: "https://example.test/org/managed", cloned: true },
    ], needs_you: [], running: [] },
    agent_sessions: [session], native_history: { sessions: [session, {
      ...session, id: "21234567-1234-4567-8901-012345678901", title: "Managed conversation", cwd: "/srv/managed/src",
    }, {
      ...session, id: "11234567-1234-4567-8901-012345678901", title: "Review worktree", cwd: "/srv/topic",
      place: { folder: "/srv/topic", main: session.cwd, linked: true, branch: "topic", origin: "" },
    }], next: null }, agent_view: { ...view("ended"), session,
      entries: Array.from({ length: 80 }, (_, i) => ({ kind: i % 2 ? "agent" : "user", text: "Entry " + i })),
    }, native_thread: true });
  await page.getByRole("tab", { name: "Projects", exact: true }).click();
  await page.getByRole("button", { name: "Show chats in sidebar" }).click();
  const section = page.locator(".cc-grp.native-projects");
  await expect(page.getByText("Agent projects", { exact: true })).toHaveCount(0);
  await expect(section.locator(".native-folder")).toHaveCount(2);
  await section.getByRole("button", { name: /^org\/managed/ }).click();
  await expect(section.getByText("Managed conversation")).toBeVisible();
  await section.getByRole("button", { name: "Projects", exact: true }).click();
  await expect(page.getByRole("tab", { name: "Projects" })).toHaveAttribute("aria-selected", "true");
  const library = page.locator(".project-library");
  await expect(library.locator(".native-folder")).toHaveCount(2);
  await library.getByRole("searchbox").fill("Review worktree");
  await expect(library.locator(".native-folder")).toHaveCount(1);
  await section.getByRole("button", { name: "Pin existing", exact: true }).click();
  await expect(section.getByRole("button", { name: "Unpin existing" })).toBeAttached();
  await section.getByRole("button", { name: /^existing/ }).click();
  await expect(section.getByRole("button", { name: /Review worktree/ })).toBeVisible();
  const worktree = section.getByRole("button", { name: /Review worktree/ });
  const action = (name: string) => page.getByRole("menuitem", { name }).click();
  await worktree.click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Stop session" })).toHaveCount(0);
  await action("Rename chat");
  await page.getByRole("textbox", { name: "Display name" }).fill("Topic review");
  await page.getByRole("button", { name: "Rename", exact: true }).click();
  const renamed = section.getByRole("button", { name: "Topic review" });
  await renamed.click({ button: "right" });
  await action("Move to Unfiled");
  await section.getByRole("button", { name: /^Unfiled/ }).click();
  await renamed.click({ button: "right" });
  await action("Archive chat");
  await section.getByRole("button", { name: "Archive" }).click();
  await section.getByRole("button", { name: /^Unfiled/ }).click();
  await renamed.click({ button: "right" });
  await action("Restore chat");
  await renamed.click({ button: "right" });
  await action("Return to project");
  const folder = section.getByRole("button", { name: /^existing/ });
  await folder.click({ button: "right" });
  await action("Rename project");
  await page.getByRole("textbox", { name: "Display name" }).fill("Training");
  await page.getByRole("button", { name: "Rename", exact: true }).click();
  const training = section.getByRole("button", { name: /^Training/ });
  await training.click({ button: "right" });
  await action("Archive project");
  await section.getByRole("button", { name: "Archive" }).click();
  await training.click({ button: "right" });
  await action("Restore project");
  await training.click();
  await expect(renamed).toBeVisible();
  await section.getByRole("button", { name: /Explore existing work/ }).click();
  await expect(page.getByRole("button", { name: "Open Antigravity" })).toBeVisible();
  const body = page.locator("#agbody");
  await expect.poll(() => body.evaluate(log => log.scrollHeight > log.clientHeight && log.scrollHeight - log.scrollTop - log.clientHeight < 2)).toBe(true);
  expect(await page.evaluate(() => window.__navigation.calls().filter(c => ["import_project", "agent_start", "agent_resume", "agent_close", "agent_close_external", "agent_relocate", "agent_steer"].includes(c.command)))).toEqual([]);
});

test("relay a reviewed reply across projects to Herdr and a managed session without starting chats", async ({ page }) => {
  const machine = { id: "build-box", name: "Build box", online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null };
  const remote = { ...machine, id: "training", name: "Training" };
  const target = { ...outside, machine_id: remote.id, machine_name: remote.name, id: "other-agent", cwd: "/srv/demo", title: "Second agent", agent: "agy" };
  const peer = { ...outside, id: "managed", cwd: "/srv/backend", title: "Third agent", agent: "codex", external: false, status: "waiting" };
  await openDesktop(page, false, { center_home: { machines: [machine, remote], projects: [], needs_you: [], running: [] },
    agent_sessions: [outside, target, peer], native_history: { sessions: [], next: null },
    agent_view: { ...view("working"), entries: [{ kind: "agent", text: "Review the parser" }] },
    native_thread: { terminal: 7, pid: 101 }, agent_steer: [] });
  await page.getByRole("tab", { name: "Projects", exact: true }).click();
  await page.getByRole("button", { name: "Show chats in sidebar" }).click();
  const side = page.locator(".cc-grp.native-projects");
  await expect(side.locator(".library-machine h4")).toHaveText(["Build box", "Training"]);
  await side.getByRole("button", { name: /^project /i }).click();
  for (const name of ["Machines", "Projects", "Board", "Projects"]) {
    const tab = page.getByRole("tab", { name, exact: true });
    await tab.click();
    await expect(tab).toHaveAttribute("aria-selected", "true");
    await expect(page.getByRole("tab", { name: "Board" })).toBeVisible();
  }
  await expect(page.locator(".project-library")).toBeVisible();
  await page.getByRole("button", { name: "Communication", exact: true }).click();
  await expect(page.getByRole("img", { name: "Sample message routes" })).toBeVisible();
  await expect(page.locator(".agent-route")).toHaveCount(0);
  await expect(page.locator(".flow-peer")).toHaveCount(3);
  for (const [index, route] of [[1, "Herdr"], [2, "Beep"]] as const) {
    await side.getByText("Started in a terminal").click({ button: "right" });
    await page.getByRole("menuitem", { name: /Send to agent/ }).click();
    await page.getByRole("button", { name: /Destination agent/ }).click();
    await page.getByRole("menuitemradio", { name: index === 1 ? /Second agent/ : /Third agent/ }).click();
    await expect(page.getByText("Via " + route, { exact: false })).toBeVisible();
    await page.getByRole("button", { name: "Include latest reply" }).click();
    await expect(page.getByRole("textbox", { name: "Relay message" })).toHaveValue("Review the parser");
    await page.evaluate(() => window.__navigation.respond("native_thread", true));
    await page.getByRole("button", { name: "Send", exact: true }).click();
    await expect(page.getByText("Accepted by " + route, { exact: false })).toBeVisible();
    await page.getByRole("button", { name: "Done", exact: true }).click();
  }
  await page.getByRole("button", { name: "Communication", exact: true }).click();
  await expect(page.locator(".agent-route")).toHaveCount(2);
  await expect(page.getByText("Sample network")).toHaveCount(0);
  await page.evaluate(() => window.__navigation.respond("agent_view", {
    session: { id: "outside-session", agent: "claude", machine_id: "build-box" },
    entries: [{ kind: "user", text: '<from-session id="other-agent@Training" name="Worker">Checked</from-session>', sent_at: 1800000000 }],
  }));
  await page.getByRole("button", { name: "Check recent chats" }).click();
  const observed = page.locator(".agent-route").filter({ hasText: "Observed" });
  await expect(observed).toContainText("Second agent");
  await expect(observed).toContainText("Started in a terminal");
  const calls = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer" || (c.command === "native_thread" && c.args.prompt) || c.command === "agent_start"));
  expect(calls.map(c => c.args)).toMatchObject([
    { machineId: remote.id, session: "other-agent", terminal: [7, 101], prompt: expect.stringMatching(/<msg from="project\/claude:outside-session@build-box" id="m[\w-]{22}" via="relay">Review the parser<\/msg>/) },
    { session: "managed", steer: { prompt: { text: expect.stringContaining("Review the parser") } } },
  ]);
});
