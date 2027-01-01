import { expect, test } from "@playwright/test";
import { exampleSession, openDesktop, projectName } from "./harness.ts";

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
  expect(await main.evaluate(el => el.getAnimations().length)).toBeGreaterThan(0);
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

  // Entering and leaving a session swaps the sidebar layout at once without sliding `#main` or `#side`.
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 0" }).click();
  expect(await main.evaluate(el => el.getAnimations().length)).toBe(0);
  expect(await side.evaluate(el => el.getAnimations().length)).toBe(0);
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
  expect(await main.evaluate(el => el.getAnimations().length)).toBeGreaterThan(0);
  await expect(page.locator("#rail")).toBeVisible();
  await expect(side).toBeHidden();
  await expect(page.locator(".cc-side-show")).toHaveCount(0);
  await page.keyboard.press(`${modifier}+Shift+E`);
  await expect(page.locator("#rail")).toBeHidden();
  expect(await page.evaluate(() => window.__navigation.storage()["beep.sideHidden"])).toBe("0");

  await page.getByRole("button", { name: "Back" }).click();
  expect(await main.evaluate(el => el.getAnimations().length)).toBe(0);
  await expect(win).not.toHaveClass(/side-hidden/);
  await expect(side).toBeVisible();
});

test("the rail lists what a chat started under it: what runs or asks always, a finished one only while it is open", async ({ page }) => {
  const lead = exampleSession({ id: "lead", title: "Lead chat", status: "idle", question: null });
  const parent = { machine_id: lead.machine_id, id: lead.id, key: "", independent: false, root: lead.id, root_machine_id: lead.machine_id };
  const child = (id: string, title: string, status: string) => ({ ...lead, id, title, status, parent });
  const working = child("working", "Working child", "working"), asking = child("asking", "Asking child", "asking"), done = { ...child("done", "Finished child", "ended"), started_at: 0, last_activity: 0 };
  const project = { name: projectName, url: "https://example.test/example/widget", machine_id: lead.machine_id, machine_name: lead.machine_name, folder: lead.cwd, cloned: true };
  const other = { ...lead, id: "other", title: "Other chat", started_at: 1 };
  const home = { machines: [], projects: [project], running: [lead, other].map(row => ({ ...row, kind: "agent" })), needs_you: [] };
  const view = { session: lead, plan: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null, entries: [] };
  await openDesktop(page, false, {
    center_home: home, agent_sessions: [lead, other, working, asking], agent_deletable: true, project_sessions: [], agent_view: view,
    agent_views: Object.fromEntries([lead, other, working, asking, done].map(session => [session.id, { ...view, session }])),
    agent_family: { agents: [lead, working, asking, done].map(row => ({ ...row, tokens: 1, turns: 1 })), turns: [], more: false },
    center_window_alone: { kind: "project", project: projectName },
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), other);
  const rail = page.locator("#rail"), rows = rail.locator(".rail-live > .pj-li .t b"), kids = rail.locator(".pj-li.kid .t b");

  await expect(kids).toHaveText(["Working child", "Asking child"]);
  await expect(rail.locator(".rail-scroll > h4 .n")).toHaveText(["2"]);

  await rail.locator(".pj-li").filter({ hasText: "Lead chat" }).click();
  await expect(kids).toHaveText(["Working child", "Asking child"]);

  // The open one stays while the family is asked again for its page.
  await page.evaluate(() => window.__navigation.hold("agent_family"));
  await page.evaluate(agent => window.__navigation.open({ agent }), done);
  await expect(rail.locator('.pj-li[aria-current="true"] .t b')).toHaveText("Finished child");
  await expect(kids).toHaveCount(3);
  await expect(rail.locator(".pj-li.kid").filter({ hasText: "Finished child" })).not.toContainText(/\d d/);
  await expect(rows.first()).toHaveText("Lead chat");
  await page.evaluate(() => window.__navigation.release("agent_family"));

  // A chat stays while a subitem matches the filter.
  const filter = rail.getByPlaceholder("Filter sessions");
  await filter.fill("finished");
  await expect(rows.first()).toHaveText("Lead chat");
  await expect(rail).not.toContainText("Other chat");
  await filter.fill("");

  await rail.locator(".pj-li.kid").filter({ hasText: "Finished child" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(kids).toHaveText(["Working child", "Asking child"]);

  await rail.locator(".pj-li").filter({ hasText: "Other chat" }).click();
  await expect(kids).toHaveText(["Working child", "Asking child"]);

  // The rail follows a child's state beside the project's page too.
  await rail.locator(".rail-back:not(.all)").click();
  await expect(page.getByRole("heading", { level: 2, name: projectName })).toBeVisible();
  await page.evaluate(sessions => { window.__navigation.respond("agent_sessions", sessions); window.__navigation.notify("home"); }, [lead, other, { ...working, status: "ended" }, asking]);
  await expect(kids).toHaveText(["Asking child"]);
});
