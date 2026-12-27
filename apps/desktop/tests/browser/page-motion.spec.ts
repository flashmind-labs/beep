import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";
import type { CenterTarget } from "../../src/stores/project/projectwindow.ts";

/// Runs `step` and returns where the page animation it started begins: "fade" when it fades in place.
function motionOf(page: Page, step: CenterTarget | "back"): Promise<string | null> {
  return page.evaluate(async step => {
    const before = new Set(document.getAnimations());
    if (step === "back") document.querySelector<HTMLElement>(".mb-back")?.click();
    else window.__navigation.open(step);
    // Navigation lands a moment later: within ten frames, or the page does not animate.
    for (let i = 0; i < 10; i++) {
      await new Promise(done => requestAnimationFrame(done));
      const frame = document.getAnimations().flatMap(a => !before.has(a) && a.effect instanceof KeyframeEffect && a.effect.target?.matches(".cc-box") ? [a.effect.getKeyframes()[0]] : []).at(-1);
      if (frame) return typeof frame.transform === "string" ? frame.transform : "fade";
    }
    return null;
  }, step);
}

test("phone pages slide in, slide back on Back, and fade between tabs", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page);
  await expect(page.locator("body")).toHaveClass(/mobile/);
  expect(await motionOf(page, "terminals")).toBe("fade");
  expect(await motionOf(page, "instructions")).toBe("translateX(28%)");
  await expect(page.locator(".mb-back")).toBeVisible();
  expect(await motionOf(page, "back")).toBe("translateX(-22%)");
});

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

  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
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
