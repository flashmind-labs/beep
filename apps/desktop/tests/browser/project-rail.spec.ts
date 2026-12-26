import { expect, test } from "@playwright/test";
import { openDesktop, projectName, seedUiStorage } from "./harness.ts";

test("a project window lists the project's sessions beside one of them, in the order ⌃Tab steps through", async ({ page }) => {
  const sessions = Array.from({ length: 4 }, (_, i) => ({ machine_id: "build-box", machine_name: "build-box", id: `past-${i}`, agent: "codex", title: `Past session ${i}`, cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100 - i, external: false, question: null, assistant: false }));
  const busy = { ...sessions[0], id: "busy", title: "Busy session", status: "working", doing: "Running the tests", started_at: 5, last_activity: 1 };
  await openDesktop(page, false, { project_sessions: [...sessions, busy], center_window_alone: { kind: "project", project: projectName } });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  const win = page.locator(".cwin"), rail = page.locator("#rail");

  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 1" }).click();
  await expect(win).toHaveClass(/rail-on/);
  await expect(page.locator("#side")).toBeHidden();
  const past = rail.locator(".pj-li").filter({ hasText: "Past session" });
  await expect(past).toHaveCount(4);
  await expect(rail.locator('.pj-li[aria-current="true"]')).toHaveText(/Past session 1/);

  // The sessions take the sidebar's width, which the grip sets and keeps.
  expect(Math.round((await rail.boundingBox())?.width ?? 0)).toBe(300);
  await page.locator("#side-grip").press("ArrowRight");
  await expect.poll(async () => Math.round((await rail.boundingBox())?.width ?? 0)).toBe(316);
  expect(await page.evaluate(() => window.__navigation.storage()["beep.sideWidth"])).toBe("316");
  await page.locator("#side-grip").press("ArrowLeft");

  // A width read from disk after the first paint, as after an update, takes effect at once.
  const width = (value: string) => page.evaluate(value => window.__navigation.emit("ui-storage-changed", { key: "beep.sideWidth", value }), value);
  await width("180");
  await expect.poll(async () => Math.round((await rail.boundingBox())?.width ?? 0)).toBe(180);
  await width("300");
  await expect.poll(async () => Math.round((await rail.boundingBox())?.width ?? 0)).toBe(300);

  await expect(rail.locator(".rail-back b")).toHaveText("widget");
  const label = rail.locator(".pj-active-name");
  await expect(label.locator("b")).toHaveCSS("font-size", await label.evaluate(el => getComputedStyle(el).fontSize));
  await expect(rail).not.toContainText("Running the tests");
  const heights = await rail.locator(".rail-live > .pj-li").evaluateAll(rows => rows.map(row => Math.round(row.getBoundingClientRect().height)));
  expect(new Set(heights).size).toBe(1);

  // Running sessions keep the order they started in, newest first, whatever their activity.
  await expect(rail.locator(".rail-live > .pj-li .t b")).toHaveText(["Busy session", "First notification", "Second notification"]);

  // ⌃Tab steps through them in that order, round to the first.
  const current = rail.locator('.pj-li[aria-current="true"]');
  await page.keyboard.press("Control+Tab");
  await expect(current).toHaveText(/Busy session/);
  const titleStyles = () => rail.locator(".rail-live .t b").evaluateAll(nodes => nodes.map(node => {
    const style = getComputedStyle(node);
    return [style.fontSize, style.fontWeight, node.scrollWidth];
  }));
  const beforeSwitch = await titleStyles();
  await page.keyboard.press("Control+Tab");
  await expect(current).toHaveText(/First notification/);
  expect(await titleStyles()).toEqual(beforeSwitch);
  await page.keyboard.press("Control+Tab");
  await expect(current).toHaveText(/Second notification/);
  await page.keyboard.press("Control+Tab");
  await expect(current).toHaveText(/Busy session/);
  await page.keyboard.press("Control+Shift+Tab");
  await expect(current).toHaveText(/Second notification/);

  await rail.getByPlaceholder("Filter sessions").fill("session 3");
  await expect(past).toHaveText([/Past session 3/]);
});

