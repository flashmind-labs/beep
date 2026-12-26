import { expect, test } from "@playwright/test";
import { openDesktop, pushHome, seedUiStorage } from "./harness.ts";

test("Home refresh retains its tab, focus, content and scroll", async ({ page }) => {
  const home = { machines: [], projects: [], running: [], needs_you: [], coming_up: null,
    updates: Array.from({ length: 40 }, (_, id) => ({ id, summary: `Update ${id}`, app: "app", app_name: "App", at: 1 })) };
  await openDesktop(page, false, { center_home: home });
  const tab = page.getByRole("tab", { name: "Board" });
  await expect(tab).toBeVisible();
  await page.evaluate(() => {
    const view = document.querySelector<HTMLElement>("#view")!;
    view.scrollTop = 500;
    (window as any).__homeScroll = view.scrollTop;
    (window as any).__homeTab = document.querySelector('[role="tab"]');
  });
  await tab.focus();
  await pushHome(page, home);
  await expect.poll(() => page.evaluate(() => document.querySelector("#view")!.scrollTop)).toBe(await page.evaluate(() => (window as any).__homeScroll));
  await expect(tab).toBeFocused();
  expect(await page.evaluate(() => document.querySelector('[role="tab"]') === (window as any).__homeTab)).toBe(true);
  await page.getByRole("tab", { name: "Machines" }).click();
  await expect(page.locator("#sec-machines")).toBeVisible();
});

test("Git items retain a focused row during a Home refresh", async ({ page }) => {
  const item = (number: number, title: string) => ({ host: "example.test", repo: "org/repo", number, title, kind: "issue", url: `https://example.test/org/repo/issues/${number}`, updated_at: 1, authored: false, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [] });
  const git = { hosts: [{ error: null }], items: [item(1, "First issue"), item(2, "Second issue")] };
  await openDesktop(page, false, { git_items: git });
  await page.getByRole("tab", { name: /^Issues/ }).click();
  const second = page.getByRole("button", { name: /Second issue/ });
  await expect(second).toBeVisible();
  await second.focus();
  await second.evaluate(element => { (window as any).__gitRow = element; });
  await pushHome(page);
  await expect(second).toBeFocused();
  expect(await second.evaluate(element => element === (window as any).__gitRow)).toBe(true);
});

test("A refresh that reorders repositories keeps their columns, and a failed import shows on a folded one", async ({ page }) => {
  await seedUiStorage(page, { "beep.git.sort": "repository" });
  const item = (repo: string, number: number, updated_at: number) => ({ host: "example.test", repo, number, title: `Change ${number}`, kind: "issue", url: `https://example.test/${repo}/issues/${number}`, updated_at, authored: false, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [] });
  const machine = { id: "one", name: "build-box", online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null };
  const git = (first: number) => ({ hosts: [{ error: null }], items: [item("other/first", 1, first), item("other/second", 2, 50), item("other/third", 3, 40)] });
  await openDesktop(page, false, { center_home: { machines: [machine], projects: [], running: [], needs_you: [] }, git_items: git(60) });
  await page.getByRole("tab", { name: /^Issues/ }).click();

  const row = page.locator("#sec-issues").getByRole("button", { name: /Change 2$/ }), groups = page.locator("#sec-issues .pj-active");
  await row.focus();
  await page.evaluate(value => window.__navigation.notify("forge", [{ command: "git_items", value }]), git(10));
  await expect.poll(() => groups.filter({ hasText: "other/first" }).evaluate(group => getComputedStyle(group).order)).toBe("2");
  await expect(row).toBeFocused();

  const first = groups.filter({ hasText: "other/first" });
  await first.getByRole("button", { name: "other/first", exact: true }).click();
  await page.evaluate(() => window.__navigation.rejectAll("import_project"));
  await first.hover();
  await first.getByRole("button", { name: "Import other/first" }).click();
  await expect(first.locator(".pl-bad")).toBeVisible();
  await expect(first.locator(".it")).toHaveCount(0);
});

