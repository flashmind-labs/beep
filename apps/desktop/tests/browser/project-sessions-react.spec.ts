import { expect, test } from "@playwright/test";
import { allowSelection, openDesktop, projectName } from "./harness.ts";

test("past sessions retain focused rows and scroll on refresh", async ({ page }) => {
  const sessions = Array.from({ length: 20 }, (_, i) => ({ machine_id: "build-box", machine_name: "build-box", id: `past-${i}`, agent: "codex", title: `Past session ${i}`, cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100 - i, external: false, question: null }));
  await openDesktop(page, false, { project_sessions: sessions });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  const row = page.locator('.pj-det .pv-row').filter({ hasText: 'Past session 10' });
  await expect(row).toBeVisible();
  const detail = page.locator('.pj-det');
  await detail.evaluate(el => { el.style.maxHeight = '120px'; el.style.overflow = 'auto'; el.scrollTop = el.scrollHeight; });
  await row.focus();
  await row.evaluate(el => { el.dataset.identity = 'kept'; });
  const top = await detail.evaluate(el => el.scrollTop);
  await page.getByRole('tab', { name: /Sessions/ }).evaluate(el => { if (el instanceof HTMLElement) el.click(); });
  await expect(row).toHaveAttribute('data-identity', 'kept');
  await expect(row).toBeFocused();
  await expect(detail).toHaveJSProperty('scrollTop', top);
  await row.click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Copy id' })).toBeVisible();
  await page.keyboard.press('Escape');
  const tab = page.getByRole('tab', { name: /Sessions/ });
  await tab.focus();
  await tab.evaluate(el => { (el as HTMLElement).dataset.identity = 'kept'; (el as HTMLElement).click(); });
  await expect(tab).toHaveAttribute('data-identity', 'kept');
  await expect(tab).toBeFocused();
  await expect(row).toHaveAttribute('data-identity', 'kept');
  await row.scrollIntoViewIfNeeded();
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  await row.click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Copy id' })).toBeVisible();
  await page.keyboard.press('Escape');
  await row.press('Enter');
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === 'agent_view' && call.args.session === 'past-10'))).toBe(true);
});

test("large past session lists virtualize while retaining the focused row", async ({ page }) => {
  const sessions = Array.from({ length: 600 }, (_, i) => ({ machine_id: "build-box", machine_name: "build-box", id: `past-${i}`, agent: "codex", title: `Past session ${i}`, cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 1000 - i, external: false, question: null }));
  await openDesktop(page, false, { project_sessions: sessions });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  const detail = page.locator('.pj-det');
  const rows = detail.locator('.pv-row');
  await expect(rows.first()).toBeVisible();
  await expect.poll(() => rows.count()).toBeLessThan(100);
  const focused = rows.first();
  await focused.focus();
  for (let i = 1; i <= 25; i++) {
    await page.keyboard.press('Tab');
    await expect(detail.locator(`.pv-row[data-index="${i}"]`)).toBeFocused();
  }
  await detail.evaluate(el => { el.scrollTop = 0; });
  await expect(detail.locator('.pv-row[data-index="0"]')).toBeVisible();
  await detail.locator('.pv-row[data-index="0"]').focus();
  await focused.evaluate(el => { (el as HTMLElement).dataset.identity = 'kept'; });
  await detail.evaluate(el => { el.scrollTop = el.scrollHeight; });
  await expect.poll(() => rows.count()).toBeLessThan(100);
  await expect(focused).toHaveAttribute('data-identity', 'kept');
  await expect(focused).toBeFocused();
  await expect(detail.getByText('Past session 599', { exact: true })).toBeVisible();
  await detail.evaluate(el => { el.scrollTop = 0; });
  await allowSelection(page);
  await focused.evaluate(el => {
    (document.activeElement as HTMLElement | null)?.blur();
    const range = document.createRange(), selection = document.getSelection();
    const text = el.querySelector<HTMLElement>('.t')!;
    range.selectNodeContents(text);
    selection?.removeAllRanges(); selection?.addRange(range);
  });
  await expect.poll(() => focused.evaluate(el => document.getSelection()?.containsNode(el, true))).toBe(true);
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  await detail.evaluate(el => { el.scrollTop = el.scrollHeight; });
  await expect(focused).toHaveAttribute('data-identity', 'kept');
  await expect.poll(() => focused.evaluate(el => document.getSelection()?.containsNode(el, true))).toBe(true);
  await page.evaluate(() => document.getSelection()?.removeAllRanges());
  await page.locator('.pj-list .pj-li[title="Git"]').click();
  await page.locator('.gh-back').click();
  await page.locator('.pj-strip button').filter({ hasText: 'Sessions' }).click();
  await expect(detail.locator('.pv-row').first()).toBeVisible();
  await detail.evaluate(el => { el.scrollTop = el.scrollHeight; });
  await expect(detail.getByText('Past session 599', { exact: true })).toBeVisible();
});

