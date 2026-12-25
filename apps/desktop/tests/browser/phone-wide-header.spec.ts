import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { openDesktop, seedUiStorage } from "./harness.ts";

// An unfolded phone: wide enough for the desktop layout, with a finger for a pointer.
test.use({ viewport: { width: 750, height: 832 }, hasTouch: true });

const agent = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "claude", title: "Check the build on every machine", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false };
const plan = (name: string, windows: [number, number, string | null][]) => ({ agent: name, account: null, plan: null, machine_name: "build-box", as_of: 0, credits: [], windows: windows.map(([minutes, used_percent, scope]) => ({ minutes, used_percent, resets_at: null, scope })) });
const period = { total: { cost_usd: 2 }, tokens: 0, projects: [], harnesses: [] };
const usage = { today: period, week: period, month: period, limits: [
  plan("claude", [[300, 24, null], [10_080, 40, null], [10_080, 2, "Fable"]]),
  plan("codex", [[10_080, 51, null]]),
  plan("agy", [[300, 0, "Gemini Models"], [10_080, 4, "Gemini Models"]]),
] };

async function openSession(page: Page, sidebar: string | null) {
  await page.addInitScript(() => { Object.assign(window, { __BEEP_PHONE__: true }); });
  if (sidebar) await seedUiStorage(page, { "beep.sideWidth": sidebar });
  await openDesktop(page, true, { usage_get: usage, mobile_paired: true });
  await page.evaluate(session => window.__navigation.open({ agent: session }), agent);
  await expect(page.locator("#agfield")).toBeVisible();
  await page.evaluate(() => window.__navigation.sessionUsage("notice-one", { context: { used: 290_000, size: 1_000_000 }, tokens: 37_600_000, cost_usd: 22.13 }));
  await expect(page.locator("#aguse")).not.toBeEmpty();
}

for (const sidebar of [null, "300"]) {
  test(`usage fits beside the session title on an unfolded phone, sidebar ${sidebar ?? "as it starts"}`, async ({ page }) => {
    await openSession(page, sidebar);
    const shots = process.env.HEADER_SHOTS;
    if (shots) await page.screenshot({ path: `${shots}/closed-${sidebar}.png` });

    const boxes = await page.evaluate(() => [".ag-head .tt b", "#agstate", ".cc-top .vo-btn", ".us-pill", ".nt-bell"].flatMap(selector => {
      const r = document.querySelector(selector)?.getBoundingClientRect();
      return r && r.width > 0 ? [{ selector, left: r.left, right: r.right, width: r.width }] : [];
    }));
    await page.locator(".us-pill").click();
    const pop = await page.getByRole("dialog", { name: "Plan usage and cost" }).boundingBox();
    if (shots) await page.screenshot({ path: `${shots}/open-${sidebar}.png` });

    for (const [i, a] of boxes.entries()) for (const b of boxes.slice(i + 1)) expect(a.right <= b.left + 0.5 || b.right <= a.left + 0.5, `${a.selector} overlaps ${b.selector}`).toBe(true);
    expect(boxes.find(box => box.selector.endsWith(".tt b"))?.width ?? 0).toBeGreaterThan(80);
    expect(await page.locator(".us-pill").evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    expect(pop?.x ?? -1).toBeGreaterThanOrEqual(0);
    expect((pop?.x ?? 0) + (pop?.width ?? 0)).toBeLessThanOrEqual(750);
  });
}

test("a finger drags the sidebar's edge, and a touch the browser takes over leaves it alone", async ({ page }) => {
  await openSession(page, null);
  const width = async () => Math.round((await page.locator("#side").boundingBox())?.width ?? 0);
  expect(await width()).toBe(180);
  // The grip sits on the edge it moves.
  const grip = await page.locator("#side-grip").boundingBox();
  expect(Math.abs((grip?.x ?? 0) + (grip?.width ?? 0) / 2 - 180)).toBeLessThanOrEqual(1);
  await expect(page.locator("#side-grip")).toHaveCSS("touch-action", "pan-y");

  // Real touches, so the browser decides between a drag and a scroll as it does on the phone.
  const cdp = await page.context().newCDPSession(page);
  const touch = (type: "touchStart" | "touchMove" | "touchEnd" | "touchCancel", x?: number) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: x === undefined ? [] : [{ x, y: 400 }] });
  const drag = async (to: number, end: "touchEnd" | "touchCancel") => {
    await touch("touchStart", 180);
    for (let x = 190; x <= to; x += 10) await touch("touchMove", x);
    await touch(end);
  };

  await drag(230, "touchCancel");
  await expect.poll(width).toBe(180);
  expect(await page.evaluate(() => window.__navigation.storage()["beep.sideWidth"])).toBeUndefined();

  await drag(230, "touchEnd");
  await expect.poll(width).toBe(230);
  expect(await page.evaluate(() => window.__navigation.storage()["beep.sideWidth"])).toBe("230");
});
