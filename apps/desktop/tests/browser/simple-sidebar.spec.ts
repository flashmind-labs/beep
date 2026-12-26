import { expect, test, type Page } from "@playwright/test";
import { openDesktop, openNewConversation, projectName, seedUiStorage, showSide } from "./harness.ts";

const project = (name: string, folder: string) => ({ display_name: null, name, url: `https://example.test/${name}`, machine_id: "build-box", machine_name: "build-box", folder, cloned: true });
const now = Date.now();
const chat = (id: string, title: string, status: string, cwd = "/srv/project") => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title, cwd, status, doing: null, started_at: 1, last_activity: now, external: false, question: null });
const home = (projects: unknown[], running: unknown[] = []) => ({ machines: [], projects, running, needs_you: [] });
const hosts = [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }];

const closes = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer").map(call => [call.args.session, call.args.steer]));

test("the window opens on Home, and New conversation starts one with the task field focused", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts });
  const side = page.locator("#side");
  await expect(page.locator("#title")).toHaveText("Home");
  await expect(page.getByRole("tab", { name: "Board" })).toBeVisible();
  await expect(side.getByRole("button", { name: "Home", exact: true })).toHaveAttribute("aria-current", "true");

  await side.getByRole("button", { name: "New conversation", exact: true }).click();
  await expect(page.locator("#agdraft .agc-intro")).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Task for a coding agent" })).toBeFocused();
  await showSide(page);
  await page.locator("#rail").getByRole("button", { name: "All projects", exact: true }).click();
  await expect(page.locator("#title")).toHaveText("Projects");
  await expect(side).toBeVisible();
});

test("with no projects New conversation leads to Home, which offers to add one", async ({ page }) => {
  await openDesktop(page, false, { center_home: home([]) });
  await page.evaluate(() => window.__navigation.open("timeline"));
  await expect(page.locator("#title")).toHaveText("Timeline");
  await page.locator("#side").getByRole("button", { name: "New conversation", exact: true }).click();
  await expect(page.locator("#title")).toHaveText("Home");
  await expect(page.locator("#view")).toContainText("Add a project");
  await expect(page.locator("#agdraft")).toBeHidden();
});

test("picking another project in the heading keeps the typed task", async ({ page }) => {
  await openNewConversation(page, { agent_hosts: hosts, center_home: home([project(projectName, "/srv/project"), project("team/other", "/srv/other")]) });
  const input = page.getByRole("textbox", { name: "Task for a coding agent" }), heading = page.locator(".agc-project");
  await expect(heading).toHaveAttribute("title", projectName);
  // One of the start sentences stands over it.
  await expect(page.locator(".agc-intro h3")).toHaveText(/\S+ .+\?$/);
  await input.fill("Fix the login");
  await heading.click();
  await page.getByRole("menuitem", { name: "team/other" }).click();
  await expect(heading).toHaveAttribute("title", "team/other");
  await expect(input).toHaveValue("Fix the login");
});

test("with many projects the heading offers the last used, and all of them behind a search", async ({ page }) => {
  const many = Array.from({ length: 40 }, (_, i) => project(`team/p${i}`, `/srv/p${i}`));
  await openNewConversation(page, { agent_hosts: hosts, center_home: home(many) });
  await page.locator(".agc-project").click();
  await expect(page.getByRole("menuitem")).toHaveCount(7);
  await page.getByRole("menuitem", { name: /All projects/ }).click();
  await page.getByRole("searchbox").fill("p37");
  await page.getByRole("menuitem", { name: "team/p37" }).click();
  await expect(page.locator(".agc-project")).toHaveText("team/p37");
});

