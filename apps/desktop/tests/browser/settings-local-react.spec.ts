import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const responses = { settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, mac_control: { id: "one", name: "build-box", enabled: true, status: "connected", error: null, permissions: { screen_recording: false, accessibility: false } }, list_machines: [] };
test("Appearance keeps the chosen control focused across refresh", async ({ page }) => {
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Appearance", exact: true }).click();
  const skin = settings.getByRole("button", { name: "Nord", exact: true });
  await skin.click();
  await expect(skin).toHaveAttribute("aria-pressed", "true");
  await skin.evaluate(el => { Reflect.set(window, "chosenSkin", el); Reflect.set(window, "appearanceHost", el.closest("#set-appearance")); });
  const reads = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "settings").length);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "settings").length)).toBeGreaterThan(reads);
  await expect(skin).toHaveAttribute("aria-pressed", "true");
  expect(await skin.evaluate(el => el === Reflect.get(window, "chosenSkin") && document.activeElement === el)).toBe(true);
  await page.evaluate(() => { window.__navigation.setStorage("beep.skin", "quiet"); });
  await expect(settings.getByRole("button", { name: "Quiet", exact: true })).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("Escape");
  await expect.poll(() => page.evaluate(() => { const host: unknown = Reflect.get(window, "appearanceHost"); return host instanceof HTMLElement ? host.isConnected : null; })).toBe(false);
});

test("System theme adapts between chosen dark and light skins with system preferences", { tag: "@windows" }, async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Appearance", exact: true }).click();

  const toggle = settings.getByRole("switch", { name: "System theme" });
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(settings.locator('[data-skin-pick="linear"]')).toHaveAttribute("aria-pressed", "true");
  await expect(settings.locator('[data-skin-pick="paper"]')).toHaveAttribute("aria-pressed", "false");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(settings).toContainText("Switches between Linear and Light with the system appearance");
  await expect(settings.locator('[data-skin-pick="linear"]')).toHaveAttribute("aria-pressed", "true");
  await expect(settings.locator('[data-skin-pick="paper"]')).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBeNull();

  await page.emulateMedia({ colorScheme: "light" });
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBe("paper");

  await settings.locator('[data-skin-pick="warm"]').click();
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(settings.locator('[data-skin-pick="warm"]')).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.skin ?? null)).toBe("warm");
  await expect(settings).toContainText("Switches between Linear and Warm with the system appearance");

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

test("computer controls call the existing native commands", { tag: "@windows" }, async ({ page }, info) => {
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "This computer", exact: true }).click();
  const toggle = settings.getByRole("switch", { name: "Let Beep use this computer" });
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  if (info.project.name === "macOS") {
    await settings.getByRole("button", { name: "Allow…" }).first().click();
    await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "allow_mac_permission" && call.args.permission === "ScreenRecording"))).toBe(true);
  } else {
    await expect(settings.getByRole("button", { name: "Allow…" })).toHaveCount(0);
  }
  await page.evaluate(() => window.__navigation.hold("set_mac_control"));
  await toggle.evaluate(el => Reflect.set(window, "computerSwitch", el));
  await toggle.click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "set_mac_control" && call.args.enabled === false))).toBe(true);
  const reads = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "settings").length);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "settings").length)).toBeGreaterThan(reads);
  await expect(toggle).toBeDisabled();
  expect(await toggle.evaluate(el => el === Reflect.get(window, "computerSwitch"))).toBe(true);
  await page.keyboard.press("Escape");
  await expect(settings).toHaveCount(0);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  await expect(toggle).toBeDisabled();
  await page.evaluate(() => window.__navigation.release("set_mac_control"));
  await expect(toggle).toBeEnabled();
});

test("Studio skin applies rounded shapes and airier spacing on desktop", async ({ page }) => {
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Appearance", exact: true }).click();
  const studio = settings.locator('[data-skin-pick="studio"]');
  await studio.click();
  await expect(studio).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => document.documentElement.dataset.skin)).toBe("studio");
  await page.keyboard.press("Escape");

  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await expect(page.locator(".pj-board .bd-card").first()).toBeVisible();
  const radii = await page.evaluate(() => {
    const lane = document.querySelector(".pj-board .bd-lanes > .bd-lane:not(.empty)");
    const cell = document.querySelector(".pj-board .bd-lane.cell");
    const card = document.querySelector(".pj-board .bd-card");
    const box = document.querySelector(".cc-pjc .box");
    return {
      lane: lane ? getComputedStyle(lane).borderTopLeftRadius : null,
      cellBorder: cell ? getComputedStyle(cell).borderTopStyle : null,
      card: card ? getComputedStyle(card).borderTopLeftRadius : null,
      composer: box ? getComputedStyle(box).borderTopLeftRadius : null,
    };
  });
  expect(radii).toEqual({ lane: "14px", cellBorder: "none", card: "12px", composer: "14px" });
});

test("Glass skins apply translucent surfaces and switch macOS window material", async ({ page }, info) => {
  await openDesktop(page, false, responses);
  await page.evaluate(() => { document.documentElement.dataset.material = "vibrant"; });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Appearance", exact: true }).click();

  for (const id of ["glass", "glass-clear", "glass-light"] as const) {
    const pick = settings.locator(`[data-skin-pick="${id}"]`);
    await pick.click();
    await expect(pick).toHaveAttribute("aria-pressed", "true");
    expect(await page.evaluate(() => document.documentElement.dataset.skin)).toBe(id);
  }

  await settings.locator('[data-skin-pick="glass"]').click();
  await page.keyboard.press("Escape");

  const surface = await page.evaluate(() => {
    const win = document.querySelector(".cwin");
    const box = document.querySelector(".cc-box");
    return {
      winBg: win ? getComputedStyle(win).backgroundColor : null,
      boxBg: box ? getComputedStyle(box).backgroundColor : null,
      paneVar: getComputedStyle(document.body).getPropertyValue("--pane-bg").trim(),
    };
  });
  expect(surface.paneVar).toBe("transparent");
  expect(surface.winBg).not.toBe("rgb(11, 14, 21)");
  expect(surface.boxBg).not.toBe("rgb(15, 18, 25)");

  if (info.project.name === "macOS") {
    await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
    const reopened = page.getByRole("dialog", { name: "Settings" });
    await reopened.getByRole("button", { name: "Appearance", exact: true }).click();
    await reopened.locator('[data-skin-pick="linear"]').click();
    const materials = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "center_window_material").map(call => call.args.material));
    expect(materials).toEqual(["glass", "glass-clear", "glass-light", "glass", "sidebar"]);
  }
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
    await page.locator("#rail .cc-side-toggle").click();
    await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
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
