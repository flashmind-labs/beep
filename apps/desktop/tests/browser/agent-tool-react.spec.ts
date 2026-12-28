import { expect, test } from "@playwright/test";
import { openDesktop, openExample } from "./harness.ts";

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
      channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: "slim" }, page: { ...base, session: { ...(base.session as object), status: "working" }, entries, earlier: 0 }, modes: null, tasks: [] });
      return new Promise<never>((_, reject) => { Reflect.set(window, "dropFollow", () => reject(new Error("link dropped"))); });
    };
  }, [{ kind: "user", text: "Check" }, tool("Read notes.md [completed]", 7, "Read"), tool("cargo test [completed]", 9, "Bash"), tool("sleep 60 [in_progress]", 11, "Bash")]);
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
  await row(3).locator(".vb").click();
  await expect.poll(async () => (await calls("agent_open_running")).map(args => args.at)).toEqual([[3], []]);
  expect(await calls("agent_open")).toHaveLength(3);

  // A running call says so when its link drops, and the reconnect asks for it again by itself.
  await row(3).locator(".vb").click();
  await page.evaluate(() => { window.__navigation.hold("agent_view"); (Reflect.get(window, "dropFollow") as () => void)(); });
  await expect(row(3)).toContainText("This machine is offline.");
  await expect(row(3).getByRole("button", { name: "Retry" })).toHaveCount(0);
});
