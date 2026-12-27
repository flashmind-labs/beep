import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const responses = { settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, mac_control: { id: "one", name: "build-box", enabled: true, status: "connected", error: null, permissions: { screen_recording: false, accessibility: false } }, list_machines: [] };
test("System theme adapts between chosen dark and light skins with system preferences", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Appearance", exact: true }).click();

  const toggle = settings.getByRole("switch", { name: "System theme" });
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(settings.locator('[data-skin-pick="calm"]')).toHaveAttribute("aria-pressed", "true");
  await expect(settings.locator('[data-skin-pick="paper"]')).toHaveAttribute("aria-pressed", "false");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(settings).toContainText("Switches between Calm and Light with the system appearance");
  await expect(settings.locator('[data-skin-pick="calm"]')).toHaveAttribute("aria-pressed", "true");
  await expect(settings.locator('[data-skin-pick="paper"]')).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBeNull();

  await page.emulateMedia({ colorScheme: "light" });
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBe("paper");

  await settings.locator('[data-skin-pick="warm"]').click();
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(settings.locator('[data-skin-pick="warm"]')).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBe("warm");
  await expect(settings).toContainText("Switches between Calm and Warm with the system appearance");

  await settings.locator('[data-skin-pick="tokyo"]').click();
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(settings.locator('[data-skin-pick="tokyo"]')).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBe("warm");
  await expect(settings).toContainText("Switches between Tokyo Night and Warm with the system appearance");

  await page.emulateMedia({ colorScheme: "dark" });
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBe("tokyo");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  expect(await page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBe("tokyo");
  await expect(settings.locator('[data-skin-pick="tokyo"]')).toHaveAttribute("aria-pressed", "true");
  await expect(settings.locator('[data-skin-pick="warm"]')).toHaveAttribute("aria-pressed", "false");
});

test("Session panel layout in Appearance moves the open panel, applies to new sessions, and keeps per-session overrides", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 960 });
  const makeSession = (id: string, title: string) => ({
    kind: "agent" as const,
    machine_id: "build-box",
    machine_name: "build-box",
    id,
    agent: "codex",
    title,
    cwd: "/srv/project",
    status: "working",
    doing: null,
    started_at: 1,
    last_activity: 1,
    external: false,
  });

  await openDesktop(page, false, responses);
  const openAppearance = async () => {
    await page.keyboard.press("Meta+Comma");
    const settings = page.getByRole("dialog", { name: "Settings" });
    await settings.getByRole("button", { name: "Appearance", exact: true }).click();
    return settings;
  };
  await page.evaluate(agent => window.__navigation.open({ agent }), makeSession("pane-one", "First session"));
  const rightPane = page.locator("#agpane-right");
  const bottomPane = page.locator("#agpane-bottom");
  await expect(rightPane).toBeVisible();
  await expect(bottomPane).toBeHidden();

  const settings = await openAppearance();
  const group = settings.getByRole("radiogroup", { name: "Session panel layout" });
  await expect(group.getByRole("radio", { name: "Right" })).toHaveAttribute("aria-checked", "true");
  await group.getByRole("radio", { name: "Bottom" }).click();
  await expect(group.getByRole("radio", { name: "Bottom" })).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("Escape");

  // Open session moved to the bottom immediately and persisted the default preference.
  await expect(bottomPane).toBeVisible();
  await expect(rightPane).toBeHidden();
  expect(await page.evaluate(() => window.__navigation.storage()["beep.layout.pane"])).toBe("bottom");

  // Moving this session manually to the right overrides only this session.
  await bottomPane.locator('[data-pact="dock"]').click();
  await expect(rightPane).toBeVisible();
  await expect(bottomPane).toBeHidden();

  // A new session still follows the Appearance default (bottom).
  await page.evaluate(agent => window.__navigation.open({ agent }), makeSession("pane-two", "Second session"));
  await expect(bottomPane).toBeVisible();
  await expect(rightPane).toBeHidden();

  // Returning to the overridden session preserves its right dock.
  await page.evaluate(agent => window.__navigation.open({ agent }), makeSession("pane-one", "First session"));
  await expect(rightPane).toBeVisible();
  await expect(bottomPane).toBeHidden();

  // Switching Appearance back to Right moves the open session back to the right.
  const reopened = await openAppearance();
  await reopened.getByRole("radiogroup", { name: "Session panel layout" }).getByRole("radio", { name: "Right" }).click();
  await page.keyboard.press("Escape");
  await expect(rightPane).toBeVisible();
  await expect(bottomPane).toBeHidden();

  // And the non-overridden session now follows Right again.
  await page.evaluate(agent => window.__navigation.open({ agent }), makeSession("pane-two", "Second session"));
  await expect(rightPane).toBeVisible();
  await expect(bottomPane).toBeHidden();
});
