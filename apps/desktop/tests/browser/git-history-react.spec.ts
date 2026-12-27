import { expect, test } from "@playwright/test";
import { openDesktop, projectName, seedUiStorage } from "./harness.ts";

test("Git switches the displayed checkout and keeps the picker open on refusal", async ({ page }) => {
  const root = "/srv/project", machine = "build-box";
  const row = { machine_id: machine, branch: "feature", upstream: null, ahead: 0, behind: 0, error: null };
  const history = {
    machine_id: machine, machine_name: machine, root,
    refs: [
      { name: "main", head: "abc123", kind: "local" },
      { name: "feature", head: "abc123", kind: "local" },
      { name: "origin/main", head: "abc123", kind: "remote" },
    ],
    worktrees: [{ path: root, head: "abc123", branch: "feature", main: true }],
    commits: [{ id: "abc123", parents: [], author: "Example", committed_at: 1, subject: "Commit" }], next: null,
  };
  await openDesktop(page, false, {
    project_git_history: history, project_git_state: [row], project_git_files: [],
    project_git_diff: { root, base: "", merge_base: "", working_tree: false, additions: 0, deletions: 0, more: 0, files: [] },
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  const branchBadge = page.locator(".pj-strip button").filter({ hasText: "branch" });
  await expect(branchBadge).toContainText("feature");
  await branchBadge.click();
  const checkout = page.locator(".gh-checkout");
  await expect(checkout.locator("code")).toHaveText("feature");
  await checkout.getByRole("button", { name: "Switch branch" }).click();
  const picker = page.getByRole("dialog", { name: "Switch branch" });
  await expect(picker).toContainText(`${machine} · ${root}`);
  const input = picker.getByRole("searchbox", { name: "Search local branches" });
  await expect(input).toBeFocused();
  await input.fill("missing");
  await expect(picker.getByText("No local branches match.")).toBeVisible();
  await input.fill("main");
  await expect(picker.getByRole("option")).toHaveCount(1);
  await picker.getByRole("option", { name: "main", exact: true }).click();
  const submit = picker.getByRole("button", { name: "Switch branch" });
  await page.evaluate(() => window.__navigation.rejectOnce("project_git_switch", "Git refused to overwrite a local change."));
  await submit.click();
  await expect(picker.getByRole("alert")).toHaveText("Git refused to overwrite a local change.");
  await expect(checkout.locator("code")).toHaveText("feature");

  const updated = { ...row, branch: "main" };
  await page.evaluate(value => {
    window.__navigation.respond("project_git_switch", value);
    window.__navigation.hold("project_git_switch");
  }, updated);
  await submit.click();
  await expect(picker.getByRole("button", { name: "Switching…" })).toBeDisabled();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "project_git_switch").map(call => call.args))).toEqual(
    Array.from({ length: 2 }, () => ({ project: projectName, machineId: machine, root, current: "feature", branch: "main" })),
  );
  await page.evaluate(value => {
    window.__navigation.respond("project_git_history", value);
    window.__navigation.release("project_git_switch");
  }, { ...history, worktrees: history.worktrees.map(tree => ({ ...tree, branch: "main" })) });
  await expect(picker).toBeHidden();
  await expect(checkout.locator("code")).toHaveText("main");
  await expect(branchBadge).toContainText("main");
  await expect(checkout.getByRole("button", { name: "Switch branch" })).toBeFocused();
});

