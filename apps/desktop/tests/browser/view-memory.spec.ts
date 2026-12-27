import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test("a reopened session restores its file tab", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("beep.projectView.build-box\nnotice-one", JSON.stringify({
    on: { right: "text:sample.ts", bottom: "text:sample.ts" }, tabs: [{ root: "/srv/project", rel: "sample.ts" }],
  })));
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.open({agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  }}));
  await expect(page.getByRole("tab", { name: /^sample.ts Close/ })).toBeVisible();
  await expect(page.getByRole("tab", { name: /^sample.ts Close/ })).toHaveAttribute("aria-selected", "true");
  expect(await page.evaluate(() => localStorage.getItem("beep.projectView.build-box\nnotice-one"))).toBeNull();
  const code = page.locator(".agcode:visible");
  await code.evaluate(node => { node.scrollTop = 700; });
  await expect.poll(() => code.evaluate(node => node.scrollTop)).toBe(700);
  // The place is stored on the scroll event, which comes a frame later.
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "view_memory_set" && String(call.args.key).includes(":file:")).at(-1)?.args.value)).toMatchObject({ top: 700 });
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await page.evaluate(() => window.__navigation.open({agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  }}));
  await expect.poll(() => page.locator(".agcode:visible").evaluate(node => node.scrollTop)).toBe(700);
  await page.screenshot({ path: "test-results/restored-file-tab.png" });
});

test("returning to a session restores its expanded diff, zoom and window fold", async ({ page }) => {
  await openDesktop(page, true);
  const open = async (id: string) => page.evaluate(id => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id,
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }), id);
  await open("notice-one");
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  await page.keyboard.press("Shift+Escape");
  await expect(page.locator("#agshell")).toHaveClass(/zoomed/);
  await open("notice-two");
  await expect(page.getByRole("tab", { name: "Files", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#agshell")).not.toHaveClass(/zoomed/);
  await open("notice-one");
  await expect(page.getByRole("tab", { name: "Changes", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#agshell")).toHaveClass(/zoomed/);
  await expect(page.locator(".agpane.zoomed")).toBeVisible();
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await open("notice-one");
  await expect(page.getByRole("tab", { name: "Changes", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#agshell")).toHaveClass(/zoomed/);

  // Collapsing or expanding the tabs applies across sessions in this window.
  await open("notice-two");
  await page.getByRole("button", { name: "Hide the pane", exact: true }).click();
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right")).toBeVisible();
  await open("notice-one");
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right").getByRole("tab", { name: "Changes", exact: true })).toHaveAttribute("aria-selected", "true");
  await page.locator("#agpstrip-right").getByRole("tab", { name: "Changes", exact: true }).click();
  await expect(page.locator("#agpane-right")).toBeVisible();
  await open("notice-two");
  await expect(page.locator("#agpane-right")).toBeVisible();
});

test("returning and reloading reconnects the same terminal without stopping it", async ({ page }) => {
  await openDesktop(page, true, { terminal_open: {
    id: "shell-one", project: "", machine_id: "build-box", machine_name: "build-box", name: "shell",
    command: "", cwd: "/srv/project", state: "running", code: null, started_at: 1,
  } });
  const open = async (id: string) => page.evaluate(id => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id,
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }), id);
  const attaches = () => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "terminal_attach").length);
  await open("notice-one");
  await page.getByRole("button", { name: "+ Terminal", exact: true }).click();
  await expect.poll(attaches).toBeGreaterThan(0);
  const tab = page.locator('[role="tab"][data-mtab^="term:"]');
  await expect(tab).toHaveAttribute("aria-selected", "true");
  await open("notice-two");
  await open("notice-one");
  await expect(tab).toHaveAttribute("aria-selected", "true");
  await expect.poll(attaches).toBeGreaterThan(1);
  const beforeHome = await attaches();
  await page.evaluate(() => window.__navigation.open("home"));
  await expect(page.locator("#agshell")).toBeHidden();
  await open("notice-one");
  await expect(tab).toHaveAttribute("aria-selected", "true");
  await expect.poll(attaches).toBeGreaterThan(beforeHome);
  const calls = await page.evaluate(() => window.__navigation.calls());
  expect(calls.filter(c => c.command === "terminal_open")).toHaveLength(1);
  expect(calls.filter(c => c.command === "terminal_close")).toHaveLength(0);
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await open("notice-one");
  await expect(tab).toHaveAttribute("aria-selected", "true");
  await expect.poll(attaches).toBeGreaterThan(0);
  expect(await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "terminal_open"))).toHaveLength(0);
  await tab.locator("[data-mclose]").click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "terminal_close").length)).toBe(1);
});

test("hiding right panel and left sidebar persists on disk even when localStorage throws", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      value: {
        getItem() { throw new DOMException("QuotaExceededError", "QuotaExceededError"); },
        setItem() { throw new DOMException("QuotaExceededError", "QuotaExceededError"); },
        removeItem() { throw new DOMException("QuotaExceededError", "QuotaExceededError"); },
        clear() {},
        key() { return null; },
        length: 0,
      },
    });
  });
  await openDesktop(page, true);
  const open = async (id: string) => page.evaluate(id => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id,
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }), id);
  await open("notice-one");
  await expect(page.locator("#agpane-right")).toBeVisible();
  await page.getByRole("button", { name: "Hide the pane", exact: true }).click();
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right")).toBeVisible();

  // Switching to another session and back keeps the right panel hidden.
  await open("notice-two");
  await expect(page.locator("#agpane-right")).toBeHidden();
  await open("notice-one");
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right")).toBeVisible();

  // Reloading keeps the hidden right panel state from disk UI storage.
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await open("notice-one");
  await expect(page.locator("#agpane-right")).toBeHidden();
  await expect(page.locator("#agpstrip-right")).toBeVisible();
});