test("Home lists pull requests and issues in separate tabs as a group per repository, with their buttons under the pointer", async ({ page }) => {
  await seedUiStorage(page, { "beep.git.sort": "repository" });
  const item = (number: number, kind: string, repo = "example/widget") => ({ host: "example.test", repo, number, title: `Change ${number}`, kind, url: `https://example.test/${repo}/${number}`, updated_at: number, authored: false, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: ["bug"] });
  const many = Array.from({ length: 30 }, (_, index) => item(10 + index, "issue", "other/long"));
  await openDesktop(page, false, { git_items: { hosts: [{ error: null }], items: [item(1, "pull_request"), item(2, "issue"), item(3, "issue"), ...many] }, agent_hosts: [] });

  await page.getByRole("tab", { name: /^PRs\s+1$/ }).click();
  const prCards = page.locator("#sec-prs .pj-active"), prCard = prCards.filter({ hasText: "example/widget" });
  await expect(prCards).toHaveCount(1);
  await expect(prCard.locator("h4")).toContainText("1");
  await expect(prCard.locator(".it")).toHaveCount(1);

  const row = prCard.locator(".it", { hasText: "Change 1" }), review = row.getByRole("button", { name: "Review", exact: true });
  await expect(review).toHaveCount(0);
  await row.hover();
  await expect(review).toBeVisible();

  await page.getByRole("tab", { name: /^Issues\s+32$/ }).click();
  const issueCards = page.locator("#sec-issues .pj-active"), issueCard = issueCards.filter({ hasText: "example/widget" });
  await expect(issueCards).toHaveCount(2);
  await expect(issueCard.locator("h4")).toContainText("2");
  await expect(issueCard.locator(".it")).toHaveCount(2);

  // Two repositories share the rows: the longer one keeps the rest behind a button.
  const long = issueCards.filter({ hasText: "other/long" });
  await expect(long.locator(".it")).toHaveCount(25);
  await long.getByRole("button", { name: "Show 5 more in other/long" }).click();
  await expect(long.locator(".it")).toHaveCount(30);
  await long.getByRole("button", { name: "Show fewer in other/long" }).click();
  await expect(long.locator(".it")).toHaveCount(25);

  await long.getByRole("button", { name: /^other\/long/ }).click();
  await expect(long.locator(".it")).toHaveCount(0);
});

test("A pull request an agent reviewed opens that review from its row, and is reviewed again from its menu", async ({ page }) => {
  const pr = (number: number) => ({ host: "example.test", repo: "example/widget", number, title: `Change ${number}`, kind: "pull_request", url: `https://example.test/example/widget/pull/${number}`, updated_at: 100 - number, authored: false, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [] });
  const review = (number: number, status: string) => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id: `review-${number}`, agent: "codex", title: `Review #${number}`, cwd: "/srv/project", status, doing: null, started_at: 1, last_activity: 100, external: false, question: null });
  await openDesktop(page, false, { git_items: { hosts: [{ error: null }], items: [pr(1), pr(2), pr(3)] }, agent_hosts: [], agent_sessions: [review(1, "ended"), review(2, "working")] });
  await page.getByRole("tab", { name: /^PRs/ }).click();

  const row = (number: number) => page.locator("#sec-prs .it", { hasText: `Change ${number}` });
  const open = (number: number) => row(number).getByRole("button", { name: "Open review" });
  const opened = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_view" && call.args.session === "review-1").length);

  await row(3).hover();
  await expect(row(3).getByRole("button", { name: "Review", exact: true })).toBeVisible();
  await expect(open(3)).toHaveCount(0);
  await row(2).hover();
  await expect(row(2).getByRole("button", { name: /^Reviewing/ })).toBeVisible();
  await expect(open(2)).toHaveCount(0);

  await row(1).hover();
  await open(1).click();
  await expect.poll(opened).toBeGreaterThan(0);

  await page.getByRole("button", { name: "Back", exact: true }).click();
  await row(1).hover();
  await row(1).getByRole("button", { name: "More for #1" }).click();
  await page.getByRole("menuitem", { name: "Review again" }).click();
  const bar = page.locator("textarea:focus");
  await expect(bar).toHaveValue(/example\.test\/example\/widget\/pull\/1|#1/);
});

