import { expect, test, type Page } from "@playwright/test";
import { openDesktop, pushPinned } from "./harness.ts";

const project = (name: string, folder: string, url = `https://example.test/${name}`) => ({ name, url, machine_id: "build-box", machine_name: "build-box", folder, cloned: true });
const agent = (id: string, cwd: string, last_activity: number) => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id, cwd, status: "working", doing: null, started_at: 1, last_activity, external: false, question: null });
const projects = [
  project("acme/alpha", "/srv/acme/alpha"),
  project("acme/beta", "/srv/acme/beta"),
  project("acme/gamma", "/srv/acme/gamma"),
  project("tools/delta", "/srv/tools/delta", "https://forge.test/team/delta-remote"),
];
const home = { machines: [], projects, running: [agent("old", "/srv/acme/alpha", 1_000), agent("new", "/srv/acme/gamma", 5_000)], needs_you: [] };

async function openOverview(page: Page) {
  await openDesktop(page, false, { center_home: home });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(page.locator(".pj-lines .cc-line")).toHaveCount(4);
}

const rows = (page: Page) => page.locator(".pj-lines .cc-line .t b").allTextContents();

test("projects are listed by use, with what their conversations do and no conversation", async ({ page }) => {
  const now = Date.now(), day = 86_400_000;
  const running = [
    agent("Busy work", "/srv/acme/alpha", now - 20 * day),
    { ...agent("Resting work", "/srv/acme/beta", now - 2 * day), status: "idle" }, { ...agent("Waiting work", "/srv/acme/beta", now - 2 * day), status: "asking" },
    { ...agent("Old work", "/srv/acme/gamma", now - 9 * day), status: "idle" },
  ];
  await openDesktop(page, false, { center_home: { ...home, running, projects: [...projects, project("tools/pinned", "/srv/tools/pinned")] } });
  await pushPinned(page, ["tools/pinned"]);
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));

  const sections = page.locator(".pj-org");
  await expect(sections.locator("h3 .nm")).toHaveText(["Pinned", "This week", "Earlier", "Other projects"]);
  // One that works is in use now, whenever it last wrote.
  await expect(sections.nth(1).locator(".cc-line .t b")).toHaveText(["acme/alpha", "acme/beta"]);
  await expect(sections.nth(1).locator(".now")).toHaveText(["1 working", "Asks you"]);
  await expect(sections.nth(2).locator(".now")).toHaveText(["1 open"]);
  await expect(page.locator(".pj-org, .pj-open").filter({ hasText: "Busy work" })).toHaveCount(0);

  await sections.nth(1).locator(".cc-line").first().click();
  await expect(page.locator(".cc-view[data-project]")).toHaveAttribute("data-project", "acme/alpha");
});

test("search filters across groups and keeps its text across pages", async ({ page }) => {
  await openOverview(page);
  const field = page.getByRole("searchbox", { name: "Search projects" });
  const reads = await page.evaluate(() => window.__navigation.calls().length);

  await field.fill("BETA");
  await expect(page.locator(".pj-lines .cc-line")).toHaveCount(1);
  expect(await rows(page)).toEqual(["acme/beta"]);
  await expect(page.locator(".pj-org")).toHaveCount(1);

  await field.fill("delta-remote");
  expect(await rows(page)).toEqual(["tools/delta"]);
  await field.fill("/srv/acme");
  await expect(page.locator(".pj-lines .cc-line")).toHaveCount(3);
  expect(await page.evaluate(() => window.__navigation.calls().length)).toBe(reads);

  await field.fill("nothing");
  await expect(page.getByText("No projects match.")).toBeVisible();
  await expect(page.locator(".pj-org")).toHaveCount(0);

  await field.fill("gamma");
  await page.evaluate(() => window.__navigation.open("home"));
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(field).toHaveValue("gamma");
  expect(await rows(page)).toEqual(["acme/gamma"]);

  await field.focus();
  await field.press("Escape");
  await expect(field).toHaveValue("");
  await expect(page.locator(".pj-lines .cc-line")).toHaveCount(4);
  await expect(page.locator(".cc-view[data-project]")).toBeVisible();
});

test("slash and the find shortcut focus the search", { tag: "@windows" }, async ({ page }, info) => {
  await openOverview(page);
  const field = page.getByRole("searchbox", { name: "Search projects" });
  const key = page.locator(".pj-find-key");
  await expect(key).toHaveText("/");
  await page.locator(".pj-lines .cc-line .t").first().focus();
  await page.keyboard.press("/");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");
  await field.fill("beta");
  await expect(key).toHaveCount(0);
  await field.fill("");
  await expect(key).toBeVisible();

  await page.locator(".pj-lines .cc-line .t").first().focus();
  await page.keyboard.press(info.project.name === "Windows" ? "Control+f" : "Meta+f");
  await expect(field).toBeFocused();
});

test("the page follows the window between the desktop's list and the phone's cards", async ({ page }) => {
  await openOverview(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator(".pj-card")).toHaveCount(4);
  await expect(page.locator(".pj-lines")).toHaveCount(0);
  await expect(page.locator("#date")).toContainText("orgs");

  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(page.locator(".pj-lines .cc-line")).toHaveCount(4);
  await expect(page.locator(".pj-card")).toHaveCount(0);
  await expect(page.locator("#date")).toHaveText("4 projects");
});

test("a project whose conversations have all ended is listed by when they were", async ({ page }) => {
  const ended = { ...agent("Ended work", "/srv/acme/beta", Date.now() - 86_400_000), status: "ended" };
  await openDesktop(page, false, { center_home: { ...home, running: [] }, projects_sessions: [ended], center_pending: null });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const week = page.locator(".pj-org", { hasText: "This week" });
  await expect(week.locator(".cc-line .t b")).toHaveText(["acme/beta"]);
  await expect(week.locator(".ago")).toHaveText("1 d ago");
  await expect(week.locator(".now")).toHaveText("");
});