test("the project sidebar groups single-line sessions under a fixed filter", async ({ page }) => {
  const sessions = Array.from({ length: 40 }, (_, i) => ({ machine_id: "build-box", machine_name: "build-box", id: `past-${i}`, agent: "codex", title: `Past session ${i}`, cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100 - i, external: false, question: null, assistant: false }));
  const idle = { ...sessions[0], id: "idle", title: "Idle session", status: "idle", reply_html: "All <strong>42</strong> tests pass in <code>beep-node</code>.", started_at: 50, changes: { additions: 146, deletions: 21 } };
  const parent = { ...idle, id: "parent", title: "Active children", subagents: 1 };
  await openDesktop(page, false, { project_sessions: [...sessions, idle, parent], center_window_alone: { kind: "project", project: projectName } });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 1" }).first().click();
  const rail = page.locator("#rail"), list = rail.locator(".rail-scroll"), filter = rail.getByPlaceholder("Filter sessions");
  await expect(rail).toBeVisible();
  await expect(list).toHaveCSS("scrollbar-width", "none");
  await expect(list.locator("h4")).toHaveText(["Working3", "Idle1", "Past40"]);
  await expect(rail.locator(".rail-live > .pj-li .t b")).toHaveText(["Active children", "First notification", "Second notification", "Idle session"]);
  const idleRow = rail.locator(".rail-live > .pj-li").filter({ hasText: "Idle session" });
  await expect(idleRow).not.toContainText("tests pass");
  await expect(idleRow.locator(".rail-diff")).toHaveCount(0);
  expect((await idleRow.boundingBox())?.height).toBeLessThan(40);
  await filter.fill("Idle session");
  await expect(list.locator("h4")).toHaveText(["Idle1"]);
  await filter.clear();
  const before = await filter.boundingBox();

  await list.hover();
  await page.mouse.wheel(0, 1000);
  await expect.poll(() => list.evaluate(node => node.scrollTop)).toBeGreaterThan(0);
  expect(await rail.evaluate(node => node.scrollTop)).toBe(0);
  // Rows over the painting dim it.
  await expect(list).not.toHaveAttribute("data-clear");
  expect((await filter.boundingBox())?.y).toBe(before?.y);
  // No row slides up under the filter and the window buttons.
  const top = await list.evaluate(node => node.getBoundingClientRect().top);
  expect(top).toBeGreaterThanOrEqual((before?.y ?? 0) + (before?.height ?? 0));
});

test("closing the current session opens the next running one, then the project once none is left", async ({ page }, info) => {
  const modifier = info.project.name === "Windows" ? "Control" : "Meta";
  const past = { machine_id: "build-box", machine_name: "build-box", id: "past-0", agent: "codex", title: "Past session 0", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null, assistant: false };
  const project = { name: projectName, url: "https://example.test/example/widget", machine_id: past.machine_id, machine_name: past.machine_name, folder: past.cwd, cloned: true };
  const first = { ...past, kind: "agent", id: "notice-one", title: "First notification", status: "working" };
  const second = { ...first, id: "notice-two", title: "Second notification", status: "idle" };
  await openDesktop(page, false, { project_sessions: [past], center_home: { machines: [], projects: [project], running: [first, second], needs_you: [] }, center_window_alone: { kind: "project", project: projectName } });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 0" }).click();
  const rail = page.locator("#rail"), current = rail.locator('.pj-li[aria-current="true"]');
  await expect(rail.locator(".rail-live > .pj-li .t b")).toHaveText(["First notification", "Second notification"]);
  await rail.locator(".rail-live > .pj-li").filter({ hasText: "Second notification" }).click();
  await expect(current).toHaveText(/Second notification/);

  // The last one hands over round to the first; the last one left goes to the project, its
  // sessions still beside it.
  await current.click({ button: "middle" });
  await expect(current).toHaveText(/First notification/);
  await page.keyboard.press(`${modifier}+Shift+w`);
  await expect(rail.locator(".rail-live")).toHaveCount(0);
  await expect(page.getByRole("heading", { level: 2, name: projectName })).toBeVisible();
});

test("middle-click closes only an idle session and restores it on failure", async ({ page }) => {
  const past = { machine_id: "build-box", machine_name: "Build box", id: "past", agent: "codex", title: "Past session", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 1, external: false, question: null };
  const idle = { ...past, id: "idle", title: "Idle session", status: "idle" };
  const external = { ...idle, id: "external", title: "External session", external: true };
  await openDesktop(page, false, { project_sessions: [past, idle, external], center_window_alone: { kind: "project", project: projectName } });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session" }).click();
  const rail = page.locator("#rail");
  const current = rail.locator('.pj-li[aria-current="true"]');
  const target = rail.getByRole("button", { name: /Idle session/ });
  const closes = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer"));

  await current.click({ button: "middle" });
  await rail.getByRole("button", { name: /Second notification/ }).click({ button: "middle" });
  await rail.getByRole("button", { name: /External session/ }).click({ button: "middle" });
  expect(await closes()).toEqual([]);

  await page.evaluate(() => window.__navigation.rejectOnce("agent_steer", "Close refused"));
  await target.click({ button: "middle" });
  await expect(page.getByRole("alert")).toContainText("Close refused");
  await expect(target).toBeVisible();

  await target.click({ button: "middle" });
  await expect(target).toHaveCount(0);
  await expect(current).toHaveText(/Past session/);
  await expect(rail.getByRole("button", { name: /First notification/ })).toBeVisible();
  const close = { command: "agent_steer", args: { machineId: "build-box", agent: "codex", session: "idle", steer: "close" } };
  expect(await closes()).toEqual([close, close]);
});

