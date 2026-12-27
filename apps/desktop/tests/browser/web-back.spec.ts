import { expect, test, type Locator, type Page } from "@playwright/test";
import { asked, openWeb, PHONE_AGENT, session } from "./web-env.ts";

const title = (page: Page) => page.locator("#title");
const open = (page: Page, target: unknown) => page.evaluate(target => window.__navigation.open(target as Parameters<typeof window.__navigation.open>[0]), target);

/// The browser's own Back, which `goBack` cannot wait for where no page loads.
const back = async (page: Page) => {
  await page.evaluate(() => history.back());
  await page.waitForTimeout(400);
};

/// From the Projects page to `target`, open `thing`, then Back closes it and only the next leaves.
async function closes(page: Page, thing: () => Promise<Locator>) {
  const open = await thing();
  await expect(open).toBeVisible();
  const at = await title(page).textContent();
  await back(page);
  await expect(open).toBeHidden();
  await expect(title(page)).toHaveText(at ?? "");
}

const SIZES = [
  { name: "wide", use: { viewport: { width: 1280, height: 850 } }, phone: false },
  { name: "narrow", use: { viewport: { width: 390, height: 844 }, userAgent: PHONE_AGENT, hasTouch: true }, phone: true },
] as const;

const MOVE = {
  project_machines: [{ id: "build-box", name: "build-box", online: true, folder: "/srv/project", checking: false, checked_at: 1 }, { id: "gpu-box", name: "gpu-box", online: true, folder: "/srv/project", checking: false, checked_at: 1 }],
  agent_hosts: ["build-box", "gpu-box"].map(id => ({ machine_id: id, machine_name: id, agents: ["codex"], workspace: "/srv/project", home: "/srv", capabilities: [] })),
};

