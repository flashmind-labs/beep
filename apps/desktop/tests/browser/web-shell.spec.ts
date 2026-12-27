import { expect, test, type Page } from "@playwright/test";
import { asked, deskOnly, LINUX_AGENT, openWeb, PHONE_AGENT, session } from "./web-env.ts";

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

test("a project another machine holds with other sync says that sync is off there", async ({ page }) => {
  const machines = [{ id: "build-box", name: "build-box", online: true, folder: "/srv/project", checking: false, checked_at: 1 }, { id: "gpu-box", name: "gpu-box", online: true, folder: null, checking: false, checked_at: 1 }];
  await openWeb(page, { project_machines: machines, project_syncthing: [{ machine_id: "build-box", folder: "/srv/project", label: "code" }] });
  await page.evaluate(() => window.__navigation.open({ projects: { project: "example/widget", tile: "machines" } }));
  await expect(page.getByText("Sync is off on build-box").first()).toBeVisible();
  await expect(page.locator("body")).not.toContainText(/syncthing/i);
  expect(await deskOnly(page)).toEqual([]);
});

test("Home, Projects and Add a project offer no desktop actions", async ({ page }) => {
  const found = [{ name: "example/app", remote: "https://example.test/app", places: [{ machine_id: "build-box", machine_name: "build-box", folder: "/srv/app" }], agents: [], last_activity: 1 }];
  await openWeb(page, { found_projects: found, found_machines: [], host_repos: [], syncthing_in_use: true });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await page.locator("#tools").getByRole("button", { name: "Add a project", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "Add a project", exact: true });
  await expect(sheet.getByRole("searchbox")).toBeVisible();
  await expect(page.locator("body")).not.toContainText(/syncthing/i);
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.__navigation.open({ projects: { project: "example/widget" } }));
  await expect(page.locator("#title")).toHaveText("example/widget");
  await expect(page.getByRole("button", { name: /^Open in (Zed|VS Code|Cursor|Finder)/ })).toHaveCount(0);
  expect(await deskOnly(page)).toEqual([]);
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

test("Cmd+K still searches, and the shortcuts sheet lists only what works", async ({ page }) => {
  await openWeb(page);
  await page.keyboard.press("Meta+k");
  await expect(page.getByRole("dialog", { name: /Search/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Meta+/");
  const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  await expect(sheet).toContainText("Search");
  for (const gone of ["New agent session", "Close tab, else hide", "New terminal in the project", "Pane tab by its place", "Zoom in, out", "Open or hide Beep", "Dictate while held", "Next running session"]) await expect(sheet).not.toContainText(gone);
});

test.describe("in a browser on Linux", () => {
  test.use({ userAgent: LINUX_AGENT });

  test("Control is the app's key", async ({ page }) => {
    await openWeb(page);
    await expect(page.locator('#side kbd[data-key="Ctrl+K"]')).toHaveCount(1);
    await page.keyboard.press("Control+k");
    await expect(page.getByRole("dialog", { name: /Search/ })).toBeVisible();
  });
});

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

test("the browser's Back and Forward move through the app's pages", async ({ page }) => {
  await openWeb(page);
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(page.locator("#title")).toHaveText("Projects");
  await page.goBack();
  await expect(page.locator("#title")).not.toHaveText("Projects");
  await page.goForward();
  await expect(page.locator("#title")).toHaveText("Projects");
});

test("the tab is named for what shows, with the questions that wait", async ({ page }) => {
  const asking = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "asking", agent: "codex", title: "Asks", cwd: "/srv/project", status: "waiting", doing: null, started_at: 1, last_activity: 1, external: false, question: { id: "q1", title: "Run it?", detail: null, options: [] } };
  await openWeb(page, { center_home: { machines: [], projects: [], running: [], needs_you: [asking] } });
  await page.evaluate(() => window.__navigation.open({ projects: { project: "example/widget" } }));
  await expect(page).toHaveTitle("(1) example/widget - Beep");
});

test("a shared Claude Code sign-in is pasted, as this server has no browser", async ({ page }) => {
  await openWeb(page, { settings: { name: "web-box", version: "0.1.0" }, agent_accounts: { claude: null, codex_key: null, named: [], machines: [{ id: "build-box", name: "build-box", online: true, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null }] } });
  const sheet = await settings(page, "Agents");
  await expect(sheet.getByRole("button", { name: "Paste a token" })).toBeVisible();
  await expect(sheet.getByRole("button", { name: /Sign in for all/ })).toHaveCount(0);
  await expect(sheet.getByRole("button", { name: "Sign in", exact: true })).toHaveCount(1);
});

const title = (page: Page) => page.locator("#title");
const sheetOf = (page: Page) => page.getByRole("dialog", { name: "Keyboard shortcuts" });
const openPage = (page: Page, target: unknown) => page.evaluate(target => window.__navigation.open(target as Parameters<typeof window.__navigation.open>[0]), target);

test("the tab counts the questions the server tells a hidden page of", async ({ page }) => {
  await openWeb(page);
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { value: true });
    document.dispatchEvent(new Event("visibilitychange"));
    window.__navigation.emit("web-waiting", 2);
  });
  await expect(page).toHaveTitle("(2) Beep");
  await page.evaluate(() => window.__navigation.emit("web-waiting", 0));
  await expect(page).toHaveTitle("Beep");
});

