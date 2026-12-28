import { expect, test } from "@playwright/test";
import { openDesktop, seedUiStorage } from "./harness.ts";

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