test("newer sessions keep the visible session anchored", async ({ page }) => {
  const sessions = Array.from({ length: 600 }, (_, i) => ({ machine_id: "build-box", machine_name: "build-box", id: `past-${i}`, agent: "codex", title: `Past session ${i}`, cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 1000 - i, external: false, question: null }));
  await openDesktop(page, false, { project_sessions: sessions });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  const detail = page.locator('.pj-det');
  await expect(detail.locator('.pv-row').first()).toBeVisible();
  await detail.evaluate(el => { el.scrollTop = 10000; });
  await expect.poll(() => detail.locator('.pv-row').first().getAttribute('data-index').then(Number)).toBeGreaterThan(0);
  const key = await detail.evaluate(el => [...el.querySelectorAll<HTMLElement>('.pv-row')].find(row => row.getBoundingClientRect().top >= el.getBoundingClientRect().top)?.dataset.key);
  expect(key).toBeTruthy();
  const anchor = detail.locator(`.pv-row[data-key="${key}"]`);
  await expect(anchor).toBeVisible();
  const before = await anchor.evaluate(el => el.getBoundingClientRect().top);
  const index = Number(await anchor.getAttribute('data-index'));
  await page.evaluate(({ rows, project }) => {
    window.__navigation.emit('session-list', { list: { project }, sessions: [{ ...rows[0], id: 'newer', title: 'Newer', last_activity: 2000 }, ...rows] });
  }, { rows: sessions, project: projectName });
  await expect(anchor).toHaveAttribute('data-index', String(index + 1));
  await expect(anchor).toBeVisible();
  await expect.poll(() => anchor.evaluate((el, top) => Math.abs(el.getBoundingClientRect().top - top), before)).toBeLessThan(2);
});


test("closed sessions appear in project history as soon as the machine reports ended", async ({ page }) => {
  const session = { machine_id: "build-box", machine_name: "build-box", id: "closing-session", agent: "codex", title: "Recently closed", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: Date.now(), external: false, question: null };
  await openDesktop(page, false, { project_sessions: [session], agent_sessions: [session] });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  const row = page.locator('#sec-project-agents .cc-line').filter({ hasText: session.title });
  await row.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Close session", exact: true }).click();
  await expect(row).toHaveCount(0);

  await page.evaluate(({ ended, project }) => {
    window.__navigation.respond("agent_sessions", [ended]);
    window.__navigation.notify("home", [{ command: "agent_sessions", value: [ended] }]);
    window.__navigation.emit("session-list", { list: { project }, sessions: [ended] });
  }, { ended: { ...session, status: "ended" }, project: projectName });
  await page.locator('.pj-list .pj-li[title="Sessions"]').click();
  await expect(page.locator('.pj-det .pv-row').filter({ hasText: session.title })).toBeVisible();
  await expect(page.locator('.pj-list .pj-li[title="Sessions"]')).toContainText("1 past");
});

test("a saved title shows in the project's sessions from the event", async ({ page }) => {
  const row = { machine_id: "build-box", machine_name: "build-box", id: "past-1", agent: "codex", title: "First session", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null };
  await openDesktop(page, false, { project_sessions: [row] });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await expect(page.getByText("First session", { exact: true })).toBeVisible();
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "project_sessions").length);
  const before = await reads();

  await page.evaluate(() => window.__navigation.emit("agent-title-changed", { machine_id: "build-box", agent: "codex", session: "past-1", title: "Renamed session" }));
  await expect(page.getByText("Renamed session", { exact: true })).toBeVisible();
  expect(await reads()).toBe(before);
});

