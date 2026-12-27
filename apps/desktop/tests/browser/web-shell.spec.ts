import { expect, test, type Page } from "@playwright/test";
import { deskOnly, openWeb, PHONE_AGENT, session } from "./web-env.ts";

async function settings(page: Page, section: string) {
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "Settings" });
  await sheet.getByRole("button", { name: section, exact: true }).click();
  return sheet;
}

test("Settings offers only what a browser can do", async ({ page }) => {
  await openWeb(page, { settings: { name: "web-box", version: "0.1.0", autostart: false, agent_notices: true, forge_notices: true, save_folder: "/data/cache/downloads", node_auto_update: true } });
  const sheet = await settings(page, "General");
  await expect(sheet.getByRole("switch", { name: "Coding agent notifications" })).toBeVisible();
  for (const name of ["Save files to", "Developer mode", "Report a problem", "Launch at login", "Open with Option twice"]) await expect(sheet.getByText(name, { exact: true })).toHaveCount(0);
  for (const name of ["Voice", "Plugins", "This computer"]) await expect(sheet.getByRole("button", { name, exact: true })).toHaveCount(0);
  await expect(sheet.getByText("Beep web 0.1.0").first()).toBeVisible();
  await expect(sheet).not.toContainText(/syncthing|this computer|beep desktop/i);
  await expect(page.locator("#side").getByRole("button", { name: "Voice" })).toHaveCount(0);
  expect(await deskOnly(page)).toEqual([]);
});

test("Settings lists the open logins and ends one, and logs out", async ({ page }) => {
  const rows = [
    { id: 1, agent: "Mozilla/5.0 (Macintosh) Chrome/145.0", created: 1_700_000_000, used: 1_700_000_100, current: true },
    { id: 2, agent: "Mozilla/5.0 (iPhone) Version/18.0 Safari/604.1", created: 1_700_000_000, used: 1_700_000_050, current: false },
  ];
  const sent: string[] = [];
  await openWeb(page, { settings: { name: "web-box", version: "0.1.0" } });
  await page.route("**/api/**", async route => {
    const request = route.request(), path = new URL(request.url()).pathname;
    sent.push(`${request.method()} ${path}`);
    if (request.method() === "DELETE") { rows.pop(); return route.fulfill({ status: 204 }); }
    if (path === "/api/logout") return route.fulfill({ status: 204 });
    await route.fulfill({ json: rows });
  });
  const sheet = await settings(page, "General");
  await expect(sheet.getByText("web-box", { exact: true })).toBeVisible();
  await expect(sheet.getByText("This browser", { exact: false })).toBeVisible();
  await sheet.getByRole("button", { name: /^End/ }).click();
  await expect(sheet.getByRole("button", { name: /^End/ })).toHaveCount(0);
  await sheet.getByRole("button", { name: "Log out", exact: true }).click();
  await expect.poll(() => sent).toContain("POST /api/logout");
  expect(sent).toContain("DELETE /api/sessions/2");
});

test("a session has no dictation, voice or editor", async ({ page }) => {
  await openWeb(page);
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await expect(page.locator("#agpane-right")).toBeVisible();
  await expect(page.getByRole("button", { name: /Dictate|^Voice$/ })).toHaveCount(0);
  await expect(page.getByRole("button", { name: /^Open in/ })).toHaveCount(0);
  expect(await deskOnly(page)).toEqual([]);
});

for (const key of ["Meta+w", "Meta+t", "Meta+n", "Meta+2"]) {
  test(`${key} is left to the browser`, async ({ page }) => {
    await openWeb(page);
    await page.evaluate(agent => window.__navigation.open({ agent }), session);
    await expect(page.locator("#agpane-right")).toBeVisible();
    await page.evaluate(() => window.addEventListener("keydown", e => { if (e.key !== "Meta") Reflect.set(window, "taken", e.defaultPrevented); }));
    const before = await page.evaluate(() => window.__navigation.calls().length);
    await page.keyboard.press(key);
    expect(await page.evaluate(() => Reflect.get(window, "taken"))).not.toBe(true);
    const after = await page.evaluate(n => window.__navigation.calls().slice(n).map(call => call.command), before);
    expect(after.filter(command => command === "terminal_open" || command === "center_close_window")).toEqual([]);
    await expect(page.locator("#agconv")).toBeVisible();
    await expect(page.locator(".agtab-key")).toHaveCount(0);
  });
}

test.describe("in a phone's browser", () => {
  test.use({ userAgent: PHONE_AGENT, viewport: { width: 390, height: 844 }, hasTouch: true });

  test("has the narrow layout, no phone app's doings, and can start a session", async ({ page }) => {
    await openWeb(page, { agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: "/srv/project", home: "/srv", capabilities: [] }], project_machines: [{ id: "build-box", name: "build-box", online: true, folder: "/srv/project", checking: false, checked_at: 1 }] });
    await expect(page.locator("body")).toHaveClass(/mobile/);
    await page.evaluate(() => window.__navigation.open({ projects: { project: "example/widget" } }));
    await page.getByRole("button", { name: "New agent" }).click();
    await expect(page.locator("textarea:visible")).toBeVisible();
    const field = page.locator("textarea:visible");
    await field.fill("Say hello");
    await expect(page.getByRole("button", { name: /^Start|^Send/ }).first()).toBeEnabled();
    expect(await deskOnly(page)).toEqual([]);
  });
});

test("a tab opens no session the app does not list", async ({ page }) => {
  await openWeb(page, { center_pending: { agent: { ...session, id: "made-up" } } });
  await expect(page.locator("#title")).toHaveText("Home");
});