test("Git tree opens branches, worktrees and changed files", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await openDesktop(page, false, {
    project_git_history: { machine_id: "build-box", machine_name: "build-box", root: "/srv/project", refs: [{ name: "feature", head: "abc123", kind: "local" }], worktrees: [{ path: "/srv/project", head: "abc123", branch: "feature", main: true }], commits: [{ id: "abc123", parents: [], author: "Example", committed_at: 1, subject: "Commit" }], next: null },
    project_git_files: [{ path: "sample.ts", old_path: null, status: "modified" }],
    project_git_diff: { root: "/srv/project", base: "", merge_base: "", working_tree: false, additions: 0, deletions: 0, more: 0, files: [] },
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "branch" }).click();
  const tree = page.locator(".gh-tree");
  await tree.locator('details[data-key="branches"] > summary').click();
  await tree.locator('details[data-key="branch:local:feature"] > summary').click();
  await expect(tree.locator('details[data-key="feature:commit:abc123"]')).toBeVisible();
  await tree.locator('details[data-key="worktrees"] > summary').click();
  await tree.locator('details[data-key="worktree:/srv/project"] > summary').click();
  await expect(tree.locator(".gh-location")).toContainText("/srv/project");
  const file = tree.locator('.gh-file[data-path="sample.ts"]').first();
  await file.click();
  await expect(page.locator(".gh-diff-toolbar code")).toHaveText("sample.ts");
  const showAll = page.getByRole("button", { name: "Show all files" });
  await showAll.focus();
  await showAll.evaluate(element => { element.dataset.identity = "kept"; });
  await page.locator(".gh-nav-head").getByRole("button", { name: "Refresh" }).evaluate(element => { if (element instanceof HTMLElement) element.click(); });
  await expect(showAll).toHaveAttribute("data-identity", "kept");
  await expect(showAll).toBeFocused();
  await page.getByRole("navigation", { name: "Git views" }).getByRole("button", { name: "Sessions" }).click();
  await expect(page.locator(".gh-session-view")).toContainText("Sessions in this worktree");
  const session = page.locator(".gh-session-link").first();
  await expect(session).toBeVisible();
  await session.focus();
  await session.evaluate(element => { element.dataset.identity = "kept"; });
  await page.locator(".gh-nav-head").getByRole("button", { name: "Refresh" }).evaluate(element => { if (element instanceof HTMLElement) element.click(); });
  await expect(session).toHaveAttribute("data-identity", "kept");
  await expect(session).toBeFocused();
  expect(errors).toEqual([]);
});

test("Git tree shows failed file reads and retries", async ({ page }) => {
  await openDesktop(page, false, {
    project_git_history: { machine_id: "build-box", machine_name: "build-box", root: "/srv/project", refs: [], worktrees: [], commits: [{ id: "abc123", parents: [], author: "Example", committed_at: 1, subject: "Commit" }], next: null },
    project_git_files: [{ path: "sample.ts", old_path: null, status: "modified" }],
    project_git_diff: { root: "/srv/project", base: "", merge_base: "", working_tree: false, additions: 0, deletions: 0, more: 0, files: [] },
  });
  await page.evaluate(() => window.__navigation.rejectOnce("project_git_files", "File read failed"));
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "branch" }).click();
  const changes = page.locator('details[data-key="changes:abc123"]');
  await expect(changes.locator(".cc-err")).toHaveText("File read failed");
  await changes.getByRole("button", { name: "Try again" }).click();
  await expect(changes.locator('.gh-file[data-path="sample.ts"]')).toBeVisible();
});

test("diff toolbar keeps filtering, keyboard focus, split and folding controls working", async ({ page }) => {
  const lines = [{ k: " ", t: "one line" }];
  const file = (path: string) => ({ path, old_path: null, status: "modified", additions: 1, deletions: 0, left_out: null, hunks: [{ old_start: 1, new_start: 1, old_lines: 1, new_lines: 1, section: "", lines }] });
  await openDesktop(page, false, {
    project_git_history: { machine_id: "build-box", machine_name: "build-box", root: "/srv/project", refs: [], worktrees: [], commits: [{ id: "abc123", parents: [], author: "Example", committed_at: 1, subject: "Commit" }], next: null },
    project_git_files: ["alpha.ts", "beta.ts"].map(path => ({ path, old_path: null, status: "modified" })),
    project_git_diff: { root: "/srv/project", base: "main", merge_base: "", working_tree: false, additions: 2, deletions: 0, more: 0, files: [file("alpha.ts"), file("beta.ts")] },
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "branch" }).click();
  const diff = page.locator(".gh-detail .dv");
  await expect(diff.locator(".dv-file")).toHaveCount(2);
  await diff.focus();
  await page.keyboard.press("/");
  const filter = diff.getByRole("textbox", { name: "Filter files" });
  await expect(filter).toBeFocused();
  await filter.fill("alpha");
  await expect(filter).toHaveValue("alpha");
  await expect(diff.locator('.dv-file[data-path="alpha.ts"]')).toBeVisible();
  await expect(diff.locator('.dv-file[data-path="beta.ts"]')).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(diff).toBeFocused();
  const split = diff.getByRole("button", { name: "Side by side" });
  await split.click();
  await expect(split).toHaveAttribute("aria-pressed", "true");
  await diff.getByRole("button", { name: "Collapse all" }).click();
  await expect(diff.locator('.dv-file[data-path="alpha.ts"]')).toHaveClass(/closed/);
  await diff.getByRole("button", { name: "Expand all" }).click();
  await expect(diff.locator('.dv-file[data-path="alpha.ts"]')).not.toHaveClass(/closed/);
  await filter.fill("");
  await expect(diff.locator('.dv-file[data-path="beta.ts"]')).toBeVisible();
});