test("a project's session list is let go when its page goes away, not while it shows", async ({ page }) => {
  const row = { machine_id: "build-box", machine_name: "build-box", id: "past-1", agent: "codex", title: "First session", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null };
  await openDesktop(page, false, { project_sessions: [row], project_sessions_forget: null });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await expect(page.getByText("First session", { exact: true })).toBeVisible();
  const calls = (command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name), command);

  await page.evaluate(project => window.__navigation.emit("session-list", { list: { project }, sessions: [{ ...{ id: "past-2", title: "Later session" }, machine_id: "build-box", machine_name: "build-box", agent: "codex", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 200, external: false, question: null }] }), projectName);
  await expect(page.getByText("Later session", { exact: true })).toBeVisible();
  expect(await calls("project_sessions_forget")).toEqual([]);

  await page.evaluate(() => window.__navigation.open("home"));
  await expect.poll(() => calls("project_sessions_forget")).toEqual([{ command: "project_sessions_forget", args: { project: projectName } }]);

  const reads = (await calls("project_sessions")).length;
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await expect.poll(async () => (await calls("project_sessions")).length).toBeGreaterThan(reads);
  expect(await calls("project_sessions_forget")).toHaveLength(1);
});

test("a project's session list is let go only after the read that is out has ended", async ({ page }) => {
  const row = { machine_id: "build-box", machine_name: "build-box", id: "past-1", agent: "codex", title: "First session", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null };
  await openDesktop(page, false, { project_sessions: [row], project_sessions_forget: null });
  await page.evaluate(() => window.__navigation.holdNext("project_sessions"));
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  const calls = (command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).length, command);
  await expect.poll(() => calls("project_sessions")).toBe(1);

  await page.evaluate(() => window.__navigation.open("home"));
  await expect(page.getByText("First session", { exact: true })).toBeHidden();
  expect(await calls("project_sessions_forget")).toBe(0);

  await page.evaluate(() => window.__navigation.release("project_sessions"));
  await expect.poll(() => calls("project_sessions_forget")).toBeGreaterThan(0);
});

test("cached past sessions from an unanswered machine stay visible until reconnect reloads them", async ({ page }) => {
  const localRow = { machine_id: "local-mac", machine_name: "local-mac", id: "local-1", agent: "agy", title: "Local past session", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null };
  const remoteRow = { machine_id: "build-box", machine_name: "build-box", id: "remote-1", agent: "claude", title: "Remote past session", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 200, external: false, question: null };
  await openDesktop(page, false, { project_sessions: [remoteRow, localRow] });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await expect(page.getByText("Remote past session", { exact: true })).toBeVisible();
  await expect(page.getByText("Local past session", { exact: true })).toBeVisible();

  await page.evaluate(({ project, local }) => {
    window.__navigation.emit("session-list", {
      list: { project },
      sessions: [{ ...local, id: "local-2", title: "Newer local session", last_activity: 300 }, local],
      unanswered: ["build-box"],
    });
  }, { project: projectName, local: localRow });
  await expect(page.getByText("Newer local session", { exact: true })).toBeVisible();
  await expect(page.getByText("Remote past session", { exact: true })).toBeVisible();

  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "project_sessions").length);
  const before = await reads();
  const recovered = { ...remoteRow, id: "remote-2", title: "Recovered remote session", last_activity: 400 };
  await page.evaluate(rows => {
    window.__navigation.respond("project_sessions", rows);
    window.__navigation.emit("reconnected", null);
  }, [recovered, remoteRow, localRow]);
  await expect.poll(reads).toBeGreaterThan(before);
  await expect(page.getByText("Recovered remote session", { exact: true })).toBeVisible();
});