test("Home PRs defers desktop PR session lookups until hover and handles many authored PRs on phone without freezing", async ({ page }) => {
  const prs = Array.from({ length: 24 }, (_, index) => ({
    host: "example.test", repo: "example/widget", number: index + 1, title: `Authored PR ${index + 1}`,
    kind: "pull_request", url: `https://example.test/example/widget/pull/${index + 1}`, updated_at: 1000 - index,
    authored: true, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [],
  }));
  await openDesktop(page, false, { git_items: { hosts: [{ error: null }], items: prs }, agent_hosts: [], center_find_prompts: [] });
  await page.getByRole("tab", { name: /^PRs/ }).click();
  await expect(page.locator("#sec-prs .it")).toHaveCount(24);

  // Desktop does not start PR session lookups for unhovered rows.
  const lookups = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "center_find_prompts").map(call => call.args.query));
  expect(await lookups()).toEqual([]);

  const first = page.locator("#sec-prs .it", { hasText: "Authored PR 1" }).first();
  await first.hover();
  await expect(first.getByRole("button", { name: "Work on PR", exact: true })).toBeVisible();
  expect(await lookups()).toEqual(["https://example.test/example/widget/pull/1"]);

  // Phone layout mounts row actions up front and resolves all 24 authored PRs without an exponential redraw storm.
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page, false, { git_items: { hosts: [{ error: null }], items: prs }, agent_hosts: [], center_find_prompts: [] });
  await page.getByRole("tab", { name: /^PRs/ }).click();
  await expect(page.locator("#sec-prs .it")).toHaveCount(24);
  await expect(page.locator("#sec-prs .it").first().getByRole("button", { name: "Work on PR", exact: true })).toBeVisible();
  expect((await lookups()).length).toBe(24);

  const name = page.locator("#sec-prs .pj-active-name b").first();
  expect(await name.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true);
});

test("Home keeps pull requests and issues to this week or one day, a day back at a time", async ({ page }) => {
  // A Thursday at noon: Monday of its week is three days back.
  const now = new Date(2026, 0, 15, 12).getTime(), hour = 3_600_000;
  await page.clock.setFixedTime(now);
  const item = (number: number, ago: number) => ({ host: "example.test", repo: "example/widget", number, title: `Change ${number}`, kind: "issue", url: `https://example.test/example/widget/${number}`, updated_at: now - ago, authored: true, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [] });
  await openDesktop(page, false, { git_items: { hosts: [], items: [item(1, hour), item(2, 26 * hour), item(3, 72 * hour), item(4, 240 * hour)] }, agent_hosts: [] });
  await page.getByRole("tab", { name: /^PRs/ }).click();
  await expect(page.locator("#sec-prs")).toContainText("No open pull requests.");

  await page.getByRole("tab", { name: /^Issues/ }).click();
  const rows = page.locator("#sec-issues .it"), period = (name: string | RegExp) => page.getByRole("radio", { name });
  await expect(rows).toHaveCount(4);

  await period("This week").click();
  await expect(rows).toHaveCount(3);

  await period("Today").click();
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("Change 1");
  await expect(page.getByRole("button", { name: "Next day" })).toBeDisabled();

  await page.getByRole("button", { name: "Previous day" }).click();
  await expect(period("Yesterday")).toHaveAttribute("aria-checked", "true");
  await expect(rows).toContainText("Change 2");

  await page.getByRole("button", { name: "Previous day" }).click();
  await expect(period(/Jan 13/)).toHaveAttribute("aria-checked", "true");
  await expect(rows).toHaveCount(0);
  await expect(page.locator("#sec-issues")).toContainText("No issue changed in that time.");

  await page.getByRole("button", { name: "Next day" }).click();
  await expect(rows).toContainText("Change 2");
  await period("All").click();
  await expect(rows).toHaveCount(4);
});

