import { expect, test, type Page } from "@playwright/test";
import { exampleSession, openDesktop, openNewConversation, projectName, startButton } from "./harness.ts";

const row = exampleSession({ id: "one", title: "Fix the login", status: "idle", question: null });
const project = { display_name: null, name: projectName, url: "https://example.test/project", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
const hosts = [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }];
const home = (changes: { additions: number; deletions: number } | null) => ({ machines: [], projects: [project], running: [{ ...row, changes }], needs_you: [] });
const view = (used: number) => ({ session: row, plan: [], entries: [{ kind: "user", text: "Fix it" }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: { context: { used, size: 100_000 }, tokens: 54_000, cost_usd: 4.2 } });
const open = (page: Page) => page.evaluate(session => window.__navigation.open({ agent: session as never }), row);
const pane = (page: Page) => page.locator("#agpane-right, #agpstrip-right, #agpane-bottom, #agpstrip-bottom").locator("visible=true");

test("the start page shows no side pane until the user opens one", async ({ page }) => {
  await openNewConversation(page, { center_home: home(null), agent_hosts: hosts });
  await expect(page.locator("#agdraft textarea")).toBeFocused();
  await expect(pane(page)).toHaveCount(0);
  await page.locator("#agdraft").locator(startButton).click();
  await page.getByRole("menuitem", { name: "Files", exact: true }).click();
  await expect(page.locator("#agpane-right")).toBeVisible();

  // Folding one of two docks leaves the other.
  await page.locator("#agpane-right").getByRole("tab", { name: "Changes" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Dock below conversation" }).click();
  await expect(page.locator("#agpane-bottom")).toBeVisible();
  await page.locator("#agpane-bottom").getByRole("button", { name: "Hide the pane" }).click();
  await expect(page.locator("#agpane-bottom")).toBeHidden();
  await expect(page.locator("#agpane-right")).toBeVisible();

  // One opened and folded again leaves its strip.
  await page.locator("#agpane-right").getByRole("button", { name: "Hide the pane" }).click();
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right")).toBeVisible();
});

test("the header menu closes when another conversation opens", async ({ page }) => {
  await openDesktop(page, false, { center_home: home(null), agent_view: view(10_000) });
  await open(page);
  await page.getByRole("button", { name: "More", exact: true }).click();
  await expect(page.getByRole("menuitem", { name: "New terminal" })).toBeVisible();
  await page.evaluate(session => window.__navigation.open({ agent: { ...session, id: "two", title: "Other" } as never }), row);
  await expect(page.getByRole("menuitem")).toHaveCount(0);
});

test("the header follows what the conversation costs, and shows nothing without a reported cost", async ({ page }) => {
  await openDesktop(page, true, { center_home: home(null) });
  await open(page);
  const cost = page.locator("#aguse");
  const report = (cost_usd: number | null) => page.evaluate(usd => window.__navigation.sessionUsage("one", { context: { used: 10_000, size: 100_000 }, tokens: 54_000, cost_usd: usd, credits: [{ provider: "openrouter", unit: "usd", remaining: "1134" }] as never }), cost_usd);
  await expect(page.locator("#agfield")).toBeVisible();

  // The credit left stays in the menu.
  await report(4.2);
  await expect(cost).toHaveText("$4.20");
  await expect(cost).toBeVisible();
  await report(5.1);
  await expect(cost).toHaveText("$5.10");

  await report(null);
  await expect(cost).toHaveCount(0);
});

test("a long title gives way to the whole cost in a narrow header", async ({ page }) => {
  const long = { ...row, title: "Fix the login redirect that loses the query string after the session cookie is set again" };
  await page.setViewportSize({ width: 900, height: 800 });
  await openDesktop(page, false, { center_home: home(null), agent_view: { ...view(10_000), session: long, usage: { context: null, tokens: 54_000, cost_usd: 134.9 } } });
  await open(page);
  await expect(page.locator("#aguse")).toHaveText("$134.90");

  await page.setViewportSize({ width: 700, height: 800 });
  const cut = await page.locator("#aguse").evaluate(usage => usage.getBoundingClientRect().left - (usage.querySelector("b")?.getBoundingClientRect().left ?? 0));
  expect(cut).toBeLessThanOrEqual(0);
});