test("the project's sessions end on its painting and a card of its pull requests, issues, Actions and machines", async ({ page }) => {
  const past = { machine_id: "build-box", machine_name: "build-box", id: "past-0", agent: "codex", title: "Past session 0", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null, assistant: false };
  // The default skin paints nothing.
  await seedUiStorage(page, { "beep.skin": "linear" });
  await openDesktop(page, false, { project_sessions: [past], center_window_alone: { kind: "project", project: projectName } });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 0" }).click();
  const rail = page.locator("#rail"), card = rail.locator(".rail-card");
  await expect(rail.locator("canvas.painted-art")).toHaveCount(1);
  // With no row over it, the painting shows clearer.
  await expect(rail.locator(".rail-scroll[data-clear]")).toHaveCount(1);
  await expect(card.locator(".rail-card-li")).toHaveText([/Pull requests/, /Issues/, /Actions/, /Machines\s*1\/1/]);

  // Each opens that part of the project's page, with the sessions still beside it.
  await card.getByRole("button", { name: /Issues/ }).click();
  await expect(page.getByRole("heading", { level: 2, name: projectName })).toBeVisible();
  await expect(rail).toBeVisible();
  await card.getByRole("button", { name: /Pull requests/ }).click();
  await expect(page.locator(".pj-det")).toContainText("No open pull requests.");
  await expect(rail).toBeVisible();
  // The project's name goes back to its page.
  await rail.locator(".rail-back").click();
  await expect(page.locator(".pj-strip")).toBeVisible();
  await expect(rail).toBeVisible();
});

test("a project window shows its sessions in the sidebar's place, and its Back clears the traffic lights without room for them", async ({ page }, info) => {
  const modifier = info.project.name === "Windows" ? "Control" : "Meta";
  await page.setViewportSize({ width: 1400, height: 800 });
  await openDesktop(page, false, { center_window_alone: { kind: "project", project: projectName } });
  const rail = page.locator("#rail");
  await expect(rail).toBeVisible();
  await expect(rail.locator(".cc-side-toggle")).toBeHidden();
  await expect(page.locator("#side")).toBeHidden();

  await rail.locator(".rail-live > .pj-li").first().click();
  await expect(rail.locator('.pj-li[aria-current="true"]')).toHaveText(/First notification/);
  await expect(page.locator("#pw-back")).toBeHidden();
  // There is no sidebar to swap them for.
  await page.keyboard.press(`${modifier}+e`);
  await expect(rail).toBeVisible();

  await page.setViewportSize({ width: 640, height: 800 });
  await expect(rail).toBeHidden();
  const back = page.locator("#pw-back");
  await expect(back).toBeVisible();
  expect((await back.boundingBox())?.x ?? 0).toBeGreaterThanOrEqual(78);
});

test("a project window's rail keeps following the project and updates Actions from live snapshots", async ({ page }) => {
  const run = (id: number, state: string) => ({
    id, number: id, workflow: "CI", title: `Run ${id}`, branch: "main", event: "push", actor: "kim",
    state, url: `https://example.test/example/widget/actions/runs/${id}`, started_at: 1, finished_at: state === "running" ? null : 2, progress: null, host: "github.com",
  });
  const initialRuns = { runs: [run(1, "passed"), run(2, "passed")], checks: [], synced_at: 1, error: null, rate_limited_until: null, hosts: [] };
  const past = { machine_id: "build-box", machine_name: "build-box", id: "past-0", agent: "codex", title: "Past session 0", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null, assistant: false };
  await openDesktop(page, false, { project_sessions: [past], center_project_runs: initialRuns, center_window_alone: { kind: "project", project: projectName } });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 0" }).click();

  const rail = page.locator("#rail"), actions = rail.locator(".rail-card").getByRole("button", { name: /Actions/ });
  await expect(actions).toContainText("2");

  const follows = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "follow_project" || call.command === "unfollow_project"));
  await expect.poll(async () => (await follows()).map(call => call.command)).toEqual(["follow_project"]);
  const projectId = String((await follows())[0]?.args.projectId ?? "");
  expect(projectId).not.toBe("");

  const activeRuns = { runs: [run(3, "running"), run(4, "running"), run(1, "passed")], checks: [], synced_at: 2, error: null, rate_limited_until: null, hosts: [] };
  await page.evaluate(({ projectId, activeRuns }) => window.__navigation.emit("project-live", {
    project_id: projectId, live: false, polling_why: null, lists: false, runs: true,
    views: [{ command: "center_project_runs", args: { projectId }, value: activeRuns }],
  }), { projectId, activeRuns });
  await expect(actions).toContainText("2 running");

  // Hiding the window unfollows; showing it again while in the session follows again.
  await page.evaluate(() => window.__navigation.emit("center-hidden", null));
  await expect.poll(async () => (await follows()).map(call => call.command)).toEqual(["follow_project", "unfollow_project"]);
  await page.evaluate(() => window.__navigation.emit("center-shown", null));
  await expect.poll(async () => (await follows()).map(call => call.command)).toEqual(["follow_project", "unfollow_project", "follow_project"]);
});