test("a conversation has its project's sessions beside it once the column is brought back", async ({ page }) => {
  const running = [chat("asks", "Deploy notes", "asking"), chat("idle", "Fix the build", "idle"), chat("other", "Other work", "working", "/srv/other")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project"), project("team/other", "/srv/other")], running), agent_sessions: running, project_sessions: running.slice(0, 2) });
  const rail = page.locator("#rail");
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), running[1]);
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(page.locator("#side")).toBeHidden();
  await expect(rail).toBeHidden();
  // Hidden, it reads and follows nothing.
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => ["project_sessions", "follow_project"].includes(call.command)).length);
  expect(await reads()).toBe(0);
  await showSide(page);
  await expect(rail.locator(".pj-li .t b")).toHaveText(["Deploy notes", "Fix the build"]);
  await expect(rail.locator('.pj-li[aria-current="true"]')).toContainText("Fix the build");

  // Its plus starts another in the project, and All projects brings the sidebar back.
  await rail.getByRole("button", { name: `New conversation in ${projectName}`, exact: true }).click();
  await expect(page.locator(".agc-project")).toHaveAttribute("title", projectName);
  await expect(rail).toBeVisible();

  // Another project's conversation has its own beside it, without the filter typed here.
  await rail.getByPlaceholder("Filter sessions").fill("deploy");
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), running[2]);
  await expect(rail.locator(".pj-active-name")).toHaveText("team/other");
  await expect(rail.getByPlaceholder("Filter sessions")).toHaveValue("");

  await rail.getByRole("button", { name: "All projects", exact: true }).click();
  await expect(page.locator("#title")).toHaveText("Projects");
  await expect(page.locator("#side")).toBeVisible();
  await expect(rail).toBeHidden();
});

test("a sidebar brought back beside a conversation stays for the next one, and hides again when one opens from another page", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "idle"), chat("two", "Fix the build", "idle")];
  // An earlier build kept the choice for every conversation.
  await seedUiStorage(page, { "beep.chatSide": "1" });
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running });
  const side = page.locator("#side"), rail = page.locator("#rail"), row = (title: string) => rail.locator(".pj-li").filter({ hasText: title });
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), running[0]);
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(rail).toBeHidden();
  await showSide(page);
  await row("Fix the build").click();
  await expect(row("Fix the build")).toHaveAttribute("aria-current", "true");
  await expect(rail).toBeVisible();

  await page.evaluate(() => window.__navigation.open("home"));
  await expect(side).toBeVisible();
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), running[0]);
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(rail).toBeHidden();

  // Its own button hides it here; the other pages keep theirs.
  await showSide(page);
  await rail.getByRole("button", { name: "Hide sidebar", exact: true }).click();
  await expect(rail).toBeHidden();
  await page.evaluate(() => window.__navigation.open("home"));
  await expect(side).toBeVisible();
  await expect(side.getByRole("button", { name: "Collapse sidebar", exact: true })).toBeVisible();
});

test("with Hide sidebar in conversations off, the column stays beside a conversation as the user left it", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "idle"), chat("two", "Fix the build", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running, project_sessions: running, settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, list_machines: [] });
  const side = page.locator("#side"), rail = page.locator("#rail"), setting = page.getByRole("switch", { name: "Hide sidebar in conversations" });
  const open = async (to: unknown) => { await page.evaluate(target => window.__navigation.open(target as never), to); };
  const flip = async () => {
    await page.keyboard.press("Meta+,");
    await page.getByRole("dialog", { name: "Settings" }).getByRole("button", { name: "Appearance", exact: true }).click();
    await setting.click();
    await page.keyboard.press("Escape");
    await expect(setting).toHaveCount(0);
  };

  // Turned off beside a conversation, it brings the column back with the project's sessions.
  await open({ agent: running[0] });
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(rail).toBeHidden();
  await flip();
  await expect(rail.locator('.pj-li[aria-current="true"]')).toContainText("Deploy notes");

  await open("home");
  await expect(side).toBeVisible();
  await open({ agent: running[1] });
  await expect(rail.locator('.pj-li[aria-current="true"]')).toContainText("Fix the build");

  // Hidden there, it is hidden on every page until it is brought back.
  await rail.getByRole("button", { name: "Hide sidebar", exact: true }).click();
  await expect(rail).toBeHidden();
  await open("home");
  await expect(side).toBeHidden();
  await showSide(page);
  await expect(side).toBeVisible();
  await open({ agent: running[0] });
  await expect(rail).toBeVisible();

  // Turned on again, the conversation takes the window.
  await flip();
  await expect(rail).toBeHidden();
  await open("home");
  await expect(side).toBeVisible();
});

