import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const capabilities = { local_host: true, metrics_recording: false, autostart: false, image_clipboard: false, desktop_control: false, option_taps: false, native_files: false, syncthing: false, plugins: false, forwards: false, auto_projects: true };
/// "build-box" is this device, as `mac_control` says it in the harness.
const names = ["elsewhere", "folder", "space", "held", "coming", "alone", "left"];
const projects = names.map(name => ({ name: `example/${name}`, url: "", machine_id: name === "alone" || name === "left" ? "build-box" : "gpu-box", machine_name: name === "alone" || name === "left" ? "Build box" : "gpu-box", folder: `/srv/${name}`, cloned: true }));
const state = {
  automatic: true,
  adding: "example/coming",
  waiting: {
    "example/folder": { state: "needs_folder" },
    "example/space": { state: "low_space" },
    "example/held": { state: "sync_off", detail: "gpu-box" },
    "example/alone": { state: "no_device" },
    "example/left": { state: "not_syncing" },
  },
};
const open = async (page: Page, responses: Record<string, unknown> = {}) => {
  await openDesktop(page, false, { build_capabilities: capabilities, web_projects: state, center_home: { machines: [], projects, running: [], needs_you: [] }, ...responses });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
};
const card = (page: Page, name: string) => page.locator(".pj-box", { has: page.getByRole("button", { name: `example/${name}`, exact: true }) });
const called = (page: Page, command: string) => page.evaluate(command => window.__navigation.calls().filter(call => call.command === command).map(call => call.args), command);

test("each card says where the project stands on this device", async ({ page }) => {
  await open(page);

  await expect(card(page, "elsewhere").getByRole("button", { name: "Sync here" })).toBeVisible();
  await expect(card(page, "folder").getByRole("button", { name: "Choose a folder" })).toBeVisible();
  await expect(card(page, "folder").getByRole("button", { name: "Sync here" })).toHaveCount(0);
  await expect(card(page, "space")).toContainText("Paused: less than 5 GB free");
  await expect(card(page, "held")).toContainText("Sync is off on gpu-box");
  await expect(card(page, "held").getByRole("button", { name: "Sync here" })).toHaveCount(0);
  await expect(card(page, "coming")).toContainText("Adding…");
  await expect(card(page, "alone")).toContainText("Waits for a device that has it");
});

test("a checkout here that its sync leaves out is told, and Sync here asks for it", async ({ page }) => {
  await open(page);
  await expect(card(page, "left")).toContainText("Not syncing here");

  await card(page, "left").getByRole("button", { name: "Sync here" }).click();

  await expect.poll(() => called(page, "web_sync_here")).toEqual([{ project: "example/left", folder: null }]);
});

test("Sync here asks for the project and shows what comes of it", async ({ page }) => {
  await open(page);

  await card(page, "elsewhere").getByRole("button", { name: "Sync here" }).click();

  await expect.poll(() => called(page, "web_sync_here")).toEqual([{ project: "example/elsewhere", folder: null }]);
  // The card did not open its project.
  await expect(card(page, "elsewhere")).toBeVisible();
  await page.evaluate(next => { window.__navigation.respond("web_projects", next); window.__navigation.emit("web-projects-changed", null); }, { automatic: true, adding: "example/elsewhere", waiting: {} });
  await expect(card(page, "elsewhere")).toContainText("Adding…");
});

test("a project's page has Sync here", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.__navigation.open({ projects: { project: "example/elsewhere" } }));
  // Once the cards are gone, one is left: the page's.
  await expect(page.getByRole("button", { name: "Sync here" })).toHaveCount(1);

  await page.getByRole("button", { name: "Sync here" }).click();

  await expect.poll(() => called(page, "web_sync_here")).toEqual([{ project: "example/elsewhere", folder: null }]);
});

test("the switch in Settings turns the automatic adding off", async ({ page }) => {
  await openDesktop(page, false, { build_capabilities: capabilities, web_projects: state, settings: { name: "web-box", version: "0.1", autostart: false, agent_notices: false } });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "Settings" });
  await sheet.getByRole("button", { name: "General", exact: true }).click();
  const toggle = sheet.getByRole("switch", { name: "Add synced projects to this device" });
  await expect(toggle).toHaveAttribute("aria-checked", "true");

  await toggle.click();

  await expect.poll(() => called(page, "web_projects_set")).toEqual([{ automatic: false }]);
});

test("a desktop asks nothing and shows nothing of it", async ({ page }) => {
  await open(page, { build_capabilities: { ...capabilities, auto_projects: false } });

  await expect(card(page, "elsewhere")).toBeVisible();
  await expect(page.getByRole("button", { name: "Sync here" })).toHaveCount(0);
  expect(await called(page, "web_projects")).toEqual([]);
});
