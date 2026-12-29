import { expect, test } from "@playwright/test";
import { exampleSession, openDesktop, openExample } from "./harness.ts";

test("the worktree picker can pause following and search branches or paths", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await openDesktop(page, true, { agent_places: { kind: "found", places: [{ folder: "/srv/project", main: "/srv/project", linked: false, branch: "main", origin: "" }] } });
  await page.evaluate(() => {
    window.__navigation.worktrees([
      {path: "/srv/project", branch: "main", head: "abc1234", own: true, created: false},
      {path: "/srv/project/.worktrees/fix", branch: "fix-login", head: "abc1234", own: false, created: true},
    ]);
    window.__navigation.open({agent: {
      kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification",
      cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
    }});
  });
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  // Under the message field, so the panel's tabs keep their room.
  const picker = page.locator(".agplace .agwt");
  await expect(picker).toHaveText("main");
  await expect(page.locator(".agphead .agwt")).toHaveCount(0);
  await picker.click();
  const follow = page.getByRole("menuitemcheckbox", {name: "Follow the agent"});
  await expect(follow).toBeChecked();
  await follow.click();
  await picker.click();
  await expect(follow).not.toBeChecked();
  const search = page.getByRole("searchbox", {name: "Search worktrees"});
  await expect(search).toBeFocused();
  for (const query of ["LOGIN", ".worktrees"]) {
    await search.fill(query);
    await expect(page.getByRole("menuitemradio")).toHaveCount(1);
    await expect(page.getByRole("menuitemradio")).toContainText("fix-login");
    await expect(follow).toBeVisible();
  }
  await search.fill("missing");
  await expect(page.locator(".agwtm:visible").getByText("No matching worktrees", {exact: true})).toBeVisible();
  await search.fill("");
  await expect(page.getByRole("menuitemradio")).toHaveCount(2);
  await page.getByRole("menuitemradio", { name: /fix-login/ }).click();
  await expect(picker).toHaveText("fix-login");
  await expect(page.locator(".agplace")).toContainText("viewing");

  // A zoomed panel covers the strip, so it holds the menu itself.
  await page.locator("#agpane-right").focus();
  await page.keyboard.press("Shift+Escape");
  await expect(page.locator("#agpane-right .agphead .agwt")).toBeVisible();
  await expect(picker).toHaveCount(0);
  await page.keyboard.press("Shift+Escape");
  await expect(page.locator(".agphead .agwt")).toHaveCount(0);
  await picker.click();
  await follow.click();
  await picker.click();
  await expect(follow).toBeChecked();
  await page.keyboard.press("Escape");
  await expect(search).toHaveCount(0);
  await page.evaluate(() => window.__navigation.open("home"));
  await openExample(page, { title: "First notification" });
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator(".agwt:visible").click();
  await expect(page.getByRole("menuitemcheckbox", { name: "Follow the agent" })).toBeChecked();
  await page.keyboard.press("Escape");

  // In a small window the menu stays whole, inside the conversation that clips it.
  await page.setViewportSize({ width: 760, height: 240 });
  await picker.click();
  const inside = () => page.locator(".agplace .agwtm").evaluate(menu => {
    const box = menu.getBoundingClientRect(), around = menu.closest(".agconv")?.getBoundingClientRect();
    return !!around && box.top >= around.top && box.right <= around.right;
  });
  await expect.poll(inside).toBe(true);
  expect(errors).toEqual([]);
});

test("a link from a subfolder session opens a file in a worktree at the checkout's top", async ({ page }) => {
  const session = exampleSession({ id: "web-one", title: "Mock", cwd: "/srv/project/apps/web", status: "idle", question: null });
  const entries = [{ kind: "agent", text: "[Notes](.worktrees/fix/notes.txt)", html: '<p><a href=".worktrees/fix/notes.txt">Notes</a></p>' }];
  await openDesktop(page, false, {
    agent_view: { session, model: null, plan: [], earlier: 0, error: null, turns: 1, queued: 0, queued_messages: [], entries },
    agent_tree_text: { size: 6, text: "hello\n", cut: false, binary: false },
    agent_sessions: [session], project_sessions: [session], projects_sessions: [session],
  });
  await page.evaluate(agent => {
    window.__navigation.worktrees([
      { path: "/srv/project", branch: "main", head: "abc1234", own: true, created: false },
      { path: "/srv/project/.worktrees/fix", branch: "fix", head: "abc1234", own: false, created: true },
    ]);
    window.__navigation.open({ agent });
  }, session);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "agent_worktrees"))).toBe(true);

  // Not in the session's folder: the node finds no such file there.
  await page.evaluate(() => window.__navigation.rejectOnce("agent_tree_text", "file not found"));
  await page.getByRole("link", { name: "Notes", exact: true }).click();
  await expect(page.locator(".agcode")).toContainText("hello");
  const reads = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree_text").map(call => call.args));
  // Looked for in the session's folder first, then from the checkout's top.
  expect(reads.slice(0, 2)).toEqual([
    { machineId: "build-box", root: "/srv/project/apps/web", path: ".worktrees/fix/notes.txt" },
    { machineId: "build-box", root: "/srv/project", path: ".worktrees/fix/notes.txt" },
  ]);

  // Back on the session, its tab comes back from where the file was found,
  // and the same link shows that tab instead of opening a second one.
  await page.evaluate(agent => { window.__navigation.open("home"); window.__navigation.open({ agent }); }, session);
  await page.getByRole("link", { name: "Notes", exact: true }).click();
  await expect(page.getByRole("tab", { name: /^notes\.txt/ })).toHaveCount(1);
  await expect(page.locator(".agcode")).toContainText("hello");
});
