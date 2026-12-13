import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const count = (page: Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).length, command);

test("the Voice button opens and closes the voice window", async ({ page }) => {
  await openDesktop(page);
  const button = page.getByRole("button", { name: "Voice" });
  await button.click();
  await expect.poll(() => count(page, "voice_orb_open")).toBe(1);

  await page.evaluate(() => window.__navigation.emit("voice-orb", true));
  await expect(button).toHaveAttribute("aria-pressed", "true");
  await button.click();
  await expect.poll(() => count(page, "voice_orb_close")).toBe(1);
});

test("with the window shown, Esc leaves the call alone", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(() => window.__navigation.emit("voice-orb", true));
  await expect(page.getByRole("button", { name: "Voice" })).toHaveAttribute("aria-pressed", "true");

  await page.keyboard.press("Escape");
  expect(await count(page, "voice_orb_close")).toBe(0);
});