test("diff context and omitted-file controls request additional lines", async ({ page }) => {
  const files = [
    { path: "source.ts", old_path: null, status: "modified", additions: 1, deletions: 0, left_out: null, hunks: [{ old_start: 1, new_start: 1, old_lines: 1, new_lines: 1, section: "", lines: [{ k: "+", t: "added" }] }, { old_start: 40, new_start: 40, old_lines: 1, new_lines: 1, section: "", lines: [{ k: " ", t: "later" }] }] },
    { path: "lock.json", old_path: null, status: "modified", additions: 1, deletions: 0, left_out: "lockfile", hunks: [] },
  ];
  await openDesktop(page, false, {
    project_git_history: { machine_id: "build-box", machine_name: "build-box", root: "/srv/project", refs: [], worktrees: [], commits: [{ id: "abc123", parents: [], author: "Example", committed_at: 1, subject: "Commit" }], next: null },
    project_git_files: files.map(({ path }) => ({ path, old_path: null, status: "modified" })),
    project_git_diff: { root: "/srv/project", base: "main", merge_base: "", working_tree: false, additions: 2, deletions: 0, more: 0, files },
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "branch" }).click();
  const diff = page.locator(".gh-detail .dv");
  await diff.getByRole("button", { name: "Show the previous 10 lines" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "project_git_diff" && call.args.context === 13))).toBe(true);
  await expect(diff.getByRole("button", { name: "Show 10 lines above" })).toBeVisible();
  const lock = diff.locator('.dv-file[data-path="lock.json"]');
  await lock.locator(".dv-fh").click();
  await lock.getByRole("button", { name: "Show", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "project_git_diff" && call.args.lockfiles === true && Array.isArray(call.args.only) && call.args.only.includes("lock.json")))).toBe(true);
});

test("diff file header opens a comment without folding", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const section = page.locator('.dv-file[data-path="sample.ts"]');
  const header = section.locator(".dv-fh");
  await header.getByRole("button", { name: "Comment" }).click();
  await expect(header).toHaveAttribute("aria-expanded", "true");
  const comment = section.getByRole("textbox", { name: "Comment on this file" });
  await comment.fill("Please review this file.");
  await section.locator(".dv-cmt.open").getByRole("button", { name: "Add" }).click();
  await expect(section.locator(".dv-fcs")).toContainText("Please review this file.");
  await expect(page.getByRole("button", { name: /Send review/ })).toContainText("1");
});

test("unchanged diff reload keeps a focused comment editor and file mounted", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const section = page.locator('.dv-file[data-path="sample.ts"]');
  await section.locator(".dv-l").filter({ hasText: "const value20 = 20;" }).locator(".dv-g").click();
  const editor = section.getByRole("textbox", { name: "Comment on this line" });
  await editor.fill("Keep this draft");
  await editor.evaluate(element => { if (element instanceof HTMLTextAreaElement) { element.dataset.identity = "kept"; element.setSelectionRange(3, 3); } });
  await section.evaluate(element => { element.dataset.identity = "kept"; });
  const files = page.locator(".dv-files");
  const top = await files.evaluate(element => element.scrollTop);
  const reads = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "work_diff").length);
  await page.evaluate(() => window.__navigation.hold("work_diff"));
  await page.locator('.dv-head .dv-btn[aria-label="Refresh"]').evaluate(element => { if (element instanceof HTMLElement) element.click(); });
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "work_diff").length)).toBeGreaterThan(reads);
  await page.evaluate(() => window.__navigation.release("work_diff"));
  await expect(page.locator('.dv-head .dv-btn[aria-label="Refresh"]')).toBeEnabled();
  await expect(section).toHaveAttribute("data-identity", "kept");
  await expect(editor).toHaveAttribute("data-identity", "kept");
  await expect(editor).toHaveValue("Keep this draft");
  await expect(editor).toBeFocused();
  await expect(editor).toHaveJSProperty("selectionStart", 3);
  await expect(files).toHaveJSProperty("scrollTop", top);
});

