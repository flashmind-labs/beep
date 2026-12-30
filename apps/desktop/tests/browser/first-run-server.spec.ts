import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

/// What `beep-web` can do: it hosts work, and its page runs somewhere else.
const server = { local_host: true, metrics_recording: false, autostart: false, image_clipboard: false, desktop_control: false, option_taps: false, native_files: false, syncthing: false, plugins: true, forwards: false, app_window: false, own_window: false, notices: false, voice: false, reports: false, login_sessions: true, assistants: false, auto_projects: false };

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

test("a server that is alone offers to link the user's desktop, until another machine is linked", async ({ page }) => {
  const web = { id: "web", name: "web-box", online: true, agents: 0, connecting: false, stats: null, gpus: [], apps: [], capabilities: [] };
  const home = { machines: [web], projects: [], running: [], needs_you: [] };
  await openDesktop(page, false, { build_capabilities: server, list_machines: [web], center_home: home });
  const link = page.getByRole("button", { name: "Link your desktop" });
  // On Home and in the left panel.
  await expect(link).toHaveCount(2);

  await link.first().click();
  const sheet = page.getByRole("dialog", { name: "Link your desktop" });
  await sheet.getByLabel("Desktop ticket").fill("ticket-one");
  await sheet.getByRole("button", { name: "Link" }).click();
  await expect(sheet).toHaveCount(0);
  expect(await joins(page)).toEqual(["ticket-one"]);

  await page.evaluate(next => {
    window.__navigation.respond("center_home", next);
    window.__navigation.notify("home");
  }, { ...home, machines: [web, { ...web, id: "laptop", name: "laptop" }] });
  await expect(link).toHaveCount(0);
});
