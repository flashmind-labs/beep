import { expect, test } from "@playwright/test";
import { openDesktop, pushHome } from "./harness.ts";

test("sidebar navigation keeps focus and scroll during Home updates", async ({ page }) => {
  await openDesktop(page);
  const home = page.locator("#side").getByRole("button", { name: "All work", exact: true });
  await expect(home).toBeVisible();
  const scroll = await page.locator("#side-content").evaluate(element => { element.style.maxHeight = "80px"; element.scrollTop = 30; return element.scrollTop; });
  expect(scroll).toBeGreaterThan(0);
  await home.evaluate(element => (element as HTMLElement).focus({ preventScroll: true }));
  await home.evaluate(element => { (window as any).__sidebarHome = element; });
  await pushHome(page);
  await expect(home).toBeFocused();
  expect(await page.locator("#side-content").evaluate(element => element.scrollTop)).toBe(scroll);
  expect(await home.evaluate(element => element === (window as any).__sidebarHome)).toBe(true);
  const toggle = page.getByRole("button", { name: "Collapse sidebar" });
  await toggle.click();
  await expect(page.getByRole("button", { name: "Expand sidebar" })).toBeVisible();
  await expect(home.locator("svg")).toBeVisible();
  await page.getByRole("button", { name: "Expand sidebar" }).click();
  await expect(home.getByText("All work")).toBeVisible();
});

test("sidebar conversations and foot buttons keep focus on refresh", async ({ page }) => {
  await openDesktop(page);
  const conversation = page.locator("#side .cc-conv").filter({ hasText: "Second notification" });
  const settings = page.locator("#side .cc-foot").getByRole("button", { name: "Settings", exact: true });
  for (const [control, sentinel] of [[conversation, "team/sentinel"], [settings, "team/second-sentinel"]] as const) {
    await expect(control).toBeVisible();
    await control.focus();
    await control.evaluate(element => { (window as any).__sidebarRow = element; });
    await pushHome(page, undefined, sentinel);
    await expect(control).toBeFocused();
    expect(await control.evaluate(element => element === (window as any).__sidebarRow)).toBe(true);
  }
});

test("the foot's machines button keeps focus when a machine changes", async ({ page }) => {
  const machine = (id: string, name: string) => ({ id, name, online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null });
  const home = { machines: [machine("one", "Build box"), machine("two", "Test box")], projects: [], running: [], needs_you: [] };
  await openDesktop(page, false, { center_home: null });
  await page.evaluate(value => { window.__navigation.respond("center_home", value); window.__navigation.notify("home"); }, home);
  const button = page.locator("#side .cc-foot .machines");
  await expect(button).toHaveText("2 of 2 machines online");
  await button.focus();
  await button.evaluate(element => { (window as any).__sidebarMachine = element; });
  await page.evaluate(value => { window.__navigation.respond("center_home", value); window.__navigation.notify("home"); }, { ...home, machines: [{ ...home.machines[0], online: false }, home.machines[1]] });
  await expect(button).toHaveText("1 of 2 machines online");
  await expect(button).toBeFocused();
  expect(await button.evaluate(element => element === (window as any).__sidebarMachine)).toBe(true);
});

test("sidebar project rows retain focus and update another project", async ({ page }) => {
  const project = (name: string) => ({ name, url: `https://example.test/${name}`, machine_id: "box", machine_name: "Build box", folder: `/srv/${name}`, cloned: true });
  const home = { machines: [], projects: [project("team/alpha"), project("team/beta")], running: [], needs_you: [] };
  await openDesktop(page, false, { center_home: home });
  const beta = page.locator("#side .cc-grp.projects").getByRole("button", { name: "team/beta", exact: true });
  await expect(beta).toBeVisible();
  await beta.focus();
  await beta.evaluate(element => { (window as any).__sidebarProject = element; });
  await page.evaluate(value => { window.__navigation.respond("center_home", value); window.__navigation.notify("home"); }, { ...home, projects: [{ ...home.projects[0], machine_name: "Changed box" }, home.projects[1]] });
  await expect(page.locator("#side .cc-grp.projects").getByRole("button", { name: "team/alpha", exact: true })).toHaveAttribute("title", /Changed box/);
  await expect(beta).toBeFocused();
  expect(await beta.evaluate(element => element === (window as any).__sidebarProject)).toBe(true);
});

test("middle-click on a sidebar project opens a project window", async ({ page }) => {
  const project = { name: "team/widget", url: "https://example.test/team/widget", machine_id: "box", machine_name: "Build box", folder: "/srv/widget", cloned: true };
  await openDesktop(page, false, { center_home: { machines: [], projects: [project], running: [], needs_you: [] } });
  const row = page.locator("#side .cc-grp.projects").getByRole("button", { name: "team/widget", exact: true });
  await row.click({ button: "middle" });
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "center_open_window" && JSON.stringify(call.args.alone) === JSON.stringify({ kind: "project", project: "team/widget" })))).toBe(true);
});

test("project conflict counts line up with the counts of the links above", async ({ page }) => {
  const approval = { kind: "agent", machine_id: "build-box", machine_name: "build-box", agent: "codex", session: "notice-one", title: "Deploy notes", question: { id: 1, text: "Send the draft?", detail: null, options: [] } };
  const machine = { machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", status: "in_sync", files: 18, bytes: 0, pending: 0, conflicts: ["notes (conflict 12345678).txt"], error: null, hint: null, paused: false, progress: null, waiting: [], can_resolve: true, can_start_over: false, git_only: false };
  const project = { name: "example/widget", url: "", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
  await openDesktop(page, false, {
    center_home: { machines: [], projects: [project], running: [], needs_you: [approval] },
    project_sync: [{ project: project.name, machine_id: "build-box", status: "in_sync", files: 18, pending: 0, error: null }],
    project_sync_detail: { project: project.name, pinned: false, paused: false, machines: [machine] },
  });
  const link = page.locator("#side .cc-si", { hasText: "All work" }).locator(".n");
  const count = page.locator("#side .cc-chat .n").first();
  await expect(count).toBeVisible();
  const right = async (n: typeof link) => Math.round((await n.boundingBox())!.x + (await n.boundingBox())!.width);
  expect(await right(count)).toBe(await right(link));
});