for (const size of SIZES) {
  test.describe(size.name, () => {
    test.use(size.use);

    /// A page of the app's behind the one the test looks at.
    const behind = async (page: Page) => {
      await open(page, { projects: { project: null } });
      await expect(title(page)).toHaveText("Projects");
    };
    const conversation = async (page: Page, responses: Record<string, unknown> = {}) => {
      await openWeb(page, { ...MOVE, ...responses });
      await behind(page);
      await page.evaluate(agent => window.__navigation.open({ agent }), session);
      await expect(page.locator("#agconv")).toBeVisible();
    };
    const tab = (page: Page, name: string) => size.phone
      ? page.getByText(new RegExp(`^${name}`)).filter({ visible: true }).first().click()
      : page.getByRole("tab", { name: new RegExp(`^${name}`) }).first().click();

    test("Back leaves the Agents page in one step", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, "agents");
      await expect(page.getByRole("listbox", { name: "Coding agents" })).toBeVisible();
      await back(page);
      await expect(title(page)).toHaveText("Projects");
    });

    test("Back leaves a session with its Artifacts list in one step", async ({ page }) => {
      await conversation(page, { agent_artifact: { kind: "md", size: 9, html: "<p>Notes</p>" }, agent_view: { session: { ...session }, plan: [], entries: [{ kind: "tool", text: "Artifact: /srv/project/notes.md" }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null } });
      await tab(page, "Artifacts");
      await expect(page.getByRole("listbox", { name: "Artifacts" })).toBeVisible();
      await back(page);
      await expect(title(page)).toHaveText("Projects");
    });

    test("Back closes the shortcuts sheet, then leaves", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, "instructions");
      await closes(page, async () => {
        await page.keyboard.press("Meta+/");
        return page.getByRole("dialog", { name: "Keyboard shortcuts" });
      });
      await back(page);
      await expect(title(page)).toHaveText("Projects");
    });

    test("Back closes the palette", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await closes(page, async () => {
        await page.keyboard.press("Meta+k");
        return page.getByRole("dialog", { name: "Search" });
      });
    });

    test("Back closes Add a project", async ({ page }) => {
      await openWeb(page, { found_projects: [], found_machines: [], host_repos: [] });
      await behind(page);
      await closes(page, async () => {
        await page.getByRole("button", { name: "Add a project" }).filter({ visible: true }).first().click();
        return page.getByRole("dialog", { name: "Add a project" });
      });
    });

    test("Back closes the notifications", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await closes(page, async () => {
        await page.locator(".nt-bell").click();
        return page.locator(".nt-pop");
      });
    });

    const settings = async (page: Page, section: string) => {
      await openWeb(page, { settings: { name: "web-box", version: "0.1.0" }, list_credentials: [], list_github_accounts: [], api_providers: [{ provider: "openrouter", name: "OpenRouter" }] });
      await behind(page);
      await open(page, "settings");
      const sheet = page.getByRole("dialog", { name: "Settings" });
      await expect(sheet).toBeVisible();
      await sheet.locator(`[data-goto="${section}"]`).click();
      return sheet;
    };

    test("Back closes Settings", async ({ page }) => {
      const sheet = await settings(page, "general");
      await back(page);
      await expect(sheet).toBeHidden();
    });

    test("Back closes Add a machine over Settings, and leaves Settings", async ({ page }) => {
      const sheet = await settings(page, "machines");
      await closes(page, async () => {
        await sheet.getByRole("button", { name: "Add a machine" }).click();
        return page.getByRole("dialog", { name: "Add a machine" });
      });
      await expect(sheet).toBeVisible();
    });

    test("Back steps out of a machine's page before it closes Settings", async ({ page }) => {
      const sheet = await settings(page, "machines");
      await sheet.getByRole("button", { name: /build-box/ }).filter({ visible: true }).last().click();
      await expect(sheet.locator(".dset-back")).toBeVisible();
      await back(page);
      await expect(sheet.locator(".dset-back")).toHaveCount(0);
      await expect(sheet).toBeVisible();
    });

    test("Back closes a dropdown over Settings, and leaves Settings", async ({ page }) => {
      const sheet = await settings(page, "creds");
      await closes(page, async () => {
        await sheet.getByRole("button", { name: /Add an API key/ }).click();
        await sheet.getByRole("button", { name: /^Provider/ }).click();
        return page.locator(".dropdown-popover");
      });
      await expect(sheet).toBeVisible();
    });

    test("Back closes a right-click menu", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await closes(page, async () => {
        await page.getByText("widget", { exact: true }).filter({ visible: true }).first().click({ button: "right" });
        return page.getByRole("menu").first();
      });
    });

    test("Back closes the composer's menu", async ({ page }) => {
      await conversation(page);
      await closes(page, async () => {
        await page.locator("textarea:visible").first().pressSequentially("#");
        return page.locator(".cm-menu");
      });
    });

    test("Back closes the worktree menu", async ({ page }) => {
      const tree = { head: null, ahead: 0, behind: 0, added: 0, removed: 0, changed: 0, dirty: false, upstream: null };
      await conversation(page, { agent_worktrees: [{ ...tree, path: "/srv/project", branch: "main", main: true }, { ...tree, path: "/srv/project-2", branch: "fix", main: false }] });
      await tab(page, "Files");
      await closes(page, async () => {
        await page.locator(".agwt:visible").first().click();
        return page.locator(".agwtm:visible").first();
      });
    });

    test("Back closes the menu that moves a session", async ({ page }) => {
      test.skip(size.phone, "a phone's head has no such button");
      await conversation(page, { session_move_probe: true });
      // Only a session the server lists can move.
      await page.evaluate(agent => window.__navigation.open({ agent }), { ...session, id: "notice-one", status: "working" });
      await closes(page, async () => {
        await page.locator("#agmoveb").click();
        return page.locator(".mvm");
      });
    });

    test("Back goes on past the first run, which nothing closes", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await page.evaluate(() => window.__navigation.setStorage("beep.firstRunDone", null));
      await page.evaluate(() => window.__navigation.open("instructions"));
      await page.evaluate(() => {
        // The card as the first run draws it: a dialog that takes no Escape.
        const card = document.body.appendChild(document.createElement("div"));
        card.setAttribute("role", "dialog");
        card.id = "held";
      });
      await page.reload();
      await page.waitForFunction(() => window.__navigation.ready());
      const card = page.getByRole("dialog", { name: "First run" });
      await expect(card).toBeVisible();
      await behind(page);
      await page.evaluate(() => window.__navigation.open("instructions"));
      await back(page);
      await expect(title(page)).toHaveText("Projects");
      await expect(card).toBeVisible();
    });

    test("after sixty pages Back still moves", async ({ page }) => {
      await openWeb(page);
      for (let i = 0; i < 60; i++) await open(page, i % 2 ? "terminals" : "instructions");
      for (let i = 0; i < 55; i++) await page.keyboard.press("Meta+[");
      await behind(page);
      await open(page, "terminals");
      await back(page);
      await expect(title(page)).toHaveText("Projects");
    });

    test("a move the browser cannot make does not hold Back", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await page.keyboard.press("Meta+[");
      await page.waitForTimeout(300);
      // The first page's guard drops the browser's forward entries.
      await page.mouse.click(200, 10);
      await page.keyboard.press("Meta+]");
      await page.waitForTimeout(300);
      await open(page, "instructions");
      await back(page);
      await expect(title(page)).toHaveText("Projects");
    });

    test("an anchor followed inside a preview does not hold Back", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await page.evaluate(() => new Promise<void>(done => {
        const frame = document.body.appendChild(document.createElement("iframe"));
        frame.id = "made";
        frame.style.cssText = "position:fixed;left:0;bottom:0;width:120px;height:60px;z-index:9999";
        frame.onload = () => done();
        frame.srcdoc = '<a href="#part">part</a><p id="part">part</p>';
      }));
      await page.frameLocator("#made").getByRole("link").click();
      await page.keyboard.press("Meta+[");
      await page.waitForTimeout(1500);
      await page.evaluate(() => document.getElementById("made")?.remove());
      await open(page, "instructions");
      await open(page, "terminals");
      await back(page);
      await expect(title(page)).not.toHaveText("Terminals");
    });

    test("Back closes a project's open tile first", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, { projects: { project: "example/widget" } });
      await page.getByRole("button", { name: /^Machines \d/ }).filter({ visible: true }).first().click();
      await closes(page, async () => page.locator("article.pm-machine").first());
    });

    test("after a reload, one Back leaves a tab that has no earlier page", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, "instructions");
      await open(page, "terminals");
      await page.reload();
      await page.waitForFunction(() => window.__navigation.ready());
      await page.evaluate(() => history.back());
      await expect.poll(() => page.url()).not.toContain("center.html");
    });

    test("Back closes an expanded diagram, and leaves the session", async ({ page }) => {
      await conversation(page, { agent_view: { session, plan: [], entries: [{ kind: "agent", text: "A diagram", html: '<pre><code class="language-mermaid">graph TD; A--&gt;B</code></pre>' }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null } });
      const frame = page.locator('iframe[title="Mermaid diagram"]');
      await expect(frame).toBeVisible();
      await closes(page, async () => {
        await frame.contentFrame().locator("body").evaluate(() => parent.postMessage({ kind: "beep-diagram", action: "expand" }, "*"));
        return page.getByRole("dialog", { name: "Diagram" });
      });
    });

    test("Back closes the usage popover, and stays on the Projects page", async ({ page }) => {
      test.skip(size.phone, "a phone has no usage pill");
      const spend = { cost_usd: 2 }, period = { total: spend, tokens: 0, projects: [spend], harnesses: [] };
      await openWeb(page, { usage_get: { limits: [{ agent: "codex", account: null, plan: "pro", machine_name: "build-box", as_of: 0, windows: [{ minutes: 300, used_percent: 20, resets_at: null, scope: null }] }], today: period, week: period, month: period } });
      await behind(page);
      await closes(page, async () => {
        await page.getByRole("button", { name: /^Plan usage:/ }).filter({ visible: true }).first().click();
        return page.getByRole("dialog", { name: "Plan usage and cost" });
      });
    });

    test("a page opened while the browser is on its way forward keeps Back in step", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, "instructions");
      await page.keyboard.press("Meta+[");
      await expect(title(page)).toHaveText("Projects");
      await page.waitForTimeout(300);
      await page.evaluate(() => {
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "]", metaKey: true, bubbles: true }));
        window.__navigation.open("terminals");
      });
      await page.waitForTimeout(1500);
      await page.evaluate(() => {
        Reflect.set(window, "__landings", 0);
        addEventListener("popstate", () => Reflect.set(window, "__landings", Reflect.get(window, "__landings") + 1));
      });
      // To the page whose entry the push cut off.
      await page.keyboard.press("Meta+[");
      await page.waitForTimeout(2500);
      await expect(title(page)).toHaveText("Instructions");
      expect(await page.evaluate(() => Reflect.get(window, "__landings"))).toBeLessThanOrEqual(2);
    });

    /// Two of the browser's Backs, the second as soon as the first has landed.
    const twice = (page: Page) => page.evaluate(() => {
      addEventListener("popstate", () => history.back(), { once: true });
      history.back();
    });

    test("two Backs over what takes no Escape are two pages", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, "instructions");
      await open(page, "terminals");
      await page.evaluate(() => {
        const menu = document.body.appendChild(document.createElement("div"));
        menu.setAttribute("role", "menu");
        menu.style.cssText = "position:fixed;left:0;bottom:0;width:40px;height:20px";
      });
      await twice(page);
      await page.waitForTimeout(700);
      await expect(title(page)).toHaveText("Projects");
      await page.evaluate(() => document.querySelector("body > [role=menu]")?.remove());
      await page.goForward();
      await expect(title(page)).not.toHaveText("Projects");
    });

    test("two Backs over a sheet close it and go one page", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, "instructions");
      await open(page, "terminals");
      await page.keyboard.press("Meta+/");
      const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
      await expect(sheet).toBeVisible();
      await twice(page);
      await page.waitForTimeout(700);
      await expect(sheet).toBeHidden();
      await expect(title(page)).not.toHaveText("Terminals");
      await expect(title(page)).not.toHaveText("Projects");
      await back(page);
      await expect(title(page)).toHaveText("Projects");
    });

    test("two quick steps back are two pages, and the browser stays in step", async ({ page }) => {
      await openWeb(page);
      await behind(page);
      await open(page, "instructions");
      await open(page, "terminals");
      await page.evaluate(() => { for (let i = 0; i < 2; i++) document.dispatchEvent(new KeyboardEvent("keydown", { key: "[", metaKey: true, bubbles: true })); });
      await expect(title(page)).toHaveText("Projects");
      await page.waitForTimeout(300);
      await page.goForward();
      await expect(title(page)).not.toHaveText("Projects");
      await back(page);
      await expect(title(page)).toHaveText("Projects");
    });
  });
}

