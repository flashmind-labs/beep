import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";
import type { CenterTarget } from "../../src/stores/project/projectwindow.ts";

const pageErrors = new WeakMap<Page, string[]>();
test.beforeEach(async ({ page }) => {
  const errors: string[] = [];
  pageErrors.set(page, errors);
  page.on("pageerror", error => errors.push(error.message));
  await openDesktop(page);
});
test.afterEach(async ({ page }) => { expect(pageErrors.get(page) ?? []).toEqual([]); });

test("Escape restores the project's Running section after repeated native notifications", async ({ page }) => {
  await openProject(page);
  const running = page.locator('.pj-li[title="Running"]');
  await page.locator(".pj-strip button").filter({ hasText: "running" }).click();
  await expect(running).toHaveAttribute("aria-current", "true");
  await notification(page, "notice-one", "First notification");
  await notification(page, "notice-two", "Second notification");
  await page.keyboard.press("Escape");
  await expect(running).toBeVisible();
  await expect(running).toHaveAttribute("aria-current", "true");
  await expect(page.locator("#sec-project-agents")).toContainText("First notification");
});

test("a notification opened from a project draft returns to that project", async ({ page }, info) => {
  await openProject(page);
  await page.keyboard.press(info.project.name === "Windows" ? "Control+n" : "Meta+n");
  await expect(page.locator("#agdraft textarea")).toBeFocused();
  await notification(page, "notice-one", "First notification");
  await page.keyboard.press("Escape");
  await expect(page.locator(".pj-strip")).toBeVisible();
  await expect(page.locator("#title")).toContainText("widget");
});

async function openProject(page: Page): Promise<void> {
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await expect(page.locator(".pj-strip")).toBeVisible();
}

async function notification(page: Page, id: string, title: string): Promise<void> {
  const target: CenterTarget = { agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title,
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } };
  await page.evaluate(target => window.__navigation.open(target), target);
  await expect(page.locator("#agtitle")).toHaveText(title);
}

test("sidebar toggle preserves width and stays available across navigation", async ({ page }) => {
  const grip = page.getByRole("separator", { name: "Resize the sidebar" });
  await grip.focus();
  await page.keyboard.press("ArrowRight");
  const width = await page.locator("#side").evaluate(side => side.getBoundingClientRect().width);
  const toggle = page.getByRole("button", { name: "Collapse sidebar", exact: true });
  await toggle.focus();
  await page.keyboard.press("Enter");
  const expand = page.getByRole("button", { name: "Expand sidebar", exact: true });
  await expect(expand).toBeFocused();
  await expect(expand).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator(".cc-side-list")).toBeVisible();
  const home = page.locator("#side").getByRole("button", { name: "Home", exact: true });
  await expect(home).toBeVisible();
  await expect(home.locator(".tt")).toBeHidden();
  await expect(home).toHaveAttribute("title", "Home");
  await home.click();
  await expect(home).toHaveAttribute("aria-current", "true");
  await expect(page.locator("#side").getByRole("button", { name: "Settings", exact: true })).toBeVisible();
  await expect(grip).toBeHidden();
  await openProject(page);
  await expect(expand).toBeVisible();
  await expand.focus();
  await page.keyboard.press("Space");
  await expect(page.locator(".cc-side-list")).toBeVisible();
  await expect(grip).toBeVisible();
  await expect(toggle).toBeFocused();
  expect(await page.locator("#side").evaluate(side => side.getBoundingClientRect().width)).toBe(width);
});

test("route changes and history preserve retained scroll", async ({ page }, info) => {
  await page.evaluate(() => {
    const original = window.scrollTo.bind(window);
    (window as any).__routeScrolls = 0;
    Object.defineProperty(window, "scrollTo", { configurable: true, value: (...args: unknown[]) => { (window as any).__routeScrolls++; return Reflect.apply(original, window, args); } });
  });
  const home = page.locator("#view");
  await expect(home.locator("#sec-running")).toBeVisible();
  const top = await home.evaluate(element => { const panel = element.querySelector<HTMLElement>("#sec-running"); if (panel) panel.style.minHeight = "2000px"; element.scrollTop = 300; return element.scrollTop; });
  expect(top).toBeGreaterThan(0);
  await openProject(page);
  await expect.poll(() => page.evaluate(() => (window as any).__TSR_ROUTER__?.state.resolvedLocation?.pathname)).toBe("/projects");
  const modifier = info.project.name === "Windows" ? "Control" : "Meta";
  await page.keyboard.press(`${modifier}+[`);
  await expect(page.getByRole("tab", { name: "Board" })).toBeVisible();
  await expect(home).toHaveJSProperty("scrollTop", top);
  await page.keyboard.press(`${modifier}+]`);
  await expect(page.locator(".pj-strip")).toBeVisible();
  await expect.poll(() => page.evaluate(() => (window as any).__TSR_ROUTER__?.state.resolvedLocation?.pathname)).toBe("/projects");
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  expect(await page.evaluate(() => (window as any).__routeScrolls)).toBe(0);
});
