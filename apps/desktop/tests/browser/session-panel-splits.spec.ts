import { expect, test } from "@playwright/test";
import type { Locator, Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const session = {
  kind: "agent" as const,
  machine_id: "build-box",
  machine_name: "build-box",
  id: "notice-one",
  agent: "codex",
  title: "Split panels session",
  cwd: "/srv/project",
  status: "working",
  doing: null,
  started_at: 1,
  last_activity: 1,
  external: false,
};

/// Presses `tab` and drags it to `to` until `sign` shows, still held: the panes
/// may move into place under the first try.
async function drag(page: Page, tab: Locator, to: () => Promise<{ x: number; y: number }>, sign: Locator) {
  await expect(async () => {
    await page.mouse.up();
    const box = await tab.boundingBox();
    if (!box) throw new Error("the tab is not drawn");
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    const { x, y } = await to();
    await page.mouse.move(x, y, { steps: 8 });
    await expect(sign).toBeVisible({ timeout: 300 });
  }).toPass();
}

/// A point of `pane`, as shares of its width and height.
const at = (pane: Locator, across: number, down: number) => async () => {
  const box = await pane.boundingBox();
  if (!box) throw new Error("the pane is not drawn");
  return { x: box.x + box.width * across, y: box.y + box.height * down };
};

test("dragging tabs splits the right column vertically, docks below chat, and collapses empty panes", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 960 });
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.stack ?? error.message));

  await openDesktop(page, true);
  await page.evaluate(agent => window.__navigation.open({ agent }), session);

  const rightPane = page.locator("#agpane-right");
  const rightBottomPane = page.locator("#agpane-rightBottom");
  const bottomPane = page.locator("#agpane-bottom");
  await expect(rightPane).toBeVisible();
  await expect(rightBottomPane).toBeHidden();
  await expect(bottomPane).toBeHidden();

  // Drag Changes into the lower half of #agpane-right -> Files stays on top, Changes splits to bottom right.
  const changesInRight = rightPane.getByRole("tab", { name: "Changes", exact: true });
  await drag(page, changesInRight, at(rightPane, 0.5, 0.78), page.locator("#agdropzone"));
  await expect(page.locator("#agdropzone")).toContainText("Split at bottom right");
  await page.mouse.up();

  await expect(rightPane.getByRole("tab", { name: "Files", exact: true })).toBeVisible();
  await expect(rightBottomPane).toBeVisible();
  await expect(rightBottomPane.getByRole("tab", { name: "Changes", exact: true })).toHaveAttribute("aria-selected", "true");

  const topRect = await rightPane.boundingBox();
  const botRect = await rightBottomPane.boundingBox();
  expect(topRect && botRect && topRect.y + topRect.height <= botRect.y).toBe(true);

  // Resize rightBottom via keyboard on #agdiv-rightBottom, then double-click to reset.
  const initialHeight = (await rightBottomPane.boundingBox())!.height;
  await page.locator("#agdiv-rightBottom").focus();
  await page.keyboard.press("ArrowUp");
  await expect.poll(async () => (await rightBottomPane.boundingBox())?.height ?? 0).toBeGreaterThan(initialHeight);
  await page.locator("#agdiv-rightBottom").dblclick();
  await expect.poll(async () => Math.abs(((await rightBottomPane.boundingBox())?.height ?? 0) - initialHeight)).toBeLessThan(4);

  // Drag Changes over the lower half of #agconv -> docks below chat, and #agpane-rightBottom collapses.
  const changesInRBot = rightBottomPane.getByRole("tab", { name: "Changes", exact: true });
  const rbotTabBox = await changesInRBot.boundingBox();
  const convBox = await page.locator("#agconv").boundingBox();
  expect(rbotTabBox).not.toBeNull();
  expect(convBox).not.toBeNull();
  if (!rbotTabBox || !convBox) return;

  await page.mouse.move(rbotTabBox.x + rbotTabBox.width / 2, rbotTabBox.y + rbotTabBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(convBox.x + convBox.width * 0.45, convBox.y + convBox.height * 0.72, { steps: 10 });
  await expect(page.locator("#agdropzone")).toContainText("Dock below conversation");
  await page.mouse.up();

  await expect(rightBottomPane).toBeHidden();
  await expect(bottomPane).toBeVisible();
  await expect(bottomPane.getByRole("tab", { name: "Changes", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(rightPane.getByRole("tab", { name: "Files", exact: true })).toBeVisible();

  for (const [arrow, pane, other] of [["ArrowRight", rightPane, bottomPane], ["ArrowDown", bottomPane, rightPane]] as const) {
    await page.keyboard.press("Meta+j");
    await page.keyboard.press(arrow);
    await expect(pane).toBeHidden();
    await expect(other).toBeVisible();
    await page.keyboard.press("Meta+j");
    await page.keyboard.press(arrow);
    await expect(pane).toBeVisible();
  }

  expect(errors).toEqual([]);
});