test("Home lists pull requests of every repository in one run, the latest first, with their titles in line", async ({ page }) => {
  const item = (number: number, repo: string) => ({ host: "example.test", repo, number, title: `Change ${number}`, kind: "pull_request", url: `https://example.test/${repo}/${number}`, updated_at: number, authored: false, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [] });
  const repos = ["example/widget", "a/b", "outside/a-repository-with-quite-a-long-name"];
  // An order an older version saved falls back to the latest first.
  await seedUiStorage(page, { "beep.git.sort": "default" });
  await openDesktop(page, false, { git_items: { hosts: [], items: Array.from({ length: 150 }, (_, i) => item(i + 1, repos[i % 3])) }, agent_hosts: [] });
  await page.getByRole("tab", { name: /^PRs/ }).click();
  const rows = page.locator("#sec-prs .it");
  await expect(rows.first()).toContainText("#150");
  await expect(rows.nth(1)).toContainText("#149");
  await expect(rows.first()).toContainText("outside/a-repository-with-quite-a-long-name");
  const lefts = await rows.evaluateAll(all => all.slice(0, 6).map(row => row.querySelector(".t")?.getBoundingClientRect().left));
  expect(new Set(lefts).size).toBe(1);

  // The rest is drawn as it scrolls into reach.
  expect(await rows.count()).toBeLessThan(150);
  await page.locator("#view").evaluate(view => { view.scrollTop = view.scrollHeight; });
  await expect.poll(async () => { await page.locator("#view").evaluate(view => { view.scrollTop = view.scrollHeight; }); return rows.count(); }).toBe(150);
});