test("with the column hidden, Control+Tab and a close pass over a conversation that ended elsewhere", async ({ page }) => {
  const one = chat("one", "Deploy notes", "idle"), gone = { ...chat("gone", "Ended on the phone", "idle"), started_at: 3 }, two = { ...chat("two", "Fix the build", "idle"), started_at: 0 };
  const projects = [project(projectName, "/srv/project")];
  await openDesktop(page, false, { center_home: home(projects, [one, gone, two]), agent_sessions: [one, gone, two], project_sessions: [one, gone, two], agent_steer: [] });
  // Its project's page reads the list, which nothing keeps current once the conversation hides the column.
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await expect(page.locator("#main")).toContainText("Ended on the phone");
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), one);
  await expect(page.locator("#agshell")).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "project_sessions_forget"))).toBe(true);

  // Home hears that it ended. The new project shows that the push is in.
  const now = home([...projects, project("team/sentinel", "/srv/sentinel")], [one, two]);
  await page.evaluate(({ now, sessions }) => {
    window.__navigation.respond("center_home", now);
    window.__navigation.respond("agent_sessions", sessions);
    window.__navigation.notify("home");
  }, { now, sessions: [one, two] });
  await expect(page.locator("#side").getByTitle("team/sentinel").first()).toBeAttached();
  const opened = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_view").map(call => call.args.session));
  await page.keyboard.press("Control+Tab");
  await expect.poll(opened).toContain("two");
  await page.keyboard.press("Control+Tab");
  await expect(page.locator("#agshell")).toBeVisible();
  await page.keyboard.press("Meta+Shift+w");
  await expect.poll(() => closes(page)).toHaveLength(1);
  await expect(page.locator("#agshell")).toBeVisible();
  expect(await opened()).not.toContain("gone");
});

test("the first new conversation never shows beside the sidebar while it loads", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts });
  await expect(page.getByRole("tab", { name: "Board" })).toBeVisible();
  // Every state the window passes through while the pane shows.
  await page.evaluate(() => {
    const seen: boolean[] = [], win = document.querySelector(".cwin"), pane = document.querySelector<HTMLElement>("#pane-box");
    Reflect.set(window, "__sideSeen", seen);
    const look = () => { if (pane && !pane.hidden) seen.push(!win?.classList.contains("side-hidden")); requestAnimationFrame(look); };
    requestAnimationFrame(look);
  });
  await page.locator("#side").getByRole("button", { name: "New conversation", exact: true }).click();
  await expect(page.locator("#agdraft textarea")).toBeFocused();
  expect(await page.evaluate(() => (Reflect.get(window, "__sideSeen") as boolean[]).includes(true))).toBe(false);

  await page.evaluate(() => window.__navigation.open("home"));
  await expect(page.locator("#side")).toBeVisible();
});

test("Back leaves a conversation the window opened on for Home", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running, center_pending: { agent: running[0] } });
  await expect(page.locator("#agshell")).toBeVisible();
  const back = page.getByRole("button", { name: "Back", exact: true });
  // The arrow is in the middle of its button, which is as large as Show sidebar beside it.
  const offset = await back.evaluate(button => {
    const box = button.getBoundingClientRect(), arrow = button.querySelector("path")?.getBoundingClientRect();
    return arrow ? [box.x + box.width / 2 - arrow.x - arrow.width / 2, box.y + box.height / 2 - arrow.y - arrow.height / 2] : [];
  });
  expect(offset.map(by => Math.abs(by) < 0.5)).toEqual([true, true]);
  const size = (button: typeof back) => button.evaluate(el => el instanceof HTMLElement ? [el.offsetWidth, el.offsetHeight] : []);
  expect(await size(back)).toEqual(await size(page.getByRole("button", { name: "Show sidebar", exact: true })));
  await back.click();
  await expect(page.locator("#title")).toHaveText("Home");
  await expect(page.locator("#side")).toBeVisible();
});

