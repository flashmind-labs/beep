import { expect, test } from "@playwright/test";
import { frames, openDesktop, openExample } from "./harness.ts";

test("agent command row keeps focus while opening its details", async ({ page }) => {
  await openDesktop(page, false, {
    agent_view: { entries: [{ kind: "user", text: "Check" }, { kind: "tool", text: "Timer to recheck the build [in_progress]", tool: { name: "Bash", input: '{"command":"sleep 45"}', input_truncated: false, result: null, result_truncated: false } }] },
  });
  await openExample(page);
  const row = page.locator('.dcoderen.tool[data-at="1"]');
  await expect(row).toContainText("Timer to recheck the build");
  await row.focus();
  await row.evaluate(element => { (element as HTMLElement).dataset.identity = "kept"; });
  await page.keyboard.press("Enter");
  await expect(row).toHaveAttribute("aria-expanded", "true");
  await expect(row.locator(".call-details")).toContainText("sleep 45");
  await expect(row).toHaveAttribute("data-identity", "kept");
  await expect(row).toBeFocused();
  await row.locator("[data-tool-content]").evaluate(element => {
    const link = document.createElement("a"); link.className = "imgl"; link.dataset.img = "0"; link.textContent = "example.png";
    const pictures = document.createElement("span"); pictures.className = "pics";
    const image = document.createElement("img"); image.className = "pic"; image.src = "data:image/png;base64,iVBORw0KGgo=";
    pictures.append(image); element.append(link, pictures);
  });
  await row.locator("a.imgl").click();
  await expect(page.getByRole("tab", { name: /example.png/ })).toBeVisible();
});

test("each prompt has a copy button on its finished reply, clear of the timestamp", async ({ page }) => {
  const entries = [
    { kind: "user", text: "Start it" },
    { kind: "agent", text: "Earlier answer", html: "<p>Earlier answer</p>", sent_at: 2 },
    { kind: "user", text: "Draft it" },
    { kind: "agent", text: "Earlier progress" },
    { kind: "tool", text: "Read: draft.md [completed]" },
    { kind: "agent", text: "> First\n\n> Second", html: "<blockquote><p>First</p></blockquote><blockquote><p>Second</p></blockquote>" },
  ];
  await openDesktop(page, false, { agent_view: { session: { status: "working" }, entries } });
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", { value: {
      writeText: async (text: string) => { Reflect.set(window, "copiedReply", text); },
    } });
  });
  await openExample(page);
  const copies = page.locator(".dcoderen.agent .dquote-copy");
  await expect(copies).toHaveCount(2);
  await expect(copies.first()).toBeVisible();
  await expect(copies.last()).toBeHidden();
  const replies = page.locator(".dcoderen.agent");
  const earlier = replies.filter({ hasText: "Earlier answer" });
  const earlierCopy = earlier.locator(".reply-copy");
  const currentCopy = replies.last().locator(".reply-copy");
  await expect(earlierCopy).toHaveCount(1);
  await expect(replies.filter({ hasText: "Earlier progress" }).locator(".reply-copy")).toHaveCount(0);
  await expect(currentCopy).toBeHidden();

  await earlier.hover();
  await expect(earlierCopy).toHaveCSS("opacity", "1");
  const timestamp = earlier.locator("time");
  await expect(timestamp).toBeVisible();
  const [button, time] = await Promise.all([earlierCopy.boundingBox(), timestamp.boundingBox()]);
  expect(button && time && button.x + button.width <= time.x).toBe(true);
  await earlierCopy.click();
  await expect(earlierCopy).toHaveAttribute("aria-label", "Copied");
  expect(await page.evaluate(() => Reflect.get(window, "copiedReply"))).toBe("Earlier answer");

  await page.evaluate(entries => window.__navigation.respond("agent_view", { session: { status: "idle" }, entries }), entries);
  await openExample(page, { status: "idle" });
  await expect(copies.last()).toBeVisible();
  await replies.last().hover();
  await expect(currentCopy).toHaveCSS("opacity", "1");
  await currentCopy.click();
  await expect(currentCopy).toHaveAttribute("aria-label", "Copied");
  await expect(currentCopy).toHaveAttribute("aria-label", "Copy");
});

