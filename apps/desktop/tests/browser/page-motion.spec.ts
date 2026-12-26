import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";
import type { CenterTarget } from "../../src/stores/project/projectwindow.ts";

/// Runs `step` and returns where the page animation it started begins: "fade" when it fades in place.
function motionOf(page: Page, step: CenterTarget | "back"): Promise<string | null> {
  return page.evaluate(async step => {
    if (step === "back") document.querySelector<HTMLElement>(".mb-back")?.click();
    else window.__navigation.open(step);
    // Navigation lands a moment later; each animation runs at least 160 ms.
    await new Promise(done => setTimeout(done, 30));
    const frame = document.getAnimations().flatMap(a => a.effect instanceof KeyframeEffect && a.effect.target?.matches(".cc-box") ? [a.effect.getKeyframes()[0]] : []).at(-1);
    if (!frame) return null;
    return typeof frame.transform === "string" ? frame.transform : "fade";
  }, step);
}

test("desktop pages fade in", async ({ page }) => {
  await openDesktop(page);
  expect(await motionOf(page, "instructions")).toBe("fade");
});

test("phone pages slide in, slide back on Back, and fade between tabs", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page);
  await expect(page.locator("body")).toHaveClass(/mobile/);
  expect(await motionOf(page, "terminals")).toBe("fade");
  expect(await motionOf(page, "instructions")).toBe("translateX(28%)");
  await expect(page.locator(".mb-back")).toBeVisible();
  expect(await motionOf(page, "back")).toBe("translateX(-22%)");
});

test("Reduce motion turns page animations off", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openDesktop(page);
  expect(await motionOf(page, "instructions")).toBeNull();
});

test("opening a session and going back capture only the card and the head", async ({ page }) => {
  // A captured page is painted again before the first frame, which stalls a heavy session.
  await page.addInitScript(() => {
    const start = document.startViewTransition.bind(document), moves: string[][] = [];
    Reflect.set(window, "moves", moves);
    document.startViewTransition = (update?: ViewTransitionUpdateCallback) => {
      const transition = start(update);
      void transition.ready.then(() => moves.push(document.getAnimations().flatMap(a => a.effect instanceof KeyframeEffect && a.effect.pseudoElement?.startsWith("::view-transition-group") ? [a.effect.pseudoElement] : [])));
      return transition;
    };
  });
  await openDesktop(page, true);
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  const card = page.locator(".bd-card:visible").filter({ hasText: "First notification" });
  const moves = () => page.evaluate(() => Reflect.get(window, "moves"));

  await card.click();
  await expect(page.locator("#agmsg")).toBeVisible();
  await expect.poll(moves).toEqual([["::view-transition-group(board-hero)"]]);
  await expect(page.locator("html")).not.toHaveAttribute("data-move");
  await page.keyboard.press("Escape");
  await expect(card).toBeVisible();
  await expect.poll(moves).toEqual([["::view-transition-group(board-hero)"], ["::view-transition-group(board-hero)"]]);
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

test("phone edge swipe goes back on a quick flick and ignores extra fingers", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page);
  await page.evaluate(() => window.__navigation.open("instructions"));
  await expect(page.locator(".mb-back")).toBeVisible();

  await page.evaluate(async () => {
    const touch = (id: number, x: number, y: number) => new Touch({ identifier: id, target: document.body, clientX: x, clientY: y });
    const fire = (type: string, touches: Touch[], changed: Touch[]) => {
      document.dispatchEvent(new TouchEvent(type, { bubbles: true, cancelable: true, touches, changedTouches: changed }));
    };
    const t0 = touch(1, 10, 220);
    fire("touchstart", [t0], [t0]);
    await new Promise(r => setTimeout(r, 16));
    const t1 = touch(1, 24, 220);
    fire("touchmove", [t1], [t1]);
    await new Promise(r => setTimeout(r, 20));
    const t2 = touch(1, 48, 220);
    fire("touchmove", [t2], [t2]);
    fire("touchend", [], [t2]);
  });
  await expect(page.locator(".mb-back")).toBeHidden();

  await page.evaluate(() => window.__navigation.open("instructions"));
  await expect(page.locator(".mb-back")).toBeVisible();

  await page.evaluate(async () => {
    const touch = (id: number, x: number, y: number) => new Touch({ identifier: id, target: document.body, clientX: x, clientY: y });
    const fire = (type: string, touches: Touch[], changed: Touch[]) => {
      document.dispatchEvent(new TouchEvent(type, { bubbles: true, cancelable: true, touches, changedTouches: changed }));
    };
    const p0 = touch(7, 8, 240);
    fire("touchstart", [p0], [p0]);
    const p1 = touch(7, 36, 240);
    fire("touchmove", [p1], [p1]);
    const extra = touch(8, 320, 400);
    fire("touchstart", [p1, extra], [extra]);
    fire("touchmove", [p1, touch(8, 20, 400)], [touch(8, 20, 400)]);
    fire("touchcancel", [p1], [extra]);
    const p2 = touch(7, 98, 240);
    fire("touchmove", [p2], [p2]);
    fire("touchend", [], [p2]);
  });
  await expect(page.locator(".mb-back")).toBeHidden();
});

test("sidebar grip ignores secondary touches and blocks resize variable inheritance", async ({ page }) => {
  await openDesktop(page);

  await page.evaluate(async () => {
    const grip = document.querySelector<HTMLElement>("#side-grip")!;
    grip.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerId: 1, pointerType: "touch", isPrimary: true, clientX: 300 }));
    grip.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerId: 2, pointerType: "touch", isPrimary: false, clientX: 300 }));
    grip.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, pointerId: 2, pointerType: "touch", isPrimary: false, clientX: 180 }));
    grip.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, pointerId: 2, pointerType: "touch", isPrimary: false, clientX: 180 }));
    grip.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, pointerId: 1, pointerType: "touch", isPrimary: true, clientX: 344 }));
    await new Promise(r => requestAnimationFrame(() => r(null)));
    grip.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, pointerId: 1, pointerType: "touch", isPrimary: true, clientX: 344 }));
  });
  await expect(page.locator("#side-grip")).toHaveAttribute("aria-valuenow", "344");
  expect(await page.evaluate(() => [
    getComputedStyle(document.querySelector(".cwin")!).getPropertyValue("--side-w").trim(),
    getComputedStyle(document.querySelector(".cc-side")!).getPropertyValue("--side-w").trim(),
  ])).toEqual(["344px", "300px"]);
});
