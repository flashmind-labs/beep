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
  await expect(page.locator(".pj-box")).toHaveCount(4);
}

const rows = (page: Page) => page.locator(".pj-box .open").allTextContents();

test("projects are cards by use, with their open conversations as rows", async ({ page }) => {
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
  await expect(sections.nth(1).locator(".pj-box .open")).toHaveText(["acme/alpha", "acme/beta"]);
  const beta = page.getByRole("article", { name: "acme/beta" });
  await expect(beta.locator(".cc-conv .tt")).toHaveText(["Waiting work", "Resting work"]);
  await expect(beta.locator(".cc-conv .n")).toHaveText(["Asks you", "2d"]);
  await expect(page.getByRole("article", { name: "tools/pinned" }).locator(".cc-conv")).toHaveCount(0);

  // The card opens its project wherever no row or button is, and a row its conversation.
  const alpha = page.getByRole("article", { name: "acme/alpha" }), box = await alpha.boundingBox();
  await alpha.click({ position: { x: 120, y: (box?.height ?? 0) - 6 } });
  await expect(page.locator(".cc-view[data-project]")).toHaveAttribute("data-project", "acme/alpha");
});

test("project cards stand two or more abreast, and a long title is cut inside its card", async ({ page }) => {
  const now = Date.now(), long = "A conversation whose title is much too long for the card of its project, however wide the window is, so its end is cut off and never drawn over the next one";
  const running = [{ ...agent("Long", "/srv/acme/alpha", now - 1), title: long, status: "idle" }, ...["One", "Two", "Three", "Four"].map((id, i) => ({ ...agent(id, "/srv/acme/alpha", now - 2 - i), status: "idle" }))];
  await openDesktop(page, false, { center_home: { ...home, running, projects: projects.map((p, i) => i ? p : { ...p, machine_name: "a-machine-with-quite-a-long-name" }) } });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const others = page.locator(".pj-org", { hasText: "Other projects" }).locator(".pj-boxes");
  const columns = () => others.evaluate(grid => getComputedStyle(grid).gridTemplateColumns.split(" ").length);

  for (const [width, count] of [[960, 2], [1180, 2], [1700, 3], [2300, 4]] as const) {
    await page.setViewportSize({ width, height: 900 });
    await expect.poll(columns).toBe(count);
    const out = await page.locator(".pj-box").evaluateAll(cards => cards.flatMap(card => {
      const edge = card.getBoundingClientRect().right;
      return [...card.querySelectorAll("*")].filter(el => el.getBoundingClientRect().right > edge + 0.5).map(el => el.className);
    }));
    expect(out).toEqual([]);
  }
});

test("a card lists four conversations, those that ask first, and starts one in its project", async ({ page }) => {
  const now = Date.now(), chat = (id: string, status: string, ago: number) => ({ ...agent(id, "/srv/acme/alpha", now - ago), status });
  const running = [chat("One", "working", 1), chat("Two", "working", 2), chat("Three", "working", 3), chat("Four", "working", 4), chat("Five", "asking", 5), chat("Six", "idle", 6)];
  await openDesktop(page, false, { center_home: { ...home, running }, agent_sessions: running });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const card = page.getByRole("article", { name: "acme/alpha" });
  await expect(card.locator(".cc-conv .tt")).toHaveText(["Five", "Four", "One", "Three"]);
  await expect(card.getByRole("button", { name: "2 more in acme/alpha" })).toBeVisible();

  // A row has the conversation's menu, not the project's.
  await card.locator(".cc-conv").first().click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Copy id" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menuitem")).toHaveCount(0);
  await card.locator(".cc-conv").first().click();
  await expect(page.locator("#agshell")).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "agent_follow" && call.args.session === "Five"))).toBe(true);

  // Back leaves the conversation for the page it was opened from.
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect(card).toBeVisible();
  await expect(page.getByRole("button", { name: "Back", exact: true })).toHaveCount(0);
  await card.hover();
  await card.getByRole("button", { name: "New conversation in acme/alpha" }).click();
  await expect(page.locator("#agdraft textarea")).toBeFocused();
});

test("search filters across groups and keeps its text across pages", async ({ page }) => {
  await openOverview(page);
  const field = page.getByRole("searchbox", { name: "Search projects" });
  const reads = await page.evaluate(() => window.__navigation.calls().length);

  await field.fill("BETA");
  await expect(page.locator(".pj-box")).toHaveCount(1);
  expect(await rows(page)).toEqual(["acme/beta"]);
  await expect(page.locator(".pj-org")).toHaveCount(1);

  await field.fill("delta-remote");
  expect(await rows(page)).toEqual(["tools/delta"]);
  await field.fill("/srv/acme");
  await expect(page.locator(".pj-box")).toHaveCount(3);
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
  await expect(page.locator(".pj-box")).toHaveCount(4);
  await expect(page.locator(".cc-view[data-project]")).toBeVisible();
});

test("slash and the find shortcut focus the search", { tag: "@windows" }, async ({ page }, info) => {
  await openOverview(page);
  const field = page.getByRole("searchbox", { name: "Search projects" });
  const key = page.locator(".pj-find-key");
  await expect(key).toHaveText("/");
  await page.locator(".pj-box .open").first().focus();
  await page.keyboard.press("/");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");
  await field.fill("beta");
  await expect(key).toHaveCount(0);
  await field.fill("");
  await expect(key).toBeVisible();

  await page.locator(".pj-box .open").first().focus();
  await page.keyboard.press(info.project.name === "Windows" ? "Control+f" : "Meta+f");
  await expect(field).toBeFocused();
});

test("the page follows the window between the desktop's list and the phone's cards", async ({ page }) => {
  await openOverview(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator(".pj-card")).toHaveCount(4);
  await expect(page.locator(".pj-boxes")).toHaveCount(0);
  await expect(page.locator("#date")).toContainText("orgs");

  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(page.locator(".pj-box")).toHaveCount(4);
  await expect(page.locator(".pj-card")).toHaveCount(0);
  await expect(page.locator("#date")).toHaveText("4 projects");
});

test("a project whose conversations have all ended is listed by when they were", async ({ page }) => {
  const ended = { ...agent("Ended work", "/srv/acme/beta", Date.now() - 86_400_000), status: "ended" };
  await openDesktop(page, false, { center_home: { ...home, running: [] }, projects_sessions: [ended], center_pending: null });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const week = page.locator(".pj-org", { hasText: "This week" });
  await expect(week.locator(".pj-box .open")).toHaveText(["acme/beta"]);
  await expect(week.locator(".ago")).toHaveText("1 d ago");
  await expect(week.locator(".cc-conv")).toHaveCount(0);
});