test("a row sent without its body reads it once opened, and a running one is followed", async ({ page }) => {
  const tool = (text: string, call: number, name: string) => ({ kind: "tool", text, tool: { name, input: "{}", input_truncated: false, result: null, result_truncated: false, omitted: true, call } });
  const whole = (text: string, call: number, name: string) => ({ kind: "tool", text, tool: { name, input: '{"command":"cargo test"}', input_truncated: false, result: null, result_truncated: false, omitted: false, call } });
  await openDesktop(page, false, { agent_open_running: null });
  await page.evaluate(entries => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: args.session });
      const push = (rows: unknown[], fingerprint: string) => channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 2, next: rows.length, fingerprint }, page: { ...base, session: { ...(base.session as object), status: "working" }, entries: rows, earlier: 0 }, modes: null, tasks: [] });
      Reflect.set(window, "push", push);
      push(entries, "slim");
      return new Promise<never>((_, reject) => { Reflect.set(window, "dropFollow", () => reject(new Error("link dropped"))); });
    };
  }, [{ kind: "user", text: "Check" }, tool("Read notes.md [in_progress]", 7, "Read"), tool("cargo test [completed]", 9, "Bash"), tool("sleep 60 [in_progress]", 11, "Bash")]);
  await openExample(page);
  const calls = (command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);
  const row = (at: number) => page.locator(`.dcoderen.tool[data-at="${at}"]`);
  await page.locator('.hd[data-turn="1"]').click();
  await expect(row(1)).toHaveAttribute("aria-expanded", "false");
  await expect(row(1).locator(".out")).toHaveCount(0);

  await page.evaluate(entry => { window.__navigation.respond("agent_open", { at: 1, entries: [entry] }); window.__navigation.holdNext("agent_open"); }, whole("Read notes.md [completed]\nfirst line of notes", 7, "Read"));
  await row(1).focus();
  await page.keyboard.press("Enter");
  await expect(row(1).getByRole("img", { name: "Loading the output" })).toBeVisible();
  await page.evaluate(() => window.__navigation.release("agent_open"));
  await expect(row(1).locator(".out")).toContainText("first line of notes");
  await expect(row(1)).toHaveAttribute("aria-expanded", "true");
  // It runs from before where the follow's window starts, which carries no body of it.
  expect(await calls("agent_open_running")).toEqual([]);
  expect(await calls("agent_open")).toEqual([expect.objectContaining({ session: "notice-one", at: 1, row: { kind: "call", call: 7 } })]);
  await row(1).press("Enter");
  await expect(row(1)).toHaveAttribute("aria-expanded", "false");
  await row(1).press("Enter");
  await expect(row(1).locator(".out")).toContainText("first line of notes");
  expect(await calls("agent_open")).toHaveLength(1);

  await page.evaluate(entry => { window.__navigation.respond("agent_open", { at: 2, entries: [entry] }); window.__navigation.rejectOnce("agent_open"); }, whole("cargo test [completed]\nall tests passed", 9, "Bash"));
  await row(2).click();
  await expect(row(2)).toContainText("Could not load the output.");
  await row(2).getByRole("button", { name: "Retry" }).click();
  await expect(row(2).locator(".call-details")).toContainText("all tests passed");
  await expect(row(2)).toHaveAttribute("aria-expanded", "true");
  await expect(row(2)).toBeFocused();

  await row(3).click();
  await expect.poll(async () => (await calls("agent_open_running")).map(args => args.at)).toEqual([[3]]);
  // What the follow brings shows while the row has focus, which it keeps.
  const push = (last: unknown, fingerprint: string) => page.evaluate(([entries, fingerprint]) => (Reflect.get(window, "push") as (entries: unknown, fingerprint: unknown) => void)(entries, fingerprint), [[{ kind: "user", text: "Check" }, whole("Read notes.md [completed]\nfirst line of notes", 7, "Read"), whole("cargo test [completed]\nall tests passed", 9, "Bash"), last], fingerprint] as const);
  await row(3).focus();
  await row(3).evaluate(element => { element.dataset.identity = "kept"; });
  await push(whole("sleep 60 [in_progress]\nstill sleeping", 11, "Bash"), "body");
  await expect(row(3).locator(".call-details")).toContainText("still sleeping");
  await expect(row(3)).toBeFocused();
  await expect(row(3)).toHaveAttribute("data-identity", "kept");
  // Also once the call ended.
  await push(whole("sleep 60 [completed]\nslept well", 11, "Bash"), "ended");
  await expect(row(3).locator(".call-details")).toContainText("slept well");
  await expect(row(3)).toBeFocused();
  await push(tool("sleep 60 [in_progress]", 11, "Bash"), "cut");
  await row(3).locator(".vb").click();
  await expect.poll(async () => (await calls("agent_open_running")).map(args => args.at).at(-1)).toEqual([]);
  expect(await calls("agent_open")).toHaveLength(3);

  // A running call says so when its link drops, and the reconnect asks for it again by itself.
  await row(3).locator(".vb").click();
  await page.evaluate(() => { window.__navigation.hold("agent_view"); (Reflect.get(window, "dropFollow") as () => void)(); });
  await expect(row(3)).toContainText("This machine is offline.");
  await expect(row(3).getByRole("button", { name: "Retry" })).toHaveCount(0);
});

