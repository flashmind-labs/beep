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
