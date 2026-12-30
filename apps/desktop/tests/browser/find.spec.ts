import { expect, test } from "@playwright/test";
import { openDesktop, openExample } from "./harness.ts";

test("Find overlays the conversation without moving messages", async ({ page }, info) => {
  await openDesktop(page, true);
  await openExample(page, { title: "First notification" });
  const body = page.locator("#agbody");
  await expect(page.locator("#agtitle")).toHaveText("First notification");
  await page.locator("#agtitle").click();
  await body.evaluate(node => {
    for (let i = 0; i < 80; i++) {
      const message = document.createElement("p");
      message.textContent = `Example message ${i}`;
      node.append(message);
    }

    node.scrollTop = 400;
  });
  const metrics = () => body.evaluate(node => ({
    top: node.getBoundingClientRect().top, height: node.clientHeight, scroll: node.scrollTop,
  }));
  const before = await metrics();
  await page.keyboard.press(info.project.name === "Windows" ? "Control+f" : "Meta+f");
  const bar = page.getByRole("search", { name: "Search conversation" });
  await expect(bar.getByRole("textbox")).toBeFocused();
  expect(await metrics()).toEqual(before);
  expect(await bar.evaluate(node => {
    const rect = node.getBoundingClientRect();
    return node.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2));
  })).toBe(true);
  const barBox = await bar.boundingBox();
  const bodyBox = await body.boundingBox();
  expect(barBox).not.toBeNull();
  expect(bodyBox).not.toBeNull();

  if (barBox && bodyBox) {
    expect(barBox.y).toBeGreaterThanOrEqual(bodyBox.y);
    expect(barBox.y + barBox.height).toBeLessThan(bodyBox.y + bodyBox.height);
    expect(barBox.x).toBeGreaterThanOrEqual(bodyBox.x);
    expect(barBox.x + barBox.width).toBeLessThanOrEqual(bodyBox.x + bodyBox.width);
  }

  await page.keyboard.press("Escape");
  await expect(bar).toHaveCount(0);
  await expect(page.locator(".chat-find-layer")).toHaveCount(0);
  expect(await metrics()).toEqual(before);
});

test("Find reads folded messages and highlights them in the collapsed turn", async ({ page }, info) => {
  const none = { calls: 0, files: 0, failed: 0 };
  const fold = { kind: "Turn", len: 2, first: 0, commands: none, edits: none, reads: none, searches: none, web: none, beep: none, mcp: none, other: none, messages: 1, thoughts: 1, thought_ms: 0, folders: [], edited: null, started_at: null, ended_at: null };
  await openDesktop(page, false, {
    agent_view: { session: { status: "idle" }, entries: [{ kind: "user", text: "Check" }, { kind: "folded", text: "", fold }, { kind: "folded", text: "" }, { kind: "agent", text: "All good." }] },
    agent_open: { at: 1, entries: [{ kind: "agent", text: "The zebra flag was stale." }, { kind: "thought", text: "Done" }] },
  });
  await openExample(page, { status: "idle" });
  const body = page.locator("#agbody");
  await expect(body).toContainText("All good.");
  await expect(body).not.toContainText("zebra");
  const find = info.project.name === "Windows" ? "Control+f" : "Meta+f";
  const bar = page.getByRole("search", { name: "Search conversation" });
  // Messages that could not be read are not called missing.
  await page.evaluate(() => window.__navigation.rejectOnce("agent_open"));
  await page.keyboard.press(find);
  await bar.getByRole("textbox").fill("zebra");
  await expect(bar).toContainText("Could not load older messages");
  await page.keyboard.press("Escape");

  // Matches among what was read do not hide that some was not.
  await page.evaluate(() => window.__navigation.rejectOnce("agent_open"));
  await page.keyboard.press(find);
  await bar.getByRole("textbox").fill("All good");
  await expect(bar).toContainText("1 of 1 · Could not load older messages");
  await page.keyboard.press("Escape");

  // A match that already shows opens nothing.
  await page.keyboard.press(find);
  await bar.getByRole("textbox").fill("All good");
  await expect(bar).toContainText("1 of 1");
  await expect(page.getByRole("button", { name: "Worked" })).toHaveAttribute("aria-expanded", "false");
  await bar.getByRole("textbox").fill("zebra");
  await expect(bar).toContainText("1 of 1");
  await expect(body.locator("mark.chat-match.current")).toHaveText("zebra");
  await expect(page.getByRole("button", { name: "Worked" })).toHaveAttribute("aria-expanded", "false");
});

test("Find reads the folds again when the chat was read anew meanwhile", async ({ page }, info) => {
  const none = { calls: 0, files: 0, failed: 0 };
  const chat = (messages: number) => ({ session: { status: "idle" }, entries: [{ kind: "user", text: "Check" }, { kind: "folded", text: "", fold: { kind: "Turn", len: 2, first: 0, commands: none, edits: none, reads: none, searches: none, web: none, beep: none, mcp: none, other: none, messages, thoughts: 1, thought_ms: 0, folders: [], edited: null, started_at: null, ended_at: null } }, { kind: "folded", text: "" }, { kind: "agent", text: "All good." }] });
  await openDesktop(page, false, { agent_view: chat(1), agent_open: { at: 1, entries: [{ kind: "agent", text: "The zebra flag was stale." }, { kind: "thought", text: "Done" }] } });
  await openExample(page, { status: "idle" });
  await expect(page.locator("#agbody")).toContainText("All good.");
  // The read of the fold says its rows moved, and the chat read anew holds another fold.
  await page.evaluate(anew => {
    const invoke = window.__TAURI__.core.invoke;
    let moved = false;
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command !== "agent_open" || moved) return invoke<T>(command, args);
      moved = true;
      window.__navigation.respond("agent_view", anew);
      throw { kind: "moved" };
    };
  }, chat(2));
  await page.keyboard.press(info.project.name === "Windows" ? "Control+f" : "Meta+f");
  const bar = page.getByRole("search", { name: "Search conversation" });
  await bar.getByRole("textbox").fill("zebra");
  await expect(bar).toContainText("1 of 1");
});