const listed = { ...session, id: "reviewer", title: "Review of the fix", reply: null, reviewer: false };
const address = { agent: { ...session, id: "reviewer", title: null, cwd: "", status: "idle" } };
/// The sessions whose chat the page asked the machine for.
const viewed = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_view").map(call => call.args.session));

test("a tab opens a session the list leaves out, such as a reviewer", async ({ page }) => {
  await openWeb(page, { center_pending: address, agent_session_find: listed });
  await expect.poll(() => viewed(page)).toContain("reviewer");
});

test("a tab waits for a server that has not read its sessions yet", async ({ page }) => {
  await openWeb(page, { center_pending: address, agent_sessions: [], agent_session_find: null, center_home: { machines: [], projects: [], running: [], needs_you: [] } });
  await page.waitForTimeout(1000);
  expect(await viewed(page)).toEqual([]);
  await page.evaluate(row => {
    window.__navigation.respond("agent_session_find", row);
    window.__navigation.respond("agent_sessions", [row]);
    window.__navigation.notify("home", [{ command: "agent_sessions", value: [row] }, { command: "center_home", value: { machines: [], projects: [], running: [row], needs_you: [] } }]);
  }, listed);
  await expect.poll(() => viewed(page)).toContain("reviewer");
});

test("a tab waits for its session's own machine after another machine has listed", async ({ page }) => {
  const other = { ...session, id: "elsewhere", machine_id: "gpu-box", machine_name: "gpu-box" };
  await openWeb(page, { center_pending: address, agent_sessions: [other], agent_session_find: null, center_home: { machines: [], projects: [], running: [other], needs_you: [] } });
  await page.waitForTimeout(1000);
  await page.evaluate(([row, other]) => {
    window.__navigation.respond("agent_session_find", row);
    window.__navigation.respond("agent_sessions", [other, row]);
    window.__navigation.notify("home", [{ command: "agent_sessions", value: [other, row] }, { command: "center_home", value: { machines: [], projects: [], running: [other, row], needs_you: [] } }]);
  }, [listed, other]);
  await expect.poll(() => viewed(page)).toContain("reviewer");
});

test("a tab shows its first page while it looks for a session", async ({ page }) => {
  await openWeb(page, { center_pending: address, agent_sessions: [], agent_session_find: null, center_home: { machines: [], projects: [], running: [], needs_you: [] } });
  // Said once the first page is drawn.
  await expect.poll(() => asked(page), { timeout: 3000 }).toContain("startup_stages");
  await expect(title(page)).toHaveText("Home");
  // A page the person went to meanwhile stays.
  await open(page, "instructions");
  await page.evaluate(row => {
    window.__navigation.respond("agent_session_find", row);
    window.__navigation.notify("home", [{ command: "agent_sessions", value: [row] }]);
  }, listed);
  await page.waitForTimeout(1000);
  expect(await viewed(page)).toEqual([]);
});