test("selected diff text survives reload until selection clears", async ({ page }) => {
  const file = (text: string) => ({ path: "sample.ts", old_path: null, status: "modified", additions: 1, deletions: 0, left_out: null, hunks: [{ old_start: 1, new_start: 1, old_lines: 1, new_lines: 1, section: "", lines: [{ k: "+", t: text }] }] });
  const diff = { root: "/srv/project", base: "main", merge_base: "", working_tree: false, additions: 1, deletions: 0, more: 0, files: [file("selected original text")] };
  await openDesktop(page, false, { project_git_history: { machine_id: "build-box", machine_name: "build-box", root: "/srv/project", refs: [], worktrees: [], commits: [{ id: "abc123", parents: [], author: "Example", committed_at: 1, subject: "Commit" }], next: null }, project_git_files: [], project_git_diff: diff });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.locator(".pj-strip button").filter({ hasText: "branch" }).click();
  const section = page.locator('.dv-file[data-path="sample.ts"]');
  const text = section.locator(".dv-c").filter({ hasText: "selected original text" });
  await expect(text).toBeVisible();
  await text.evaluate(element => { const range = document.createRange(); range.selectNodeContents(element); const selection = document.getSelection(); selection?.removeAllRanges(); selection?.addRange(range); });
  await expect.poll(() => page.evaluate(() => document.getSelection()?.toString())).toBe("selected original text");
  await section.evaluate(element => { element.dataset.identity = "kept"; });
  for (let i = 1; i <= 2; i++) {
    await page.evaluate(value => window.__navigation.respond("project_git_diff", value), { ...diff, files: [file(`updated line ${i}`)] });
    await page.locator('.dv-head .dv-btn[aria-label="Refresh"]').evaluate(element => { if (element instanceof HTMLElement) element.click(); });
    await expect(page.locator('.dv-head .dv-btn[aria-label="Refresh"]')).toBeEnabled();
    await expect(section).toHaveAttribute("data-identity", "kept");
    await expect.poll(() => page.evaluate(() => document.getSelection()?.toString())).toBe("selected original text");
  }
  await page.evaluate(() => document.getSelection()?.removeAllRanges());
  await expect(section).toContainText("updated line 2");
  await expect(section).not.toHaveAttribute("data-identity", "kept");
});

test("lost diff comments remain editable without duplicate hosts on refresh", async ({ page }) => {
  await seedUiStorage(page, {
    "beep.diffReview.build-box\nnotice-one": JSON.stringify([
      { path: "removed.ts", side: "new", line: 4, text: "Review a removed file." },
    ]),
  });
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const lost = page.locator(".dv-lost");
  await expect(lost.locator(".dv-cmt")).toHaveCount(1);
  await page.locator('.dv-head .dv-btn[aria-label="Refresh"]').click();
  await expect(lost.locator(".dv-cmt")).toHaveCount(1);
  await expect(lost.locator(".dv-comment-slot")).toHaveCount(1);
  await lost.getByRole("button", { name: "Edit" }).click();
  await lost.getByRole("textbox", { name: "Comment on this line" }).fill("Updated removed file review.");
  await lost.getByRole("button", { name: "Add" }).click();
  await expect(lost.locator(".dv-cmt")).toContainText("Updated removed file review.");
  await lost.getByRole("button", { name: "Remove the comment" }).click();
  await expect(lost.locator(".dv-cmt")).toHaveCount(0);
});

