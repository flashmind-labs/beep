import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

/// What `beep-web` can do: it hosts work, and its page runs somewhere else.
const server = { local_host: true, metrics_recording: false, autostart: false, image_clipboard: false, desktop_control: false, option_taps: false, native_files: false, syncthing: false, plugins: false, forwards: false, app_window: false, voice: false, reports: false, login_sessions: true, auto_projects: false };
const PHONE_AGENT = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";

async function openAlone(page: Page) {
  await openDesktop(page, false, { build_capabilities: server, list_machines: [{ id: "web", name: "web-box", online: true }] });
  await page.evaluate(() => window.__navigation.setStorage("beep.firstRunDone", null));
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  return page.getByRole("dialog", { name: "First run" });
}

const joins = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "mesh_join").map(call => call.args?.ticket));

test("a server's first run offers to join the user's devices, and a failed join can be tried again", async ({ page }) => {
  const card = await openAlone(page);
  await expect(card.getByRole("button", { name: /^Start here/ })).toBeVisible();
  await card.getByRole("button", { name: /^Join your devices/ }).click();
  await expect(card).toContainText("Add a machine");

  await page.evaluate(() => window.__navigation.rejectOnce("mesh_join", "This ticket expired or was already used. Ask for a new one."));
  await card.getByLabel("Desktop ticket").fill("ticket-one");
  await card.getByRole("button", { name: "Link" }).click();
  await expect(card).toContainText("already used");

  await card.getByLabel("Desktop ticket").fill("ticket-two");
  await card.getByRole("button", { name: "Link" }).click();
  await expect(card).toHaveCount(0);
  expect(await joins(page)).toEqual(["ticket-one", "ticket-two"]);
});

test.describe("in a phone's browser", () => {
  test.use({ userAgent: PHONE_AGENT, viewport: { width: 390, height: 844 } });

  test("a server has a first run too", async ({ page }) => {
    const card = await openAlone(page);
    await expect(card.getByRole("button", { name: /^Join your devices/ })).toBeInViewport();
    await expect(card.getByRole("button", { name: /^Start here/ })).toBeInViewport();
  });
});

test("a server's settings do not offer to stop using it", async ({ page }) => {
  await openDesktop(page, false, { build_capabilities: server, settings: { name: "web-box", version: "0.1", autostart: false, agent_notices: false }, mac_control: { id: "web", name: "web-box", enabled: true, status: "connected", error: null, permissions: { screen_recording: false, accessibility: false }, always_on: true } });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "Settings" });
  await expect(sheet.getByRole("button", { name: "Machines", exact: true })).toBeVisible();
  await expect(sheet.getByRole("button", { name: "This computer", exact: true })).toHaveCount(0);
  await expect(sheet.getByRole("switch", { name: "Let Beep use this computer" })).toHaveCount(0);
});