test("past sessions load older pages on demand in the Sessions tab and project rail", async ({ page }) => {
  const row = (i: number) => ({ machine_id: "build-box", machine_name: "build-box", id: `past-${i}`, agent: "codex", title: `Past session ${i}`, cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 1000 - i, external: false, question: null, assistant: false });
  const firstPage = Array.from({ length: 20 }, (_, i) => row(i));
  const secondPage = Array.from({ length: 20 }, (_, i) => row(20 + i));
  const finalPage = Array.from({ length: 5 }, (_, i) => row(40 + i));

  await openDesktop(page, false, {
    project_sessions: { sessions: firstPage, more: true },
    project_sessions_more: { sessions: [...firstPage, ...secondPage], more: true },
    // Only a project window has the rail.
    center_window_alone: { kind: "project", project: projectName },
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);
  await expect(page.locator(".pj-det .pv-row")).toHaveCount(20);
  await expect(page.locator('.pj-list .pj-li[title="Sessions"]')).toContainText("20+ past");
  const loadMore = page.locator(".pj-det .pv-more").getByRole("button", { name: "Load more" });
  await expect(loadMore).toBeVisible();

  await loadMore.click();
  await expect(page.locator(".pj-det .pv-row")).toHaveCount(40);
  await expect(page.locator('.pj-list .pj-li[title="Sessions"]')).toContainText("40+ past");

  // Open a session to test pagination inside the project rail.
  await page.locator(".pj-det .pv-row").filter({ hasText: "Past session 0" }).click();
  const rail = page.locator("#rail");
  await expect(rail.locator(".rail-scroll h4").filter({ hasText: "Past" })).toHaveText("Past40+");
  const railMore = rail.getByRole("button", { name: "Load more" });
  await expect(railMore).toBeVisible();

  await page.evaluate(rows => {
    window.__navigation.respond("project_sessions_more", { sessions: rows, more: false });
  }, [...firstPage, ...secondPage, ...finalPage]);
  await rail.locator(".rail-scroll").evaluate(el => { el.scrollTop = el.scrollHeight; });
  await expect(rail.locator(".pj-li").filter({ hasText: "Past session" })).toHaveCount(45);
  await expect(rail.locator(".rail-scroll h4").filter({ hasText: "Past" })).toHaveText("Past45");
  await expect(railMore).toHaveCount(0);
});

test("Sessions tab searches all sessions across machines and opens a remote hit", async ({ page }) => {
  const localRow = { machine_id: "build-box", machine_name: "build-box", id: "recent-1", agent: "codex", title: "Recent work", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 500, external: false, question: null };
  const remoteRow = { machine_id: "gpu-box", machine_name: "gpu-box", id: "archived-307", agent: "agy", title: "Review #307", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null };

  await openDesktop(page, false, {
    project_sessions: { sessions: [localRow], more: true },
    center_find_prompts: [{ kind: "agent_session", id: "gpu-box archived-307", title: "Review #307", detail: projectName, snippet: "…VPN inherit meteredness…", keys: ["review #307"], session: remoteRow, project: projectName }],
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "agents" } }), projectName);

  const search = page.locator(".pj-det .pv-search input");
  await expect(search).toBeVisible();
  await search.fill("Review #307");

  const hit = page.locator(".pj-det .pv-row").filter({ hasText: "Review #307" });
  await expect(hit).toBeVisible();
  await expect(hit).toContainText("gpu-box");
  await expect(hit).toContainText("VPN inherit meteredness");
  await expect.poll(() => page.evaluate(project => window.__navigation.calls().some(
    call => call.command === "center_find_prompts" && call.args.query === "Review #307" && call.args.project === project,
  ), projectName)).toBe(true);

  await hit.click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(
    call => call.command === "agent_view" && call.args.session === "archived-307" && call.args.machineId === "gpu-box",
  ))).toBe(true);
});

test("PR detail shows Open review when the review session fell past the first page", async ({ page }) => {
  const recent = Array.from({ length: 20 }, (_, i) => ({ machine_id: "build-box", machine_name: "build-box", id: `recent-${i}`, agent: "codex", title: `Recent ${i}`, cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 1000 - i, external: false, question: null }));
  const review = { machine_id: "build-box", machine_name: "build-box", id: "rev-307", agent: "agy", title: "Review #307", cwd: "/srv/project", status: "ended", doing: null, started_at: 1, last_activity: 100, external: false, question: null };
  const pr = { number: 307, title: "Fix VPN meteredness", url: "https://github.com/acme/widget/pull/307", author: "contrib", draft: false, mine: false, created_at: 100, labels: [] };

  await openDesktop(page, false, {
    project_sessions: { sessions: recent, more: true },
    project_task_session: review,
    center_project_lists: { prs: [pr], prs_error: null, issues: [], issues_error: null },
    center_thread_detail: { kind: "pull_request", number: 307, title: pr.title, url: pr.url, author: pr.author, state: "open", draft: false, labels: [], opened_at: 100, body_html: "<p>Body</p>", comments: [], earlier: 0, review: "none", checks: null, linked_prs: [] },
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "pr:307" } }), projectName);

  const openReview = page.locator(".pj-dh").getByRole("button", { name: "Open review" });
  await expect(openReview).toBeVisible();
  await openReview.click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(
    call => call.command === "agent_view" && call.args.session === "rev-307",
  ))).toBe(true);
});
