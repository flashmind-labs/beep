import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test("Escape returns from a nested page before closing Settings", async ({ page }) => {
  await openDesktop(page, false, { settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, list_machines: [] });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  const nav = settings.getByRole("navigation", { name: "Settings pages" });
  await expect(nav.getByRole("button", { name: "Agents", exact: true })).toBeVisible();
  await nav.getByRole("button", { name: "Agents", exact: true }).click();
  await settings.getByRole("tab", { name: "Configuration", exact: true }).click();
  await settings.locator('#set-agent-overview [data-sub="agent:codex"]').click();
  await expect(settings.getByRole("button", { name: "Back to Agents" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(settings).toBeVisible();
  await expect(nav.getByRole("button", { name: "Agents", exact: true })).toHaveAttribute("aria-current", "true");
  await page.keyboard.press("Escape");
  await expect(settings).toHaveCount(0);
});

test("Settings load failure replaces the placeholder and can recover in the same dialog", async ({ page }) => {
  await openDesktop(page, false, { settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, list_machines: [], dictation_settings_get: { enabled: false, model: null } });
  await page.evaluate(() => window.__navigation.rejectOnce("settings"));
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await expect(settings.locator(".derr")).toContainText("Requested test failure");
  await expect(settings.locator(".dset-nav")).toHaveCount(0);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(settings.getByRole("navigation", { name: "Settings pages" })).toBeVisible();
  await expect(settings.locator(".derr")).toHaveCount(0);
  await expect(settings.locator(".dset-nav")).toHaveCount(1);
});

test("Settings search opens the first page it finds on Enter", async ({ page }) => {
  await openDesktop(page, false, { settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, list_machines: [] });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  const nav = settings.getByRole("navigation", { name: "Settings pages" });
  const search = nav.getByRole("searchbox", { name: "Search settings" });
  await expect(search).toBeFocused();
  await search.fill("skil");
  await expect(nav.getByRole("button")).toHaveText(["Skills", /^Sync coding agent skills/]);
  await page.keyboard.press("Enter");
  await expect(nav.getByRole("button", { name: "Skills", exact: true })).toHaveAttribute("aria-current", "true");
  await expect(search).toHaveValue("");
  await nav.getByRole("button", { name: "Skills", exact: true }).focus();
  await page.keyboard.press("/");
  await expect(search).toBeFocused();
  await search.fill("codex");
  await nav.getByRole("button", { name: /Codex/ }).click();
  await expect(settings.getByRole("button", { name: "Back to Agents" })).toBeVisible();
});
