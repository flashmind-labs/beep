import { expect, test } from "@playwright/test";
import { asPhone, openDesktop, projectName } from "./harness.ts";

const row = (id: string, title: string, status: string, doing: string | null, cwd: string) => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title, cwd, status, doing, reply_html: status === "idle" ? "Done. Tests pass." : null, started_at: 1, last_activity: 2, external: false, question: null });
const project = (name: string) => ({ name, url: `https://example.test/${name}`, machine_id: "build-box", machine_name: "build-box", folder: `/srv/${name}`, cloned: true });
const home = {
  machines: [{ id: "build-box", name: "build-box", online: true, can_host: true, seen_at: 1, version: "0.9.0", env: null, apps: [], gpus: [], capabilities: [], agents: 2, stats: null }],
  projects: [project(projectName), project("example/gadget")],
  running: [row("one", "Fix the login redirect", "working", "Edit src/login.ts", `/srv/${projectName}`), row("two", "Update the changelog", "idle", null, `/srv/${projectName}`)],
  needs_you: [],
};

test("a phone's Projects page lists the active projects on top, and a row opens its session", async ({ page }) => {
  await asPhone(page);
  await openDesktop(page, false, { mobile_paired: true, center_home: home });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const boxes = page.locator(".pj-active"), box = boxes.filter({ hasText: projectName });

  // A project with nothing open has its card and no box.
  await expect(boxes).toHaveCount(1);
  await expect(box.locator(".pj-fold")).toHaveAttribute("aria-expanded", "true");
  await expect(box.locator(".cc-line")).toHaveCount(2);
  await expect(page.locator(".pj-open .cc-sec small")).toHaveText("1 working");
  await expect(box.locator(".pj-fold b")).toHaveText("widget");
  await expect(box.locator(".cc-line .t")).toHaveText(["Fix the login redirect", "Update the changelog"]);
  await expect(box.getByRole("img", { name: "Working" })).toBeVisible();
  const previews = page.getByRole("button", { name: "Previews" });
  await expect(previews).toHaveAttribute("aria-pressed", "false");
  await previews.click();
  await expect(box).toContainText("build-box · Edit src/login.ts");
  await expect(box).toContainText("Done. Tests pass.");
  await expect(page.locator(".pj-card")).toHaveCount(2);
  await expect(page.locator(".pj-card .cc-line")).toHaveCount(0);

  await page.reload();
  await expect.poll(() => page.evaluate(() => window.__navigation?.ready())).toBe(true);
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(previews).toHaveAttribute("aria-pressed", "true");
  await expect(box).toContainText("Done. Tests pass.");
  await previews.click();
  await expect(box).not.toContainText("Done. Tests pass.");

  // A search is for the cards.
  await page.getByRole("searchbox", { name: "Search projects" }).fill("gadget");
  await expect(boxes).toHaveCount(0);
  await expect(previews).toBeHidden();
  await expect(page.locator(".pj-card")).toHaveCount(1);
  await page.getByRole("searchbox", { name: "Search projects" }).fill("");

  await box.getByRole("button", { name: "Update the changelog" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_view").map(call => call.args.session))).toContain("two");
  await expect(page.locator(".pj-card")).toHaveCount(0);
});

test("a phone's open projects fold independently and stack on narrow screens", async ({ page }) => {
  await asPhone(page);
  const others = Array.from({ length: 7 }, (_, i) => ({
    ...row(`other-${i}`, `Task ${i}`, "idle", null, "/srv/example/gadget"), subagents: i === 0 ? 1 : 0,
  }));
  await openDesktop(page, false, { mobile_paired: true, center_home: { ...home, running: [...home.running, ...others] } });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const widget = page.locator(".pj-active").filter({ hasText: projectName });
  const gadget = page.locator(".pj-active").filter({ hasText: "example/gadget" });
  const toggle = gadget.getByRole("button", { name: "example/gadget", exact: true });
  await expect(toggle.locator("small")).toHaveText("7");
  await expect(page.locator(".pj-open .cc-sec small")).toHaveText("2 working");
  await expect(gadget.locator(".cc-line")).toHaveCount(7);
  await expect(widget.locator(".cc-line")).toHaveCount(2);
  const position = () => widget.evaluate(el => el.getBoundingClientRect().left);
  const left = await position();
  expect(await gadget.evaluate(el => el.getBoundingClientRect().left)).toBeGreaterThan(left);

  await toggle.press("Enter");
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(gadget.locator(".cc-line")).toHaveCount(0);
  await expect(widget.locator(".cc-line")).toHaveCount(2);
  expect(await position()).toBe(left);
  await page.getByRole("button", { name: "Previews" }).click();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await toggle.click();
  await expect(gadget.locator(".cc-line").last()).toContainText("Task 6");

  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(position).toBe(await gadget.evaluate(el => el.getBoundingClientRect().left));
  expect(await widget.evaluate(el => el.getBoundingClientRect().bottom)).toBeLessThanOrEqual(await gadget.evaluate(el => el.getBoundingClientRect().top));
});

test("the project name stays visible beside a long owner on a phone", async ({ page }) => {
  const name = "a-very-long-organization-name-for-a-small-screen/widget";
  await page.setViewportSize({ width: 375, height: 812 });
  await openDesktop(page, false, { center_home: { ...home, projects: [{ ...project(projectName), display_name: name }] } });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));

  const heading = page.locator(".pj-active").getByRole("button", { name, exact: true });
  await expect(heading.locator("b")).toHaveText("widget");
  expect(await heading.locator("b").evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await page.getByRole("button", { name: "Previews" }).click();
  await expect(page.locator(".pj-active")).toContainText("Edit src/login.ts");
  expect(await page.locator(".pj-active").evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
});

test("Home's review walks the idle sessions by time, and keeps the order", async ({ page }) => {
  await asPhone(page);
  const now = Date.now();
  const ended = { machine_id: "build-box", machine_name: "build-box", id: "three", agent: "codex", title: "Bump the parser", cwd: "/srv/example/gadget", status: "ended", doing: null, started_at: now - 1000, last_activity: now, external: false, reviewer: false, parent: null };
  const later = { ...row("four", "Sort the tables", "idle", null, "/srv/example/gadget"), last_activity: now };
  // Both idle sessions finished within the hour, so neither stretch starts folded.
  const running = home.running.map(row => row.status === "idle" ? { ...row, last_activity: now - 60_000 } : row);
  await openDesktop(page, false, { mobile_paired: true, center_home: { ...home, running: [...running, later] }, session_moves: [], session_copies: [], projects_sessions: [ended] });
  await expect(page.locator("#sec-running").getByText("Bump the parser")).toBeVisible();

  await page.getByRole("radio", { name: "Review" }).click();
  const review = page.locator(".bd-review"), deck = review.locator(".bd-deck"), inHand = deck.locator("> b"), rows = review.locator(".bd-log .cc-line");
  // What runs is a card. The idle sessions are a list, the latest first and in hand.
  await expect(review.locator(".bd-runs .bd-card")).toContainText("Edit src/login.ts");
  await expect(rows).toHaveText([/^Sort the tables/, /^Update the changelog/]);
  await expect(rows.first().locator(".bd-tag")).toHaveText("example/gadget");
  await expect(inHand).toHaveText("Sort the tables");
  await expect(deck).toContainText("Done. Tests pass.");
  // An ended session is left to the lanes.
  await expect(page.locator("#sec-running").getByText("Bump the parser")).toHaveCount(0);

  // Next and the arrows walk the list and come round, and a click picks a row.
  await deck.getByRole("button", { name: "Next" }).click();
  await expect(inHand).toHaveText("Update the changelog");
  await expect(rows.nth(1)).toHaveAttribute("aria-current", "true");
  await page.keyboard.press("ArrowRight");
  await expect(inHand).toHaveText("Sort the tables");
  await page.keyboard.press("ArrowLeft");
  await expect(inHand).toHaveText("Update the changelog");
  await rows.first().click();
  await expect(inHand).toHaveText("Sort the tables");

  // The oldest first, kept over a reload.
  await page.getByRole("radio", { name: "Oldest" }).click();
  await expect(rows).toHaveText([/^Update the changelog/, /^Sort the tables/]);
  await page.reload();
  await expect(rows).toHaveText([/^Update the changelog/, /^Sort the tables/]);
  await expect(page.getByRole("radio", { name: "Review" })).toHaveAttribute("aria-checked", "true");

  // One project's sessions alone.
  await review.getByRole("button", { name: /^Project/ }).click();
  await page.getByRole("menuitemradio", { name: "example/gadget" }).click();
  await expect(rows).toHaveText([/^Sort the tables/]);

  // A click on the card in hand opens its session, and so does one on its row.
  await expect(inHand).toHaveText("Sort the tables");
  await inHand.click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_view").map(call => call.args.session))).toContain("four");
  await page.evaluate(() => window.__navigation.open("home"));
  await expect(inHand).toHaveText("Sort the tables");
  await rows.filter({ hasText: "Sort the tables" }).click();
  await expect(deck).toBeHidden();
});