test("leaving a project's page for Home stops following the project", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  const follows = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "follow_project" || call.command === "unfollow_project").map(call => call.command));
  await expect.poll(follows).toEqual(["follow_project"]);
  await page.locator("#side").getByRole("button", { name: "Home", exact: true }).click();
  await expect.poll(follows).toEqual(["follow_project", "unfollow_project"]);
});

test("⇧⌘E hides the left panel completely on Home and in sessions, with a header button to restore it @windows", async ({ page }, info) => {
  const modifier = info.project.name === "Windows" ? "Control" : "Meta";
  const sessions = [{ machine_id: "build-box", machine_name: "build-box", id: "past-0", agent: "codex", title: "Past session 0", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null, assistant: false }];
  await openDesktop(page, false, { project_sessions: sessions });
  await page.evaluate(() => { document.documentElement.dataset.material = "vibrant"; });
  const win = page.locator(".cwin"), side = page.locator("#side"), grip = page.locator("#side-grip"), main = page.locator("#main");

  // Home: hides the sidebar to 0px, clears traffic lights, and restores via the header icon button.
  await expect(side).toBeVisible();
  await expect(page.locator(".cc-side-show")).toHaveCount(0);
  await page.keyboard.press(`${modifier}+Shift+E`);
  await expect(win).toHaveClass(/side-hidden/);
  await expect(side).toBeHidden();
  await expect(grip).toBeHidden();
  expect((await main.boundingBox())?.x ?? 99).toBeLessThanOrEqual(10);
  expect(await page.evaluate(() => window.__navigation.storage()["beep.sideHidden"])).toBe("1");

  const showHome = page.getByRole("button", { name: "Show sidebar" });
  await expect(showHome).toBeVisible();
  expect((await showHome.boundingBox())?.x ?? 0).toBeGreaterThanOrEqual(78);
  await showHome.click();
  await expect(win).not.toHaveClass(/side-hidden/);
  await expect(side).toBeVisible();
  await expect(page.locator(".cc-side-show")).toHaveCount(0);
  expect(await page.evaluate(() => window.__navigation.storage()["beep.sideHidden"])).toBe("0");

  // A session hides the sidebar on its own, its button beside the title, and keeps the choice made there.
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 0" }).click();
  await expect(page.locator(".ag-head")).toBeVisible();
  await expect(page.locator("#rail")).toBeHidden();
  await expect(side).toBeHidden();
  await expect(grip).toBeHidden();
  const show = page.getByRole("button", { name: "Show sidebar" });
  await expect(show).toBeVisible();
  expect((await show.boundingBox())?.x ?? 0).toBeGreaterThanOrEqual(78);
  const headBox = await page.locator(".ag-head").boundingBox();
  const btnBox = await show.boundingBox();
  expect((btnBox?.x ?? 0) + (btnBox?.width ?? 0)).toBeLessThanOrEqual((headBox?.x ?? 0) + 2);

  await show.click();
  await expect(page.locator("#rail")).toBeVisible();
  await expect(side).toBeHidden();
  await expect(page.locator(".cc-side-show")).toHaveCount(0);
  await page.keyboard.press(`${modifier}+Shift+E`);
  await expect(page.locator("#rail")).toBeHidden();
  expect(await page.evaluate(() => window.__navigation.storage()["beep.sideHidden"])).toBe("0");
});

test("⇧⌘E hides and restores a detached project window's sessions rail @windows", async ({ page }, info) => {
  const modifier = info.project.name === "Windows" ? "Control" : "Meta";
  await page.setViewportSize({ width: 1400, height: 800 });
  await openDesktop(page, false, { center_window_alone: { kind: "project", project: projectName } });
  const rail = page.locator("#rail");
  await expect(rail).toBeVisible();

  await page.keyboard.press(`${modifier}+Shift+E`);
  await expect(rail).toBeHidden();
  const showAlone = page.getByRole("button", { name: "Show sidebar" });
  await expect(showAlone).toBeVisible();
  expect((await showAlone.boundingBox())?.x ?? 0).toBeGreaterThanOrEqual(78);

  await showAlone.click();
  await expect(rail).toBeVisible();
  await expect(page.locator(".cc-side-show")).toHaveCount(0);

  // Without Shift too: the window has no sidebar to fold.
  await page.keyboard.press(`${modifier}+e`);
  await expect(rail).toBeHidden();
  await page.keyboard.press(`${modifier}+e`);
  await expect(rail).toBeVisible();
});
