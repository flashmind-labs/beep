import { expect, test, type Page } from "@playwright/test";
import { asPhone, openDesktop, openNewConversation, projectName, seedUiStorage, startButton } from "./harness.ts";

const row = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "one", agent: "codex", title: "Fix the login", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 1, external: false, question: null };
const project = { display_name: null, name: projectName, url: "https://example.test/project", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
const hosts = [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }];
const home = (changes: { additions: number; deletions: number } | null) => ({ machines: [], projects: [project], running: [{ ...row, changes }], needs_you: [] });
const view = (used: number) => ({ session: row, plan: [], entries: [{ kind: "user", text: "Fix it" }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: { context: { used, size: 100_000 }, tokens: 54_000, cost_usd: 4.2 } });
const open = (page: Page) => page.evaluate(session => window.__navigation.open({ agent: session as never }), row);
const pane = (page: Page) => page.locator("#agpane-right, #agpstrip-right, #agpane-bottom, #agpstrip-bottom").locator("visible=true");

test("a conversation folds its side pane to a strip, even in a window whose old layout had it open", async ({ page }) => {
  await seedUiStorage(page, { "beep.mediaPane.window": JSON.stringify({ hidden: { right: false, rightBottom: false, bottom: false } }) });
  await openDesktop(page, false, { center_home: home(null), agent_view: view(10_000) });
  await open(page);
  const strip = page.locator("#agpstrip-right"), side = page.locator("#agpane-right");
  await expect(page.locator("#agmsg")).toBeVisible();
  await expect(side).toBeHidden();
  await expect(page.getByRole("button", { name: "Show changes" })).toHaveCount(0);
  await strip.getByRole("tab", { name: "Files" }).click();
  await expect(side).toBeVisible();
  await expect(strip).toBeHidden();

  // The keys close and open it too.
  await page.keyboard.press("Meta+j");
  await page.keyboard.press("ArrowRight");
  await expect(side).toBeHidden();
  await expect(strip).toBeVisible();
  await page.keyboard.press("Meta+j");
  await page.keyboard.press("ArrowRight");
  await expect(page.locator("#agpane-right")).toBeVisible();
});

test("the lines a conversation changed show in its header and open Changes", async ({ page }) => {
  await seedUiStorage(page, { "beep.mediaPane.window": null });
  await openDesktop(page, false, { center_home: home({ additions: 42, deletions: 7 }), agent_view: view(10_000) });
  await open(page);
  const changed = page.getByRole("button", { name: "Show changes" });
  await expect(changed).toHaveText("+42-7");
  await changed.click();
  await expect(page.locator("#agpane-right").getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
});

test("the header keeps the usage in its menu", async ({ page }) => {
  await seedUiStorage(page, { "beep.mediaPane.window": null });
  await openDesktop(page, false, { center_home: home(null), agent_view: view(10_000) });
  await open(page);
  await expect(page.locator("#agmsg")).toBeVisible();
  await expect(page.locator("#aguse > span:visible")).toHaveCount(0);
  await page.getByRole("button", { name: "More", exact: true }).click();
  for (const text of ["Context10% of 100k", "Tokens54k", "Spend$4.20"]) await expect(page.getByRole("menuitem", { disabled: true }).filter({ hasText: text })).toBeVisible();
  await page.getByRole("menuitem", { name: "Files" }).click();
  await expect(page.locator("#agpane-right")).toBeFocused();
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Keyboard shortcuts" }).click();
  await expect(page.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeVisible();
});

test("a context that runs full shows in the header", async ({ page }) => {
  await openDesktop(page, false, { center_home: home(null), agent_view: view(80_000) });
  await open(page);
  await expect(page.locator("#aguse > span:visible")).toHaveText("80%of 100k");
});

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

test("an unfolded phone folds the pane", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 900 });
  await asPhone(page);
  await openDesktop(page, false, { mobile_paired: true, center_home: home(null), agent_view: view(10_000) });
  await open(page);
  await expect(page.locator("#agmsg")).toBeVisible();
  await page.getByRole("button", { name: "Hide the pane" }).first().click();
  await expect(page.locator("#agpane-bottom")).toBeHidden();
  await expect(page.locator("#agpstrip-bottom")).toBeVisible();
});

test("the header menu closes when another conversation opens", async ({ page }) => {
  await openDesktop(page, false, { center_home: home(null), agent_view: view(10_000) });
  await open(page);
  await page.getByRole("button", { name: "More", exact: true }).click();
  await expect(page.getByRole("menuitem", { name: "New terminal" })).toBeVisible();
  await page.evaluate(session => window.__navigation.open({ agent: { ...session, id: "two", title: "Other" } as never }), row);
  await expect(page.getByRole("menuitem")).toHaveCount(0);
});
