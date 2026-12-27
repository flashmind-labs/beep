import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

test("Work on it picks a model under the button and starts the issue's agent at once", async ({ page }) => {
  const now = Date.now(), issue = { number: 7, title: "Example issue", url: "https://example.test/issues/7", author: "Author", opened_at: now, comments: 0, labels: [] };
  const detail = { kind: "issue", number: 7, title: issue.title, url: issue.url, author: issue.author, state: "open", draft: false, labels: [], opened_at: now, body_html: "<p>Issue description</p>", comments: [], earlier: 0, review: "none", checks: null, linked_prs: [] };
  await openDesktop(page, false, {
    agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }],
    agent_models: { pick: "listed", current: "alpha", models: [{ id: "alpha", name: "Alpha", description: null }, { id: "beta", name: "Beta", description: null }] },
    agent_begin: { session: { machine_id: "build-box", machine_name: "build-box", id: "start:one", agent: "codex", cwd: "/srv/project", status: "starting", external: false, question: null } },
    center_project_lists: { issues: [issue], prs: [], issues_error: null, prs_error: null }, center_thread_detail: detail,
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "issues" } }), projectName);
  await page.locator('.pj-det .pj-li[title="Example issue"]').click();
  const work = page.locator(".pj-split > .pj-det").getByRole("button", { name: "Work on it" });
  await expect(work).toBeEnabled();
  await work.click();
  const picker = page.getByRole("dialog", { name: "Machine, harness, model and thinking" });
  await expect(picker).toBeVisible();
  // It asks the machine first, nothing picked for you.
  await expect(picker.locator(".agc-stephead")).toHaveAttribute("data-agstep", "machine");
  await expect(picker.locator("[data-agmo]")).toHaveCount(0);
  await picker.locator('[data-agmachine="build-box"]').click();
  await picker.locator('[data-agh="codex"]').click();
  await picker.locator('[data-agmo="beta"]').click();
  await picker.locator('[data-age=""]').click();
  await expect(picker).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_begin").length)).toBe(1);
  const args = await page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_begin")?.args);
  expect(args).toMatchObject({ machineId: "build-box", agent: "codex", model: "beta", checkout: { named_worktree: { branch: "issue-7-example-issue" } } });
  expect(String(args?.prompt)).toContain("https://example.test/issues/7");
  await expect(page.locator(".cc-pjc:visible").getByRole("textbox", { name: "Task for a coding agent" })).toHaveCount(0);

  // The session is named for the issue once its machine names it.
  const session = { machine_id: "build-box", machine_name: "build-box", id: "worker", agent: "codex", cwd: "/srv/project/.worktrees/issue-7-example-issue", status: "working", external: false, question: null };
  await page.evaluate(session => window.__navigation.emit("agent-started", { start: "start:one", session, first_message: "Work on it" }), session);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_title_save").map(call => call.args))).toEqual([{ machineId: "build-box", agent: "codex", session: "worker", title: "Issue #7" }]);
});