test("the sidebar slides away and back, and leaves nothing behind when stopped halfway", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await openNewConversation(page, { agent_hosts: hosts });
  const side = page.locator("#rail"), main = page.locator("#main");
  const slides = () => page.evaluate(() => ["rail", "main"].map(id => document.getElementById(id)?.getAnimations().filter(a => a instanceof Animation && !(a instanceof CSSTransition)).length));
  const press = () => page.keyboard.press("Meta+Shift+E");
  await expect.poll(slides).toEqual([0, 0]);
  // Shown, hidden and shown again, each before the last slide ends and from where that one stands.
  const running = await page.evaluate(() => [1, 2, 3].map(() => {
    const left = () => Math.round(document.getElementById("main")?.getBoundingClientRect().left ?? NaN), before = left();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "E", metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const slides = ["rail", "main"].map(id => document.getElementById(id)?.getAnimations() ?? []), jump = left() - before;
    for (const slide of slides.flat()) slide.currentTime = 60;
    return [...slides.map(on => on.length), jump];
  }));
  expect(running).toEqual([[1, 1, 0], [1, 1, 0], [1, 1, 0]]);
  await expect.poll(slides).toEqual([0, 0]);
  await expect(side).toBeVisible();
  expect(await side.getAttribute("style")).toBeFalsy();
  await expect.poll(async () => (await main.boundingBox())?.x).toBe(300);
  await press();
  await expect(side).toBeHidden();
  expect(await side.getAttribute("style")).toBeFalsy();

  await page.emulateMedia({ reducedMotion: "reduce" });
  await press();
  expect(await slides()).toEqual([0, 0]);
});

test("the list of every session keeps the sidebar, also after a conversation", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running });
  await page.evaluate(agent => window.__navigation.open({ agent: agent as never }), running[0]);
  await expect(page.locator("#side")).toBeHidden();
  await page.evaluate(() => window.__navigation.open("home"));
  await expect(page.locator("#side")).toBeVisible();
  await page.evaluate(() => {
    Reflect.set(window, "__hid", 0);
    new MutationObserver(() => { if (document.querySelector(".cwin.side-hidden")) Reflect.set(window, "__hid", 1); }).observe(document.querySelector(".cwin")!, { attributes: true, attributeFilter: ["class"] });
  });
  await page.locator("#sec-running h4 button").first().click();
  await expect(page.locator("#title")).toHaveText("Coding agents");
  await expect(page.locator("#side")).toBeVisible();
  expect(await page.evaluate(() => Reflect.get(window, "__hid"))).toBe(0);
});

test("the button that shows or hides the sidebar hands its focus on", async ({ page }) => {
  await openNewConversation(page, { agent_hosts: hosts });
  const show = page.getByRole("button", { name: "Show sidebar", exact: true }), hide = page.getByRole("button", { name: "Hide sidebar", exact: true });
  await show.focus();
  await page.keyboard.press("Enter");
  await expect(hide).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(show).toBeFocused();
});

test("Home in the sidebar comes back to the tab it was left on", async ({ page }) => {
  const item = { host: "example.test", repo: projectName, number: 1, title: "Example change", kind: "issue", url: "https://example.test/example/widget/issues/1", updated_at: 1, authored: false, assigned: false, review_requested: false, draft: false, review: null, checks: null, labels: [], comments: 0, author: "example" };
  await openDesktop(page, false, { git_items: { hosts: [{ error: null }], items: [item] } });
  const tab = page.getByRole("tab", { name: /^Issues/ });
  await tab.click();
  await page.evaluate(() => window.__navigation.open("timeline"));
  await expect(page.locator("#title")).toHaveText("Timeline");
  await page.locator("#side").getByRole("button", { name: "Home", exact: true }).click();
  await expect(tab).toHaveAttribute("aria-selected", "true");
});

test("middle-click on a project card closes an idle conversation and not a working one, and a refused close keeps it", async ({ page }) => {
  const running = [chat("busy", "Busy work", "working"), chat("idle", "Idle work", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running, agent_steer: [] });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const busy = page.locator(".pj-box .cc-conv").filter({ hasText: "Busy work" }), idle = page.locator(".pj-box .cc-conv").filter({ hasText: "Idle work" });
  await busy.click({ button: "middle" });
  expect(await closes(page)).toEqual([]);

  await page.evaluate(() => window.__navigation.rejectOnce("agent_steer", "Close refused"));
  await idle.click({ button: "middle" });
  await expect(page.getByRole("alert")).toContainText("Close refused");
  await expect(idle).toBeVisible();

  await idle.click({ button: "middle" });
  await expect(idle).toHaveCount(0);
  await expect(busy).toBeVisible();
  expect(await closes(page)).toEqual([["idle", "close"], ["idle", "close"]]);
});

test("the sidebar follows a window that moves between the phone layout and the desktop's", async ({ page }) => {
  await page.setViewportSize({ width: 500, height: 900 });
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")]) });
  await expect(page.locator("body")).toHaveClass(/mobile/);
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(page.locator("#side").getByRole("button", { name: "Timeline", exact: true })).toBeVisible();
});