test("a row that moved reads the chat anew once, then is read where it is now", async ({ page }) => {
  const tool = (name: string, call: number, by = "Bash") => ({ kind: "tool", text: by === "Read" ? `Read ${name}.md [completed]` : `make ${name} [completed]`, tool: { name: by, input: "{}", input_truncated: false, result: null, result_truncated: false, omitted: true, call } });
  const whole = (name: string, call: number) => ({ kind: "tool", text: `Read ${name}.md [completed]\nfirst line of ${name}`, tool: { name: "Read", input: "{}", input_truncated: false, result: null, result_truncated: false, omitted: false, call } });
  const rows = [tool("one", 7, "Read"), tool("two", 9), tool("three", 3, "Read")];
  // Opened, and not on the page read anew.
  const gone = { ...tool("gone", 8, "Grep"), text: "Search gone [completed]" };
  // Longer than a follow reaches back.
  const long = { kind: "agent", text: Array.from({ length: 300 }, (_, i) => `Line ${i}`).join("\n\n") };
  await openDesktop(page, false, {});
  await page.evaluate(({ before, after, bodies }) => {
    const invoke = window.__TAURI__.core.invoke;
    const follows: unknown[] = [], opens: unknown[] = [];
    Object.assign(window, { follows, opens });
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command === "agent_open") {
        const call = (args.row as { call: number }).call;
        opens.push([args.at, call]);
        // Position 1 holds another call once rows moved, and the node finds neither `two` nor `far`.
        if (call === 3 || call === 8 || call === 7 && args.at === 4) return { at: args.at, entries: [bodies[String(call)]] } as T;
        throw { kind: "moved" };
      }
      if (command !== "agent_follow") return invoke<T>(command, args);
      follows.push(args.after ?? null);
      const channel = args.onEvent as { onmessage(value: unknown): void };
      const entries = follows.length === 1 ? before : after;
      const base = await invoke<Record<string, unknown>>("agent_view", { session: args.session });
      channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: "slim" }, page: { ...base, session: { ...(base.session as object), status: "working" }, entries, earlier: 0 }, modes: null, tasks: [] });
      return new Promise<never>(() => {});
    };
  }, {
    before: [{ kind: "user", text: "Check" }, rows[0], gone, rows[1], rows[2]],
    after: [{ kind: "user", text: "Check" }, tool("far", 4), long, tool("zero", 5), ...rows],
    bodies: { 3: whole("three", 3), 7: whole("one", 7), 8: { ...whole("gone", 8), text: "Search gone [completed]\nfirst line of gone" } } as Record<string, unknown>,
  });
  await openExample(page);
  const seen = (name: "follows" | "opens") => page.evaluate(name => Reflect.get(window, name) as unknown[], name);
  const row = (at: number) => page.locator(`.dcoderen.tool[data-at="${at}"]`);
  await page.locator('.hd[data-turn="1"]').click();
  await row(4).click();
  await expect(row(4)).toContainText("first line of three");
  await row(2).click();
  await expect(row(2)).toContainText("first line of gone");
  await row(1).click();
  // The chat comes anew with no cursor, and the rows the reader opened are open where they are now.
  await expect(page.locator("#agbody")).toContainText("make zero");
  await expect(row(4)).toContainText("first line of one");
  await expect(row(6)).toHaveAttribute("aria-expanded", "true");
  await expect(row(6)).toContainText("first line of three");
  await expect(row(3)).toHaveAttribute("aria-expanded", "false");
  // The row that took the place of the one that is gone stays closed.
  await expect(row(5)).toHaveAttribute("aria-expanded", "false");
  expect(await seen("follows")).toEqual([null, null]);

  // One that still does not match says so, and asking again reads nothing anew.
  await row(5).click();
  await expect(row(5)).toContainText("Output not found.");
  expect(await seen("follows")).toHaveLength(3);
  const asked = async () => (await seen("opens") as number[][]).filter(([, call]) => call === 9).length;
  const before = await asked();
  await row(5).getByRole("button", { name: "Retry" }).click();
  await expect.poll(asked).toBe(before + 1);
  await expect(row(5)).toContainText("Output not found.");
  expect(await seen("follows")).toHaveLength(3);

  // A row further back than a follow reaches keeps the page.
  await page.locator('.hd[data-turn="1"]').click();
  await row(1).click();
  await expect(row(1)).toContainText("Output not found.");
  expect(await seen("follows")).toHaveLength(3);
});

