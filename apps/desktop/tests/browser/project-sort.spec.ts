import { expect, test } from "@playwright/test";
import { asPhone, openDesktop, seedUiStorage } from "./harness.ts";

test("project sort separates activity from visits and survives a reload", async ({ page }) => {
  await asPhone(page);
  await seedUiStorage(page, { "beep.projects.visited": JSON.stringify({ "example/beta": 400 }) });
  const projects = ["alpha", "beta"].map(name => ({ name: `example/${name}`, url: "", machine_id: "build-box", machine_name: "Build box", folder: `/srv/${name}`, cloned: true }));
  const running = [{ kind: "agent", machine_id: "build-box", machine_name: "Build box", id: "active", agent: "codex", title: "Task", cwd: "/srv/alpha", status: "working", doing: null, started_at: 1, last_activity: 300, external: false, question: null }];
  await openDesktop(page, false, { mobile_paired: true, center_home: { machines: [], projects, running, needs_you: [] } });
  const open = () => page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await open();
  const sort = page.getByRole("button", { name: "Sort projects" });
  const names = page.locator(".pj-card .h b");
  await expect(sort).toHaveText("Default");
  await expect(names).toHaveText(["beta", "alpha"]);
  await sort.click();
  await page.getByRole("menuitemradio", { name: "Recent activity", exact: true }).click();
  await expect(names).toHaveText(["alpha", "beta"]);
  await page.reload();
  await expect.poll(() => page.evaluate(() => window.__navigation?.ready())).toBe(true);
  await open();
  await expect(sort).toHaveText("Recent activity");
  await expect(names).toHaveText(["alpha", "beta"]);
  await sort.click();
  await page.getByRole("menuitemradio", { name: "Last opened", exact: true }).click();
  await expect(names).toHaveText(["beta", "alpha"]);
  await sort.click();
  await page.getByRole("menuitemradio", { name: "Default", exact: true }).click();
  await expect(names).toHaveText(["beta", "alpha"]);
});

test("project today filter narrows open sessions and cards and survives a reload", async ({ page }) => {
  await asPhone(page);
  const now = Date.now();
  const midnight = new Date(now).setHours(0, 0, 0, 0);
  const earlierToday = Math.max(midnight + 1_000, now - 60_000);
  const yesterday = midnight - 3_600_000;
  const projects = ["today", "running", "stale"].map(name => ({
    name: `example/${name}`, url: "", machine_id: "build-box", machine_name: "Build box", folder: `/srv/${name}`, cloned: true,
  }));
  const running = [
    { kind: "agent", machine_id: "build-box", machine_name: "Build box", id: "live", agent: "codex", title: "Live work", cwd: "/srv/running", status: "working", doing: "Thinking", started_at: yesterday, last_activity: yesterday, external: false, question: null },
    { kind: "agent", machine_id: "build-box", machine_name: "Build box", id: "recent", agent: "codex", title: "Today idle", cwd: "/srv/today", status: "idle", doing: null, started_at: earlierToday, last_activity: earlierToday, external: false, question: null },
    { kind: "agent", machine_id: "build-box", machine_name: "Build box", id: "old", agent: "codex", title: "Yesterday idle", cwd: "/srv/stale", status: "idle", doing: null, started_at: yesterday, last_activity: yesterday, external: false, question: null },
  ];
  await openDesktop(page, false, { mobile_paired: true, center_home: { machines: [], projects, running, needs_you: [] } });
  const open = () => page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await open();

  const filter = page.getByRole("radiogroup", { name: "Filter projects" });
  const allBtn = filter.getByRole("radio", { name: "All" });
  const todayBtn = filter.getByRole("radio", { name: "Today" });
  const openRows = page.locator(".pj-active .cc-line .t b");
  const cards = page.locator(".pj-card .h b");

  await expect(allBtn).toHaveAttribute("aria-checked", "true");
  await expect(openRows).toHaveCount(3);
  await expect(page.locator(".pj-active").filter({ hasText: "example/stale" })).toContainText("Yesterday idle");
  await expect(cards).toHaveCount(3);

  await todayBtn.click();
  await expect(todayBtn).toHaveAttribute("aria-checked", "true");
  await expect(openRows).toHaveText(["Live work", "Today idle"]);
  await expect(cards).toHaveText(["today", "running"]);

  await page.reload();
  await expect.poll(() => page.evaluate(() => window.__navigation?.ready())).toBe(true);
  await open();
  await expect(todayBtn).toHaveAttribute("aria-checked", "true");
  await expect(openRows).toHaveText(["Live work", "Today idle"]);
  await expect(cards).toHaveText(["today", "running"]);

  await allBtn.click();
  await expect(openRows).toHaveCount(3);
  await expect(page.locator(".pj-active").filter({ hasText: "example/stale" })).toContainText("Yesterday idle");
  await expect(cards).toHaveCount(3);
});

test("project today filter shows an empty state with a Show all action when nothing was active today", async ({ page }) => {
  await asPhone(page);
  const yesterday = new Date().setHours(0, 0, 0, 0) - 3_600_000;
  const projects = [{ name: "example/stale", url: "", machine_id: "build-box", machine_name: "Build box", folder: "/srv/stale", cloned: true }];
  const running = [{ kind: "agent", machine_id: "build-box", machine_name: "Build box", id: "old", agent: "codex", title: "Yesterday idle", cwd: "/srv/stale", status: "idle", doing: null, started_at: yesterday, last_activity: yesterday, external: false, question: null }];
  await openDesktop(page, false, { mobile_paired: true, center_home: { machines: [], projects, running, needs_you: [] } });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));

  await page.getByRole("radiogroup", { name: "Filter projects" }).getByRole("radio", { name: "Today" }).click();
  await expect(page.locator(".bd-projects")).toHaveCount(0);
  await expect(page.locator(".pj-card")).toHaveCount(0);
  await expect(page.getByText("No projects active today.")).toBeVisible();

  await page.getByRole("button", { name: "Show all" }).click();
  await expect(page.locator(".pj-card")).toHaveCount(1);
  await expect(page.locator(".bd-projects .cc-line")).toHaveCount(1);
});
