import { expect, test, type Page } from "@playwright/test";
import { openDesktop, openNewConversation, projectName, showSide } from "./harness.ts";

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
  await expect(side.getByRole("button", { name: "New conversation", exact: true })).toHaveAttribute("aria-current", "true");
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

test("the sidebar's foot opens Home's Machines tab and is marked while it shows", async ({ page }) => {
  await openDesktop(page);
  const foot = page.locator(".cc-foot .machines"), link = page.locator("#side").getByRole("button", { name: "Home", exact: true });
  await foot.click();
  await expect(page.getByRole("tab", { name: "Machines" })).toHaveAttribute("aria-selected", "true");
  await expect(foot).toHaveAttribute("aria-current", "true");
  await expect(link).not.toHaveAttribute("aria-current", "true");
  await page.getByRole("tab", { name: "Board" }).click();
  await expect(foot).not.toHaveAttribute("aria-current", "true");
  await expect(link).toHaveAttribute("aria-current", "true");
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

test("the sidebar lists conversations under their project, and opening one gives it the window", async ({ page }) => {
  const running = [chat("asks", "Deploy notes", "asking"), chat("other", "Other work", "working", "/srv/other")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project"), project("team/other", "/srv/other")], running), agent_sessions: running });
  const rows = page.locator("#side .cc-grp.projects > div > .cc-si");
  await expect(rows.locator(".tt")).toHaveText([projectName, "Deploy notes", "team/other", "Other work"]);
  const asks = page.locator("#side .cc-conv").filter({ hasText: "Deploy notes" });
  await expect(asks).toContainText("Asks you");
  await expect(asks).not.toHaveAttribute("aria-current", "true");

  await asks.click();
  await expect(page.locator("#agshell")).toBeVisible();
  await expect(page.locator("#side")).toBeHidden();
  await expect(page.locator("#rail")).toBeHidden();
  await showSide(page);
  await expect(asks).toHaveAttribute("aria-current", "true");
});

test("a sidebar brought back beside a conversation stays for the next, until it is hidden there", async ({ page }) => {
  const running = [chat("one", "Deploy notes", "idle"), chat("two", "Fix the build", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running });
  const side = page.locator("#side"), row = (title: string) => side.locator(".cc-conv").filter({ hasText: title });
  await row("Deploy notes").click();
  await expect(side).toBeHidden();
  await showSide(page);
  await row("Fix the build").click();
  await expect(row("Fix the build")).toHaveAttribute("aria-current", "true");
  await expect(side).toBeVisible();

  // Its own button hides it here; the other pages keep theirs.
  await side.getByRole("button", { name: "Hide sidebar", exact: true }).click();
  await expect(side).toBeHidden();
  await page.evaluate(() => window.__navigation.open("home"));
  await expect(side).toBeVisible();
  await expect(side.getByRole("button", { name: "Collapse sidebar", exact: true })).toBeVisible();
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
  const side = page.locator("#side"), main = page.locator("#main");
  const slides = () => page.evaluate(() => ["side", "main"].map(id => document.getElementById(id)?.getAnimations().filter(a => a instanceof Animation && !(a instanceof CSSTransition)).length));
  const press = () => page.keyboard.press("Meta+Shift+E");
  await expect.poll(slides).toEqual([0, 0]);
  // Shown, hidden and shown again, each before the last slide ends and from where that one stands.
  const running = await page.evaluate(() => [1, 2, 3].map(() => {
    const left = () => Math.round(document.getElementById("main")?.getBoundingClientRect().left ?? NaN), before = left();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "E", metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const slides = ["side", "main"].map(id => document.getElementById(id)?.getAnimations() ?? []), jump = left() - before;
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
  await page.locator("#side .cc-conv").first().click();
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

// A working conversation counts as used now; one that asks keeps its last use.
test("a project's conversations list the busy ones first, then the idle, each by last use", async ({ page }) => {
  const at = (id: string, status: string, used: number) => ({ ...chat(id, id, status), last_activity: used });
  const running = [at("Old idle", "idle", now - 200), at("Old busy", "working", now - 400), at("New idle", "idle", now - 100), at("New busy", "asking", now - 300)];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running });
  await expect(page.locator("#side .cc-conv .tt")).toHaveText(["Old busy", "New busy", "New idle", "Old idle"]);
});

test("middle-click closes an idle conversation and not a working one, and a refused close keeps it", async ({ page }) => {
  const running = [chat("busy", "Busy work", "working"), chat("idle", "Idle work", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running, agent_steer: [] });
  const busy = page.locator("#side .cc-conv").filter({ hasText: "Busy work" }), idle = page.locator("#side .cc-conv").filter({ hasText: "Idle work" });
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

test("project names and idle conversations read at full strength", async ({ page }) => {
  const running = [chat("busy", "Busy work", "working"), chat("idle", "Idle work", "idle")];
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")], running), agent_sessions: running });
  const title = (text: string) => page.locator("#side .cc-grp.projects .tt").filter({ hasText: text }).evaluate(el => getComputedStyle(el).color);
  const strong = await page.evaluate(() => getComputedStyle(document.body).color);

  expect(await title(projectName)).toBe(strong);
  expect(await title("Idle work")).toBe(await title("Busy work"));
});

test("the sidebar follows a window that moves between the phone layout and the desktop's", async ({ page }) => {
  await page.setViewportSize({ width: 500, height: 900 });
  await openDesktop(page, false, { center_home: home([project(projectName, "/srv/project")]) });
  await expect(page.locator("body")).toHaveClass(/mobile/);
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(page.locator("#side .cc-foot").getByRole("button", { name: "Timeline", exact: true })).toBeVisible();
});