const calls = (commands: number, edits = 0) => ({ commands: { calls: commands, files: commands, failed: 0 }, edits: { calls: edits, files: edits, failed: 0 }, reads: { calls: 0, files: 0, failed: 0 }, searches: { calls: 0, files: 0, failed: 0 }, web: { calls: 0, files: 0, failed: 0 }, beep: { calls: 0, files: 0, failed: 0 }, mcp: { calls: 0, files: 0, failed: 0 }, other: { calls: 0, files: 0, failed: 0 } });
const blank = { kind: "folded", text: "" };
const call = (text: string, id: number) => ({ kind: "tool", text, tool: { name: "Bash", input: "{}", input_truncated: false, result: null, result_truncated: false, omitted: true, call: id } });

const asking = (name: string, text: string, input: object, result: string) => ({ kind: "tool", text, tool: { name, input: JSON.stringify(input), input_truncated: false, result, result_truncated: false, omitted: false, call: 21 } });

test("a finished turn opens to its steps, and a run to its calls", async ({ page }) => {
  const fold = { kind: "Turn", len: 4, first: 7, ...calls(2, 1), messages: 1, thoughts: 0, thought_ms: 0, folders: [], edited: null, started_at: 1000, ended_at: 1240 };
  const run = { kind: "Run", len: 2, first: 7, ...calls(2), messages: 0, thoughts: 0, thought_ms: 0, folders: [], edited: null, started_at: 1000, ended_at: 1010 };
  const entries = [
    { kind: "user", text: "Fix the login bug" },
    { kind: "user", text: '<send_user_message_question_reply>[{"question":"Which login?","answer":"The web one"}]</send_user_message_question_reply>' },
    { kind: "folded", text: "", fold }, blank, blank, blank,
    asking("AskUserQuestion", "Which database? [completed]", { questions: [{ question: "Which database?" }] }, 'User has answered your questions: "Which database?"="Postgres". You can now continue.'),
    asking("mcp__beep__ask_user", "Beep: Ask: Which cache? [completed]", { question: "Which cache?" }, "The user picked: Redis"),
    { kind: "agent", text: "The login works now." },
  ];
  await openDesktop(page, false, { agent_view: { session: { status: "idle" }, entries } });
  await openExample(page, { status: "idle" });
  const body = page.locator("#agbody");
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_open").map(c => c.args.at));
  const head = page.locator(".dcoderturn button.hd", { hasText: "Worked for" });
  await expect(head).toHaveText("Worked for 4m 0s· 3 commands, 1 edit, 1 other");
  await expect(head).toHaveAttribute("aria-expanded", "false");
  await expect(body).toContainText("The web one");
  await expect(body).toContainText("The login works now.");
  await expect(body).not.toContainText("The token check looks wrong.");
  // A call that asked shows what was asked and answered, unopened.
  await expect(body.locator(".dcoderen.qa")).toHaveText(["Which login?The web one", "Which database?Postgres", "Which cache?Redis"]);
  expect(await reads()).toEqual([]);

  // Read entries are dated as their fold was, so the length stays.
  const steps = [{ kind: "agent", text: "The token check looks wrong.", sent_at: 1000 }, { kind: "folded", text: "", fold: run }, blank, { ...call("Edit: src/auth.rs [completed]\n[diff] src/auth.rs +4 -2", 9), sent_at: 1240 }];
  await page.evaluate(entries => { window.__navigation.respond("agent_open", { at: 2, entries }); window.__navigation.rejectOnce("agent_open"); }, steps);
  await head.focus();
  await page.keyboard.press("Enter");
  await expect(body).toContainText("Could not load the output.");
  await body.getByRole("button", { name: "Retry" }).click();
  await expect(body).toContainText("The token check looks wrong.");
  await expect(head).toHaveAttribute("aria-expanded", "true");
  await expect(head).toBeFocused();
  expect((await body.innerText()).indexOf("The token check looks wrong.")).toBeLessThan((await body.innerText()).indexOf("The login works now."));

  const line = page.locator('.hd[data-turn="3"]');
  await expect(line).toContainText("Edited src/auth.rs +4 -2, ran 3 commands, performed 1 other action");
  await page.evaluate(entries => window.__navigation.respond("agent_open", { at: 3, entries }), [call("cargo check [completed]", 7), call("cargo test [completed]", 8)]);
  await line.click();
  await page.locator('button[data-run="3"]').click();
  await expect(body).toContainText("cargo test");
  await expect(body.locator('.dcoderen.tool[data-at="5"]')).toContainText("auth.rs");
  expect(await reads()).toEqual([2, 2, 3]);

  await expect(head).toHaveText("Worked for 4m 0s· 3 commands, 1 edit, 1 other");

  // Folding and opening again reads nothing, and keeps agent messages visible while hiding unpinned tools.
  await head.click();
  await expect(body).toContainText("The token check looks wrong.");
  await expect(body.locator('.dcoderen.tool[data-at="5"]')).toHaveCount(0);
  // What the reader opened stays in view.
  await expect(page.locator('button[data-run="3"]')).toHaveAttribute("aria-expanded", "true");
  await head.click();
  await expect(body.locator('.dcoderen.tool[data-at="5"]')).toContainText("auth.rs");
  expect(await reads()).toEqual([2, 2, 3]);
});

