import { expect, test, type Page } from "@playwright/test";
import { openVoice } from "./harness.ts";

const calls = (page: Page) => page.evaluate(() => window.__navigation.calls());
const called = async (page: Page, command: string) => (await calls(page)).some(call => call.command === command);

test("a missing key shows how to add it and Open Keys goes to Settings", async ({ page }) => {
  await openVoice(page, { events: [{ kind: "missing_key", provider: "openai" }], failure: "Add your OpenAI API key in Settings first." });
  const card = page.getByRole("dialog", { name: "Voice" });
  await expect(card.getByText("Add an OpenAI key in Settings.")).toBeVisible();
  expect(await card.ariaSnapshot()).toMatchSnapshot("voice-missing-key.txt");
  await card.getByRole("button", { name: "Open Keys" }).click();
  await expect.poll(() => called(page, "voice_orb_keys")).toBe(true);
});

test("a live session shows what is heard and End closes the window", async ({ page }) => {
  await openVoice(page, { events: [{ kind: "ready" }, { kind: "user_text", text: "how is beep doing", done: true }], failure: null });
  const card = page.getByRole("dialog", { name: "Voice" });
  await expect(card.getByText("how is beep doing")).toBeVisible();
  await expect(card.getByText("Listening")).toBeVisible();
  expect(await card.ariaSnapshot()).toMatchSnapshot("voice-listening.txt");
  await card.getByRole("button", { name: "End" }).click();
  await expect.poll(() => called(page, "voice_stop")).toBe(true);
  await expect.poll(() => called(page, "voice_orb_close")).toBe(true);
});

test("direct Beep tools run through voice_tool_run and return their result", async ({ page }) => {
  await openVoice(page, { events: [{ kind: "ready" }], failure: null }, { voice_tool_run: "2 sessions: alpha, beta" });
  await expect(page.getByRole("dialog", { name: "Voice" }).getByText("Listening")).toBeVisible();

  await page.evaluate(() => window.__voiceChannel.onmessage({ kind: "tool_call", callId: "call-direct", name: "list_sessions", arguments: { project: "alpha" } }));
  await expect.poll(async () => (await calls(page)).some(call => call.command === "voice_tool_run" && call.args.name === "list_sessions")).toBe(true);
  await expect.poll(async () => (await calls(page)).some(call => call.command === "voice_tool_result" && call.args.callId === "call-direct" && call.args.output === "2 sessions: alpha, beta")).toBe(true);
});