test("Work on it asks the machine first when the project is on several", async ({ page }) => {
  const now = Date.now(), issue = { number: 7, title: "Example issue", url: "https://example.test/issues/7", author: "Author", opened_at: now, comments: 0, labels: [] };
  const detail = { kind: "issue", number: 7, title: issue.title, url: issue.url, author: issue.author, state: "open", draft: false, labels: [], opened_at: now, body_html: "<p>Issue description</p>", comments: [], earlier: 0, review: "none", checks: null, linked_prs: [] };
  const host = (id: string, agents: string[]) => ({ machine_id: id, machine_name: id, agents, workspace: null, home: "/srv", capabilities: [] });
  await openDesktop(page, false, {
    agent_hosts: [host("build-box", ["codex"]), host("gpu-box", ["claude", "codex"]), host("spare-box", ["codex"])],
    center_home: { machines: [], running: [], needs_you: [], projects: ["build-box", "gpu-box"].map(id => ({ display_name: null, name: projectName, url: "https://example.test/example/widget", machine_id: id, machine_name: id, folder: "/srv/project", cloned: true })) },
    agent_models: { pick: "listed", current: "alpha", models: [{ id: "alpha", name: "Alpha", description: null }] },
    agent_begin: { session: { machine_id: "gpu-box", machine_name: "gpu-box", id: "start:one", agent: "claude", cwd: "/srv/project", status: "starting", external: false, question: null } },
    center_project_lists: { issues: [issue], prs: [], issues_error: null, prs_error: null }, center_thread_detail: detail,
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project, tile: "issues" } }), projectName);
  await page.locator('.pj-det .pj-li[title="Example issue"]').click();
  await page.locator(".pj-split > .pj-det").getByRole("button", { name: "Work on it" }).click();
  const picker = page.getByRole("dialog", { name: "Machine, harness, model and thinking" });
  // A machine without the project's checkout is listed but cannot be picked.
  await expect(picker.locator('[data-agmachine="spare-box"]')).toBeDisabled();
  await picker.locator('[data-agmachine="gpu-box"]').click();
  await expect(picker.locator(".agc-stephead")).toHaveAttribute("data-agstep", "harness");
  await picker.locator('[data-agh="claude"]').click();
  await picker.locator('[data-agmo="alpha"]').click();
  await picker.locator('[data-age="high"]').click();
  await expect(picker).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_begin").length)).toBe(1);
  const args = await page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_begin")?.args);
  expect(args).toMatchObject({ machineId: "gpu-box", agent: "claude", model: "alpha", effort: "high" });
});

test("Review stays in the checkout and Work on PR targets the branch when a session only mentions the PR", async ({ page }) => {
  const reviewer = { machine_id: "build-box", machine_name: "build-box", id: "reviewer", agent: "codex", cwd: "/srv/project", status: "working", external: false, question: null };
  const now = Date.now(), pr = { number: 9, title: "Example change", url: "https://github.com/example/widget/pull/9", author: "Author", draft: false, mine: false, created_at: now, labels: [] };
  const detail = { kind: "pr", number: 9, title: pr.title, url: pr.url, author: pr.author, state: "open", draft: false, labels: [], opened_at: now, body_html: "<p>Change</p>", comments: [], earlier: 0, review: "none", checks: null, linked_prs: [] };
  await openDesktop(page, false, {
    agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }],
    agent_models: { pick: "listed", current: "alpha", models: [{ id: "alpha", name: "Alpha", description: null }] },
    agent_begin: { session: { ...reviewer, id: "start:review", status: "starting" } },
    center_find_prompts: [{ session: reviewer }],
    agent_older: { earlier: 0, entries: [
      { kind: "agent", text: `Reviewed ${pr.url}` },
      { kind: "tool", text: `Bash: gh pr view 9 --json url [completed]\n${pr.url}` },
      { kind: "tool", text: `Bash: gh pr create [failed]\n${pr.url}` },
      { kind: "tool", text: `Bash: gh pr create [completed]\n${pr.url}0` },
    ] },
    center_pull_request_head: { branch: "example-change", fork: false },
    center_project_lists: { issues: [], prs: [pr], issues_error: null, prs_error: null }, center_thread_detail: detail,
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "1 PR" }).click();
  await page.locator('.pj-split:not(.gh-layout) > .pj-list .pj-li[title="Example change"] .t > b').click();
  await page.locator(".pj-split > .pj-det").getByRole("button", { name: "Review with agent" }).click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-agmachine="build-box"]').click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-agh="codex"]').click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-agmo="alpha"]').click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-age=""]').click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_begin").length)).toBe(1);
  const args = await page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_begin")?.args);
  expect(args).toMatchObject({ agent: "codex", model: "alpha", cwd: "/srv/project", checkout: null });
  expect(String(args?.prompt)).toContain("Review PR #9");
  expect(String(args?.prompt)).toContain("refs/pull/9/head");
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "center_pull_request_head"))).toEqual([]);

  // The review is named once its machine names the session.
  const titles = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_title_save").map(call => call.args));
  expect(await titles()).toEqual([]);
  await page.evaluate(session => window.__navigation.emit("agent-started", { start: "start:review", session, first_message: "Review PR #9" }), reviewer);
  await expect.poll(titles).toEqual([{ machineId: "build-box", agent: "codex", session: "reviewer", title: "Review #9" }]);

  // Back on the PR, Work on PR starts on its branch.
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "1 PR" }).click();
  await page.locator('.pj-split:not(.gh-layout) > .pj-list .pj-li[title="Example change"] .t > b').click();
  await page.locator(".pj-split > .pj-det").getByRole("button", { name: "Work on PR" }).click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-agmachine="build-box"]').click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-agh="codex"]').click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-agmo="alpha"]').click();
  await page.getByRole("dialog", { name: "Machine, harness, model and thinking" }).locator('[data-age=""]').click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_begin").length)).toBe(2);
  const next = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_begin")[1]?.args);
  expect(next).toMatchObject({ agent: "codex", checkout: { branch_worktree: { branch: "example-change" } } });
  expect(String(next?.prompt)).toContain("Work on PR #9");
});