test("a running turn shows its messages and call, folds when it ends, and stays open when a step was opened", async ({ page }) => {
  await openDesktop(page, false, { agent_open_running: null });
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: args.session });
      Reflect.set(window, "push", (status: string, entries: unknown[]) => channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: `${status}${entries.length}` }, page: { ...base, session: { ...(base.session as object), status }, entries, earlier: 0 }, modes: null, tasks: [] }));
      return new Promise<never>(() => {});
    };
  });
  await openExample(page);
  const push = (status: string, entries: unknown[]) => page.evaluate(([status, entries]) => (Reflect.get(window, "push") as (status: unknown, entries: unknown) => void)(status, entries), [status, entries]);
  const tool = (text: string) => ({ kind: "tool", text });
  const body = page.locator("#agbody");
  const first = [{ kind: "user", text: "Check the build" }, { kind: "agent", text: "Running the checks." }];
  await push("working", [...first, tool("make check [in_progress]")]);
  await expect(body).toContainText("Running the checks.");
  await expect(body).toContainText("make check");

  const ended = [...first, tool("make shot [completed]\n[image: image-ab]\n[image: image-cd]"), tool("make check [failed]"), { kind: "agent", text: "The build passes.\n[image: image-ab]" }];
  await push("idle", ended);
  await expect(body).toContainText("Running the checks.");
  await expect(body).toContainText("The build passes.");
  // The strip of hidden pictures leaves out the one the answer shows.
  await expect(page.locator(".dfoldpics img, .dfoldpics a, .dfoldpics .pics > *")).toHaveCount(1);
  await expect(body).not.toContainText("make shot");
  await expect(page.locator(".dcoderturn .hd")).toContainText("2 commands (1 failed)");

  const second = [...ended, { kind: "user", text: "Now lint" }, { kind: "agent", text: "Linting next." }, tool("make lint [in_progress]\nlinting")];
  await push("working", second);
  await expect(body).toContainText("Linting next.");
  await page.locator('.dcoderen.tool[data-at="7"]').click();
  const linted = [...second.slice(0, -1), tool("make lint [completed]\nlint ok"), { kind: "agent", text: "Lint is clean." }];
  await push("idle", linted);
  // The row the reader focused takes it at once, and keeps the turn open.
  await expect(body).toContainText("Lint is clean.");
  await expect(body).toContainText("Linting next.");
  await expect(body).toContainText("make lint");
  await expect(body).not.toContainText("make shot");

  // A selection holds the redraw back: the turn it is in does not fold once it goes.
  const third = [...linted, { kind: "user", text: "Now format" }, { kind: "agent", text: "Checked formatting." }, tool("make check-fmt [completed]"), { kind: "agent", text: "Formatting next." }, tool("make fmt [in_progress]")];
  await push("working", third);
  await body.getByText("Formatting next.").selectText();
  await push("idle", [...third.slice(0, -1), tool("make fmt [completed]")]);
  await frames(page, 3);
  await page.evaluate(() => getSelection()!.removeAllRanges());
  await expect(body).toContainText("Checked formatting.");
  await expect(body).toContainText("Formatting next.");
  const thirdHead = page.locator(".dcoderturn:not(.steps) button.hd").last();
  await expect(thirdHead).toHaveAttribute("aria-expanded", "true");
  await expect(body).toContainText("Ran 1 command");

  // Collapsing a turn that ended on commands hides the commands and keeps every agent message.
  await thirdHead.click();
  await expect(thirdHead).toHaveAttribute("aria-expanded", "false");
  await expect(body).toContainText("Checked formatting.");
  await expect(body).toContainText("Formatting next.");
  await expect(body).not.toContainText("Ran 1 command");
});

