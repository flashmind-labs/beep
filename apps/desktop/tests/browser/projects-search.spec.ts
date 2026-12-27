import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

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
  await expect.poll(() => rows(page)).toEqual(["tools/delta"]);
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
