import { expect, test, type Locator, type Page } from "@playwright/test";
import { openWeb, PHONE_AGENT } from "./web-env.ts";

// Back is mostly a phone's gesture.
test.use({ viewport: { width: 390, height: 844 }, userAgent: PHONE_AGENT, hasTouch: true });

const title = (page: Page) => page.locator("#title");
const open = (page: Page, target: unknown) => page.evaluate(target => window.__navigation.open(target as Parameters<typeof window.__navigation.open>[0]), target);

/// The browser's own Back, which `goBack` cannot wait for where no page loads.
const back = async (page: Page) => {
  await page.evaluate(() => history.back());
  await page.waitForTimeout(400);
};

/// From the Projects page to `target`, open `thing`, then Back closes it and only the next leaves.
async function closes(page: Page, thing: () => Promise<Locator>) {
  const open = await thing();
  await expect(open).toBeVisible();
  const at = await title(page).textContent();
  await back(page);
  await expect(open).toBeHidden();
  await expect(title(page)).toHaveText(at ?? "");
}

/// A page of the app's behind the one the test looks at.
const behind = async (page: Page) => {
  await open(page, { projects: { project: null } });
  await expect(title(page)).toHaveText("Projects");
};

test("Back closes the shortcuts sheet, then leaves", async ({ page }) => {
  await openWeb(page);
  await behind(page);
  await open(page, "instructions");
  await closes(page, async () => {
    await page.keyboard.press("Meta+/");
    return page.getByRole("dialog", { name: "Keyboard shortcuts" });
  });
  await back(page);
  await expect(title(page)).toHaveText("Projects");
});

test("Back closes Add a machine over Settings, and leaves Settings", async ({ page }) => {
  await openWeb(page, { settings: { name: "web-box", version: "0.1.0" }, list_credentials: [], list_github_accounts: [] });
  await behind(page);
  await open(page, "settings");
  const sheet = page.getByRole("dialog", { name: "Settings" });
  await sheet.locator('[data-goto="machines"]').click();
  await closes(page, async () => {
    await sheet.getByRole("button", { name: "Add a machine" }).click();
    return page.getByRole("dialog", { name: "Add a machine" });
  });
  await expect(sheet).toBeVisible();
});

test("after a reload, one Back leaves a tab that has no earlier page", async ({ page }) => {
  await openWeb(page);
  await behind(page);
  await open(page, "instructions");
  await open(page, "terminals");
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await page.evaluate(() => history.back());
  await expect.poll(() => page.url()).not.toContain("center.html");
});

test("a Back the browser is slow to land is one page", async ({ page }) => {
  await openWeb(page);
  await behind(page);
  await open(page, "instructions");
  await open(page, "terminals");
  await page.evaluate(() => {
    const go = history.go.bind(history);
    history.go = delta => void setTimeout(go, 1500, delta);
  });
  await page.keyboard.press("Meta+[");
  await page.waitForTimeout(2500);
  await expect(title(page)).toHaveText("Instructions");
  await back(page);
  await expect(title(page)).toHaveText("Projects");
});