test("the view does not jump when a turn opens or ends, or a body arrives, and a turn being read stays open", async ({ page }) => {
  const fold = { kind: "Turn", len: 2, first: 7, ...calls(1), messages: 1, thoughts: 0, thought_ms: 0, folders: [], edited: null, started_at: 1000, ended_at: 1010 };
  const answer = Array.from({ length: 40 }, (_, i) => `Line ${i} of the answer`);
  const tool = (text: string) => ({ kind: "tool", text });
  const history = [{ kind: "user", text: "Check" }, { kind: "folded", text: "", fold }, blank, { kind: "agent", text: answer.join("\n\n"), html: answer.map(line => `<p>${line}</p>`).join("") }];
  await openDesktop(page, false, { agent_open_running: null });
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: args.session });
      Reflect.set(window, "push", (status: string, entries: unknown[]) => channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: `${status}${entries.length}` }, page: { ...base, session: { ...(base.session as object), status }, entries, earlier: 0 }, modes: null, tasks: [] }));
      return new Promise<never>(() => {});
    };
  });
  await openExample(page);
  const push = (status: string, entries: unknown[]) => page.evaluate(([status, entries]) => (Reflect.get(window, "push") as (status: unknown, entries: unknown) => void)(status, entries), [status, entries]);
  const body = page.locator("#agbody");
  const fromBottom = () => body.evaluate(node => Math.round(node.scrollHeight - node.clientHeight - node.scrollTop));
  const top = async (selector: string) => Math.round((await page.locator(selector).first().boundingBox())?.y ?? -1);
  const scroll = async (by: number) => { await body.hover(); await page.mouse.wheel(0, by); await frames(page, 3); };
  // A wheel moves the log some frames later, and the log takes that as a frame after.
  const toEnd = async () => { await scroll(20000); await expect.poll(fromBottom).toBe(0); await frames(page, 3); };

  const running = [...history, { kind: "user", text: "Now lint" }, { kind: "agent", text: "Linting next." }, tool("make lint [in_progress]")];
  await push("working", running);
  await expect(body).toContainText("make lint");

  // Opening a turn leaves its heading where it was.
  await scroll(-20000);
  const heading = ".dcoderturn button.hd";
  await expect(page.locator(heading).first()).toBeInViewport();
  const before = await top(heading);
  await page.evaluate(entries => window.__navigation.respond("agent_open", { at: 1, entries }), [{ kind: "agent", text: "The zebra flag was stale." }, call("make zebra [completed]", 7)]);
  await page.locator(heading).first().click();
  await expect(body).toContainText("The zebra flag was stale.");
  expect(await top(heading)).toBe(before);

  // A turn that ends out of sight folds and moves nothing.
  const ended = [...running.slice(0, -1), tool("make lint [completed]"), { kind: "agent", text: "Lint is clean." }];
  await push("idle", ended);
  await frames(page, 3);
  expect(await top(heading)).toBe(before);
  await toEnd();
  await expect(body).toContainText("Linting next.");
  await expect(body).toContainText("Lint is clean.");
  await expect(page.locator(".dcoderturn:not(.steps) button.hd").nth(1)).toHaveAttribute("aria-expanded", "false");

  // One the reader has scrolled up into stays open, and stays put.
  const again = [...ended, { kind: "user", text: "Now format" }, { kind: "agent", text: "Formatting next." }, tool("make fmt [in_progress]")];
  await push("working", again);
  await expect(body).toContainText("Formatting next.");
  await scroll(-80);
  // The log has taken the scroll once it offers the way back.
  await expect(page.locator("#agjump")).toBeVisible();
  const read = await top('[data-at="8"]');
  await push("idle", [...again.slice(0, -1), tool("make fmt [completed]"), { kind: "agent", text: "Formatted." }]);
  await expect(body).toContainText("Formatted.");
  await expect(body).toContainText("Formatting next.");
  await expect(page.locator(".dcoderturn:not(.steps) button.hd").nth(2)).toHaveAttribute("aria-expanded", "true");
  expect(await top('[data-at="8"]')).toBe(read);

  // A row opened at the end stays where it is as its body arrives, and new
  // messages leave it there until the reader is at the end again.
  const last = [...again.slice(0, -1), tool("make fmt [completed]"), { kind: "agent", text: "Formatted." }, { kind: "user", text: "Now test" }, call("make test [completed]", 9)];
  await push("working", last);
  await toEnd();
  const opened = '.dcoderen.tool[data-at="13"]';
  await page.evaluate(entry => { window.__navigation.respond("agent_open", { at: 13, entries: [entry] }); window.__navigation.holdNext("agent_open"); }, { kind: "tool", text: `make test [completed]\n${answer.join("\n")}`, tool: { name: "Bash", input: "{}", input_truncated: false, result: null, result_truncated: false, omitted: false, call: 9 } });
  const at = await top(opened);
  await page.locator(opened).click();
  await page.evaluate(() => window.__navigation.release("agent_open"));
  await expect(page.locator(opened)).toContainText("Line 39");
  await frames(page, 3);
  expect(await top(opened)).toBe(at);
  await push("working", [...last, { kind: "agent", text: "Tests passed." }]);
  await frames(page, 3);
  expect(await top(opened)).toBe(at);
  await toEnd();
  await push("working", [...last, { kind: "agent", text: "Tests passed." }, { kind: "agent", text: answer.join("\n\n") }]);
  await frames(page, 3);
  await expect.poll(fromBottom).toBe(0);

  // Retry at the end leaves the row where it is as well.
  const retried = [...last, call("make cover [completed]", 10)];
  await push("working", retried);
  await toEnd();
  const cover = '.dcoderen.tool[data-at="14"]';
  const row = page.locator(cover);
  await page.evaluate(entry => { window.__navigation.respond("agent_open", { at: 14, entries: [entry] }); window.__navigation.rejectOnce("agent_open"); }, { kind: "tool", text: `make cover [completed]\n${answer.join("\n")}`, tool: { name: "Bash", input: "{}", input_truncated: false, result: null, result_truncated: false, omitted: false, call: 10 } });
  await row.click();
  await expect(row).toContainText("Could not load the output.");
  await toEnd();
  const failed = await top(cover);
  await row.getByRole("button", { name: "Retry" }).click();
  await expect(row).toContainText("Line 39");
  await frames(page, 3);
  expect(await top(cover)).toBe(failed);

  // A running call opened in a chat that fits the window gets its body from the
  // follow, which leaves the reader at the end: new messages still show.
  const shipping = [{ kind: "user", text: "Now ship" }, call("make ship [in_progress]", 5)];
  await push("working", shipping);
  await expect(body).not.toContainText("Tests passed.");
  await page.locator('.dcoderen.tool[data-at="1"]').click();
  await expect(page.locator(".call-pending[data-loading]")).toBeVisible();
  shipping[1] = tool("make ship [in_progress]\nuploading");
  await push("working", shipping);
  await expect(body).toContainText("uploading");
  await push("working", [...shipping, { kind: "agent", text: answer.join("\n\n") }]);
  await expect(body).toContainText("Line 39");
  await expect.poll(fromBottom).toBe(0);

  // Back at the end while a body is still on the way, the reader follows on too.
  const waiting = [...shipping, { kind: "agent", text: answer.join("\n\n") }, call("make tag [in_progress]", 6)];
  await push("working", waiting);
  await page.locator('.dcoderen.tool[data-at="3"]').click();
  await toEnd();
  for (const text of ["Tagging.", "Still tagging."]) {
    waiting.push({ kind: "agent", text: `${text}\n\n${answer.join("\n\n")}` });
    await push("working", waiting);
    await expect(body).toContainText(text);
    await expect.poll(fromBottom).toBe(0);
  }
});