for (const { kind, subject, path } of [
  { kind: "issue", subject: "issue", path: "issues" },
  { kind: "pr", subject: "pull request", path: "pull" },
]) {
  test(`Discuss with agent fills an editable ${subject} prompt before sending`, async ({ page }) => {
    const now = Date.now(), number = 7, title = "Example change";
    const url = `https://github.com/example/widget/${path}/${number}`;
    const thread = { number, title, url, author: "Author", opened_at: now, labels: [] };
    const issue = { ...thread, comments: 0 };
    const pr = { ...thread, draft: false, mine: false, created_at: now };
    const detail = { ...thread, kind, state: "open", draft: false, body_html: "<p>Change</p>", comments: [], earlier: 0, review: "none", checks: null, linked_prs: [] };
    await openDesktop(page, false, {
      agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }],
      agent_models: { pick: "listed", current: "alpha", models: [{ id: "alpha", name: "Alpha", description: null }] },
      agent_begin: { session: { machine_id: "build-box", machine_name: "build-box", id: "start:discussion", agent: "codex", cwd: "/srv/project", status: "starting", external: false, question: null } },
      center_project_lists: { issues: kind === "issue" ? [issue] : [], prs: kind === "pr" ? [pr] : [], issues_error: null, prs_error: null },
      center_thread_detail: detail,
    });
    await page.evaluate(tile => window.__navigation.open({ projects: { project: tile.project, tile: tile.key } }), { project: projectName, key: `${kind}:${number}` });
    await page.locator(".pj-split > .pj-det").getByRole("button", { name: "Discuss with agent" }).click();
    const composer = page.locator(".cc-pjc:visible");
    const input = composer.getByRole("textbox", { name: "Task for a coding agent" });
    const prompt = `I want to discuss about ${subject} #${number}: ${title} (${url}).\n\n`;
    await expect(input).toHaveValue(prompt);
    await expect(input).toBeEditable();
    await expect(input).toBeFocused();

    const starts = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_begin").map(call => call.args));
    expect(await starts()).toEqual([]);
    const followUp = "What options do you see?";
    await page.keyboard.insertText(followUp);
    const edited = prompt + followUp;
    await expect(input).toHaveValue(edited);
    if (await page.locator("body").evaluate(body => body.classList.contains("mobile"))) {
      await composer.getByRole("button", { name: "Start", exact: true }).click();
    } else {
      await input.press("Enter");
    }
    await expect.poll(starts).toMatchObject([{ cwd: "/srv/project", checkout: null, prompt: edited }]);
  });
}
