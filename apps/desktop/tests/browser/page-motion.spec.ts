import { expect, test } from "@playwright/test";
import { openDesktop, openExample } from "./harness.ts";

test("shortcut overlays snap open with no animation while menus scale in and fade under reduce motion", async ({ page }, testInfo) => {
  await openDesktop(page, true);
  const modifier = testInfo.project.name === "Windows" ? "Control" : "Meta";

  await page.keyboard.press(`${modifier}+/`);
  await expect(page.locator(".ks-sheet")).toBeVisible();
  expect(await page.evaluate(() => [
    getComputedStyle(document.querySelector(".am-scrim")!).animationName,
    getComputedStyle(document.querySelector(".ks-sheet")!).animationName,
  ])).toEqual(["none", "none"]);
  await page.keyboard.press("Escape");

  await page.locator(".cc-side .cc-grp.projects .cc-chat .open").first().click({ button: "right" });
  await expect(page.locator(".cc-menu")).toBeVisible();
  expect(await page.locator(".cc-menu").evaluate(el => getComputedStyle(el).animationName)).toBe("pop-in");
  await page.keyboard.press("Escape");

  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.locator(".cc-side .cc-grp.projects .cc-chat .open").first().click({ button: "right" });
  await expect(page.locator(".cc-menu")).toBeVisible();
  expect(await page.locator(".cc-menu").evaluate(el => getComputedStyle(el).animationName)).toBe("dover");
  await page.keyboard.press("Escape");
  await page.emulateMedia({ reducedMotion: "no-preference" });

  await openExample(page, { title: "First notification" });
  await page.keyboard.down("Alt");
  await page.keyboard.press("Tab");
  await expect(page.locator(".conversation-switcher")).toBeVisible();
  expect(await page.evaluate(() => [
    getComputedStyle(document.querySelector(".conversation-scrim")!).animationName,
    getComputedStyle(document.querySelector(".conversation-switcher")!).animationName,
  ])).toEqual(["none", "none"]);
  await page.keyboard.press("Escape");
  await page.keyboard.up("Alt");
});