test("Home folds quiet repositories in a crowded list, and searches and filters its items", async ({ page }) => {
  await seedUiStorage(page, { "beep.git.sort": "repository" });
  const day = 86_400_000, now = Date.now();
  const item = (repo: string, number: number, ago: number, over = {}) => ({ host: "example.test", repo, number, title: `Change ${number}`, kind: "issue", url: `https://example.test/${repo}/issues/${number}`, updated_at: now - ago * day, authored: false, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [], ...over });
  const items = [
    ...Array.from({ length: 7 }, (_, index) => item("example/busy", index + 1, 1 + index)),
    item("example/mine", 50, 90, { assigned: true, title: "Fix the feed", labels: ["bug", "engine", "testing", "audio"] }),
    ...Array.from({ length: 10 }, (_, index) => item(`example/quiet-${index}`, 100 + index, 60 + index)),
  ];
  const error = `example/lost: Could not read the issues host: ${"unknown host ".repeat(30)}`;
  await openDesktop(page, false, { git_items: { hosts: [{ error }], items }, agent_hosts: [] });
  await page.getByRole("tab", { name: /^Issues/ }).click();
  const section = page.locator("#sec-issues"), rows = section.locator(".it"), group = (name: string) => section.locator(".pj-active").filter({ has: page.getByTitle(name, { exact: true }) });

  const quiet = section.getByRole("button", { name: /^10 quiet repositories/ });
  await expect(section.locator(".pj-active")).toHaveCount(2);
  await expect(group("example/busy").locator(".it")).toHaveCount(5);
  await expect(group("example/mine")).toContainText("1 needs you");
  await expect(rows).toHaveCount(6);
  await quiet.click();
  await expect(section.locator(".pj-active")).toHaveCount(12);
  await group("example/quiet-0").getByRole("button", { name: /^example\/quiet-0/ }).click();
  await expect(rows).toHaveCount(7);

  // A row shows one label, and a failed host takes one line until clicked.
  await expect(group("example/mine").locator(".pj-tag")).toHaveText(["bug", "+3"]);
  const note = section.locator(".git-err"), height = async () => (await note.boundingBox())!.height;
  const line = await height();
  await note.click();
  expect(await height()).toBeGreaterThan(line);

  // A search opens every match, folded or not.
  await page.keyboard.press("/");
  const search = page.getByRole("searchbox", { name: "Search issues" });
  await expect(search).toBeFocused();
  await search.fill("quiet-7");
  await expect(rows).toHaveText(/#107/);
  await search.fill("engine feed");
  await expect(rows).toHaveText(/#50/);
  await search.fill("nothing here");
  await expect(section).toContainText("No issues match.");
  await section.getByRole("button", { name: "Show all" }).click();
  await expect(search).toHaveValue("");
  await expect(rows).toHaveCount(7);

  await section.getByRole("button", { name: "Needs you 1" }).click();
  await expect(rows).toHaveText(/#50/);
});

test("Machines retains a focused terminal action when another machine changes", async ({ page }) => {
  const machine = (id: string, name: string) => ({ id, name, online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null });
  const home = { machines: [machine("one", "Build box"), machine("two", "Test box")], projects: [], running: [], needs_you: [] };
  await openDesktop(page, false, { center_home: home, terminals_all: [] });
  await page.getByRole("tab", { name: "Machines" }).click();
  const terminal = page.locator("#sec-machines .act").nth(1).getByRole("button", { name: "New terminal" });
  await expect(terminal).toBeVisible();
  await terminal.focus();
  await terminal.evaluate(element => { (window as any).__machineAction = element; });
  await page.evaluate(value => { window.__navigation.respond("center_home", value); window.__navigation.notify("home"); }, { ...home, machines: [{ ...home.machines[0], agents: 2 }, home.machines[1]] });
  await expect(page.locator("#m-one")).toContainText("Build box");
  await expect(page.locator("#m-one .mnote")).toHaveText("2 agents");
  await expect(terminal).toBeFocused();
  expect(await terminal.evaluate(element => element === (window as any).__machineAction)).toBe(true);
});

test("Home shows unavailable and recently offline notices", async ({ page }) => {
  const home = { machines: null, projects: [], running: null, needs_you: [] };
  await openDesktop(page, false, { center_home: home });
  await expect(page.getByText("Machines and running sessions could not be read.")).toBeVisible();
  const machine = { id: "one", name: "Build box", online: false, can_host: true, seen_at: Date.now(), version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null };
  await page.evaluate(value => { window.__navigation.respond("center_home", value); window.__navigation.notify("home"); }, { ...home, machines: [machine], running: [] });
  await expect(page.getByText("Build box is offline.")).toBeVisible();
});

test("A machine card folds its quiet projects and keeps the ones that need a look", async ({ page }) => {
  const stats = { sampled_at: 0, disks: [{ path: "/srv", free_bytes: 50, total_bytes: 1000 }], memory_used_mb: 1024, memory_total_mb: 4096, load: null };
  const machine = (id: string, name: string, online: boolean) => ({ id, name, online, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: online ? stats : null });
  const home = { machines: [machine("one", "Build box", true), machine("two", "Test box", false)], projects: [], running: [], needs_you: [] };
  const row = (project: string, status: string) => ({ project, machine_id: "one", status, files: 10, pending: 0, error: null });
  await openDesktop(page, false, { center_home: home, terminals_all: [], project_sync: [row("example/one", "in_sync"), row("example/two", "in_sync"), row("example/three", "failed")] });
  await page.getByRole("tab", { name: "Machines" }).click();
  const card = page.locator("#m-one");
  await expect(card.locator(".mbar.low")).toHaveCount(1);
  await expect(card.getByRole("button", { name: /example\/three/ })).toBeVisible();
  await expect(card.getByRole("button", { name: /example\/one/ })).toHaveCount(0);
  const fold = card.getByRole("button", { name: /3 projects here/ });
  await expect(fold).toHaveAttribute("aria-expanded", "false");
  await fold.click();
  await expect(fold).toHaveAttribute("aria-expanded", "true");
  await expect(card.locator(".mgrid .cc-row")).toHaveCount(3);
  await expect(page.locator("#m-two .mstats")).toHaveCount(0);
  await expect(page.locator("#m-two .mnote")).toContainText("offline");
  await page.getByRole("tab", { name: "Board" }).click();
  await page.getByRole("tab", { name: "Machines" }).click();
  await expect(page.locator("#m-one .mfold")).toHaveAttribute("aria-expanded", "true");
});

test("Home marks a chat with a routine only after its node lists one", async ({ page }) => {
  await openDesktop(page);
  await expect(page.locator("#view .cc-line, #view .bd-card").first()).toBeVisible();
  await expect(page.locator("#view .cc-rmark")).toHaveCount(0);
  const routine = { id: "a1b2c3", session: "notice-one", prompt: "check", schedule: "every 5h", next: 1, created_at: 1, agent: "codex", cwd: "/srv/project" };
  await page.evaluate(data => window.__navigation.publish("routine-list.*", null, data, "build-box"), { Sessions: { Routines: { routines: [routine] } } });
  await expect(page.locator("#view .cc-rmark")).not.toHaveCount(0);
});