test("a group of steps stays collapsed in main chat with its live row, expands to grouped snake_case tools and cwd-relative paths, and folds via Hide steps", async ({ page }) => {
  const entries = [
    { kind: "user", text: "Fix it" },
    { kind: "tool", text: "read_file: /srv/project/src/a.ts [completed]" },
    { kind: "tool", text: "read_file: /srv/project/src/b.ts [completed]" },
    { kind: "tool", text: "Edit: /srv/project/src/login.ts [completed]\n[diff] src/login.ts +2 -1\n-a\n+b\n+c" },
    { kind: "tool", text: "run_command: npm test [completed]" },
    { kind: "tool", text: "Bash: npm run lint [in_progress]" },
  ];
  await openDesktop(page, false, { agent_view: { session: { status: "working" }, entries } });
  await openExample(page, { status: "working" });
  const head = page.locator('.dcoderturn.steps button.hd[data-turn="1"]');
  const run = page.locator('button[data-run="1"]');
  const hide = page.locator(".dprogress-collapse[data-collapse]");
  await expect(head).toHaveAttribute("aria-expanded", "false");
  await expect(head).toContainText("Edited src/login.ts +2 -1, ran 1 command");
  await expect(run).toHaveCount(0);
  await expect(hide).toHaveCount(0);
  await expect(page.locator(".dcoderen.tool.running")).toContainText("npm run lint");
  await expect(page.locator(".dlive")).toHaveCount(0);

  // Expanding shows grouped snake_case reads, cwd-relative paths, and the inline Hide steps control.
  await head.click();
  await expect(head).toHaveAttribute("aria-expanded", "true");
  await expect(run).toContainText("Read 2 files");
  await expect(hide).toHaveText("Hide steps");
  await run.click();
  await expect(page.locator('.dcoderen.tool[data-row="1"] .tt')).toHaveText("src/a.ts");
  await expect(page.locator('.dcoderen.tool[data-row="3"] .tt')).toHaveText("src/login.ts");

  // Hide steps folds the prior steps back and returns focus to the summary header.
  await hide.click();
  await expect(head).toHaveAttribute("aria-expanded", "false");
  await expect(head).toBeFocused();
  await expect(run).toHaveCount(0);
  await expect(hide).toHaveCount(0);
  await expect(page.locator(".dcoderen.tool.running")).toContainText("npm run lint");
});