test("diff comment drafts survive a session reload", async ({ page }) => {
  const consoleErrors: string[] = [];
  page.on("console", message => { if (message.type() === "error") consoleErrors.push(message.text()); });
  await openDesktop(page, true);
  const open = async () => page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  await open();
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const section = page.locator('.dv-file[data-path="sample.ts"]');
  await section.locator(".dv-l").filter({ hasText: "const value20 = 20;" }).locator(".dv-g").click();
  const editor = section.locator(".dv-cmt.open");
  await editor.getByRole("textbox", { name: "Comment on this line" }).fill("Keep this review draft.");
  await editor.getByRole("button", { name: "Add" }).click();
  await expect(section.locator(".dv-cmt")).toContainText("Keep this review draft.");
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await open();
  const tab = page.getByRole("tab", { name: "Changes", exact: true });
  if (await tab.getAttribute("aria-selected") !== "true") await tab.click();
  await expect(section.locator(".dv-cmt")).toContainText("Keep this review draft.");
  expect(consoleErrors.filter(message => message.includes("flushSync") || message.includes("Cannot update"))).toEqual([]);
});

test("review picker remains usable through diff refresh and closes with Escape", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await openDesktop(page, true, {
    agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: "/srv/project", home: "/path/to/work", capabilities: [] }],
  });
  await page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const review = page.getByRole("button", { name: "Review with agent" });
  await expect(review).toBeEnabled();
  await review.click();
  const picker = page.getByRole("dialog", { name: "Machine, harness, model and thinking" });
  await expect(picker).toBeVisible();
  // The picker places itself as it opens, next to its button.
  const placed = await page.locator(".dv-fbw .agc-pick").evaluate(element => element instanceof HTMLElement ? [element.style.top, element.style.left] : []);
  expect(placed).toHaveLength(2);
  expect(placed.every(value => /^-?\d+(\.\d+)?px$/.test(value))).toBe(true);
  await picker.getByRole("button", { name: "Codex", exact: true }).click();
  const search = picker.locator(".agc-search");
  await expect(search).toBeFocused();
  await search.fill("example");
  await page.locator('.dv-head .dv-btn[aria-label="Refresh"]').evaluate(button => { if (button instanceof HTMLElement) button.click(); });
  await expect(picker).toBeVisible();
  await expect(picker.locator(".agc-search")).toHaveValue("example");
  await page.keyboard.press("Escape");
  await expect(picker).toHaveCount(0);
  await expect(review).toBeFocused();
  expect(errors).toEqual([]);
});

test("a review arriving after its diff closes is saved for reopening", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.hold("agent_reviews"));
  const open = async (id: string) => page.evaluate(id => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id,
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }), id);
  await open("notice-one");
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_reviews").length)).toBeGreaterThan(0);
  await open("notice-two");
  await page.evaluate(() => {
    window.__navigation.respond("agent_reviews", [{ id: "review-one", parent: "notice-one", cwd: "/srv/project", base: "main", agent: "codex", started_at: 1, error: null,
      review: { verdict: "changes", summary: "Review", findings: [{ file: "src/example.ts", line: 1, severity: "high", summary: "Background finding", scenario: "" }] } }]);
    window.__navigation.release("agent_reviews");
  });
  await expect.poll(() => page.evaluate(() => window.__navigation.storage()["beep.diffReview.build-box\nnotice-one"] ?? null)).toContain("Background finding");
  await expect(page.locator(".dv-cmt")).toHaveCount(0);
  await open("notice-one");
  const tab = page.getByRole("tab", { name: "Changes", exact: true });
  if (await tab.getAttribute("aria-selected") !== "true") await tab.click();
  await expect(page.locator(".dv")).toContainText("Background finding");
  expect(errors).toEqual([]);
});

test("the session's reviews come from the reviews update, not from reading them again", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "notice-one",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_reviews" || call.command === "agent_review").length);
  await expect.poll(reads).toBe(1);
  await expect(page.locator(".dv")).toContainText("sample.ts");
  const run = { id: "review-one", parent: "notice-one", cwd: "/srv/project", base: "main", agent: "codex", started_at: 1, error: null,
    review: { verdict: "changes", summary: "Review", findings: [{ file: "sample.ts", line: 20, severity: "high", summary: "Pushed finding", scenario: "" }] } };
  // The subscription reaches native code a moment after the diff opens, so the update repeats until drawn.
  await expect(async () => {
    await page.evaluate(data => window.__navigation.publish("reviews.*", null, data, "build-box"), { Sessions: { Reviews: { runs: [run] } } });
    await expect(page.locator(".dv-cmt")).toContainText("Pushed finding", { timeout: 300 });
  }).toPass();
  expect(await reads()).toBe(1);
});