test("a login that could not be ended says so", async ({ page }) => {
  await openWeb(page, { settings: { name: "web-box", version: "0.1.0" } });
  await page.route("**/api/**", route => route.request().method() === "DELETE"
    ? route.fulfill({ status: 500 })
    : route.fulfill({ json: [{ id: 2, agent: "Firefox/140.0 Linux", used: 1, current: false }] }));
  const sheet = await settings(page, "General");
  await sheet.getByRole("button", { name: /^End/ }).click();
  await page.waitForTimeout(500);
  await expect(sheet.getByRole("alert")).toContainText("500");
});

test.describe("a browser's keys on Linux", () => {
  test.use({ userAgent: LINUX_AGENT });

  test("Ctrl+` opens a terminal, Ctrl+Up goes to the start, and no line keys are listed", async ({ page }) => {
    await openWeb(page);
    await page.evaluate(agent => window.__navigation.open({ agent }), session);
    await expect(page.locator("#agpane-right")).toBeVisible();
    await page.evaluate(() => window.addEventListener("keydown", e => { if (e.key === "ArrowUp") Reflect.set(window, "taken", e.defaultPrevented); }));
    await page.locator("#agconv").click();
    await page.keyboard.press("Control+ArrowUp");
    expect(await page.evaluate(() => Reflect.get(window, "taken"))).toBe(true);
    await page.keyboard.press("Control+`");
    await expect.poll(() => asked(page)).toContain("terminal_open");
    await page.keyboard.press("Control+/");
    for (const gone of ["Line start", "Line end", "Delete to line start"]) await expect(sheetOf(page)).not.toContainText(gone);
  });
});

for (const [name, agent, swipes] of [["iOS Safari", PHONE_AGENT, false], ["Android Chrome", "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 Chrome/145.0.0.0 Mobile Safari/537.36", true]] as const) {
  test.describe(`in ${name}`, () => {
    test.use({ userAgent: agent, viewport: { width: 390, height: 844 }, hasTouch: true });

    test(swipes ? "the app's edge swipe goes back" : "the app leaves the edge swipe to the browser", async ({ page }) => {
      await openWeb(page);
      await openPage(page, "instructions");
      await expect(page.locator(".mb-back")).toBeVisible();
      await page.evaluate(() => {
        const fire = (type: string, x: number) => {
          const touch = new Touch({ identifier: 1, target: document.body, clientX: x, clientY: 400 });
          document.body.dispatchEvent(new TouchEvent(type, { bubbles: true, touches: type === "touchend" ? [] : [touch], changedTouches: [touch] }));
        };
        fire("touchstart", 8);
        for (let i = 1; i <= 5; i++) fire("touchmove", 8 + 40 * i);
        fire("touchend", 208);
      });
      await page.waitForTimeout(600);
      await expect(page.locator(".mb-back")).toBeVisible({ visible: !swipes });
    });
  });
}

test("a tab opens no session the app does not list", async ({ page }) => {
  await openWeb(page, { center_pending: { agent: { ...session, id: "made-up" } } });
  await expect(title(page)).toHaveText("Home");
});
