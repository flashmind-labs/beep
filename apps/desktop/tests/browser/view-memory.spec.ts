import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

test("a project draft keeps its terminal and dock mounted as its start, then as the session its machine names", { tag: "@windows" }, async ({ page }, info) => {
  const session = { machine_id: "build-box", machine_name: "build-box", id: "started", agent: "codex", title: "Started session", cwd: "/srv/project", status: "working", doing: null as string | null, started_at: 1, last_activity: 1, external: false, question: null, assistant: false };
  const start = { ...session, id: "start:one", status: "starting", doing: "Starting Codex on build-box" };
  const pageOf = (row: typeof session) => ({ session: row, plan: [], entries: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 0 });
  await openDesktop(page, true, {
    agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: "/srv/project", home: "/srv", capabilities: [] }],
    agent_begin: { session: start, why: "" },
    agent_view: pageOf(start),
    terminal_open: { id: "shell-one", project: projectName, machine_id: "build-box", machine_name: "build-box", name: "shell", command: "", cwd: "/srv/project", state: "running", code: null, started_at: 1 },
  });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await expect(page.locator(".pj-strip")).toBeVisible();
  await page.keyboard.press(info.project.name === "Windows" ? "Control+n" : "Meta+n");
  const draft = page.locator("#agdraft textarea"); await expect(draft).toBeFocused();
  await page.keyboard.press(info.project.name === "Windows" ? "Control+2" : "Meta+2");
  await page.getByRole("button", { name: "+ Terminal", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "terminal_attach").length)).toBeGreaterThan(0);
  const tab = page.locator('[role="tab"][data-mtab^="term:"]');
  await expect(tab).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".agpview.term")).toBeAttached();
  await page.evaluate(() => { Reflect.set(window, "draftDock", document.querySelector("#agpane-right")); Reflect.set(window, "draftTerminal", document.querySelector('.agpview.term')); });
  const kept = () => page.evaluate(() => document.querySelector("#agpane-right") === Reflect.get(window, "draftDock") && document.querySelector('.agpview.term') === Reflect.get(window, "draftTerminal"));
  await draft.fill("Inspect the project"); await draft.press("Enter");
  await expect(page.locator("#agconv .dbanner")).toContainText("Starting Codex on build-box");
  expect(await kept()).toBe(true);
  await page.evaluate(event => { window.__navigation.respond("agent_view", event.first); window.__navigation.emit("agent-started", event.started); },
    { first: pageOf(session), started: { start: start.id, session, first_message: "Inspect the project" } });
  await expect(page.locator("#agmsg")).toBeVisible();
  expect(await kept()).toBe(true);
  const calls = await page.evaluate(() => window.__navigation.calls());
  expect(calls.filter(call => call.command === "terminal_open")).toHaveLength(1);
  expect(calls.filter(call => call.command === "terminal_close")).toHaveLength(0);
  expect(calls.filter(call => call.command === "terminal_bind_session")).toContainEqual({
    command: "terminal_bind_session",
    args: { id: "shell-one", sessionId: "started" },
  });
});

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
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await page.evaluate(() => window.__navigation.open({agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  }}));
  await expect.poll(() => page.locator(".agcode:visible").evaluate(node => node.scrollTop)).toBe(700);
  await page.screenshot({ path: "test-results/restored-file-tab.png" });
});

test("diff context can be expanded and reviewed", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.open({agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "First notification",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  }}));
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  const above = page.getByRole("button", { name: "Show 10 lines above", exact: true });
  const below = page.getByRole("button", { name: "Show 10 lines below", exact: true });
  await expect(above).toHaveText("");
  await expect(below).toHaveText("");
  await expect(below).toBeVisible();
  await page.screenshot({ path: "test-results/diff-context-arrows.png" });
  await above.click();
  const row = page.locator(".dv-l").filter({ hasText: "const value7 = 7;" });
  await expect(row).toBeVisible();
  await row.locator(".dv-g").click();
  await expect(page.getByPlaceholder("Comment on this line")).toBeVisible();
  await page.screenshot({ path: "test-results/expanded-diff-context.png" });
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Hide the shown lines" }).click();
  await expect(row).toHaveCount(0);
  await expect(page.locator(".dv-l").filter({ hasText: "const value17 = 17;" })).toBeVisible();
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

test("pane refresh preserves composer focus and terminal selection focuses its shell", async ({ page }) => {
  await openDesktop(page, true, { terminal_open: { id: "shell-one", project: "", machine_id: "build-box", machine_name: "build-box", name: "shell", command: "", cwd: "/srv/project", state: "running", code: null, started_at: 1 } });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("button", { name: "+ Terminal", exact: true }).click();
  const terminalTab = page.locator('[role="tab"][data-mtab^="term:"]');
  await expect(terminalTab).toHaveAttribute("aria-selected", "true");
  const screen = page.locator(".tm-term").first();
  await expect(screen).toBeVisible();
  await screen.evaluate(element => { element.dataset.identity = "kept"; });
  const composer = page.locator("#agmsg");
  await composer.focus();
  const dockIcon = page.locator('#agpane-right [data-pact="dock"] svg');
  await dockIcon.evaluate(element => { (element as SVGElement).dataset.identity = "kept"; });
  const processes = [{ pid: 41, command: "example process", started_at: 1, ports: [], left_group: false, parent: 0, pages: [] }];
  await page.evaluate(rows => window.__navigation.processes(rows), processes);
  await expect(page.getByRole("tab", { name: /Running/ })).toBeVisible();
  await expect(composer).toBeFocused();
  await expect(dockIcon).toHaveAttribute("data-identity", "kept");
  await expect(screen).toHaveAttribute("data-identity", "kept");
  expect((await screen.boundingBox())?.width).toBeGreaterThan(0);
  await terminalTab.focus();
  await terminalTab.evaluate(element => { element.dataset.identity = "kept"; });
  await page.evaluate(rows => window.__navigation.processes(rows), [...processes, { ...processes[0], pid: 42, command: "another process" }]);
  await expect(page.getByRole("tab", { name: /Running/ })).toContainText("2");
  await expect(terminalTab).toHaveAttribute("data-identity", "kept");
  await expect(terminalTab).toBeFocused();
  await expect(screen).toHaveAttribute("data-identity", "kept");
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await terminalTab.click();
  await expect(page.locator(".tm-keys-input:focus")).toHaveCount(1);
  await composer.focus();
  await page.evaluate(() => window.__navigation.processes([]));
  await expect(page.getByRole("tab", { name: /Running/ })).toHaveCount(0);
  await expect(composer).toBeFocused();
});

test("terminal tab menu and dragging preserve the running screen", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await openDesktop(page, true, { terminal_open: { id: "shell-one", project: "", machine_id: "build-box", machine_name: "build-box", name: "shell", command: "", cwd: "/srv/project", state: "running", code: null, started_at: 1 } });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("button", { name: "+ Terminal", exact: true }).click();
  const tab = page.locator('[role="tab"][data-mtab^="term:"]');
  await expect(tab).toBeVisible();
  const screen = page.locator(".tm-term").first();
  await expect(screen).toBeVisible();
  await screen.evaluate(element => { element.dataset.identity = "kept"; });
  await tab.click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Close", exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  const start = await tab.boundingBox(), shell = await page.locator("#agshell").boundingBox();
  const from = await tab.evaluate(element => element.closest<HTMLElement>(".agpane")?.dataset.dock);
  expect(start).not.toBeNull(); expect(shell).not.toBeNull();
  if (!start || !shell) return;
  const target = from === "right" ? { x: shell.x + shell.width * 0.35, y: shell.y + shell.height - 8 } : { x: shell.x + shell.width - 8, y: shell.y + shell.height * 0.4 };
  await page.mouse.move(start.x + start.width / 2, start.y + start.height / 2);
  await page.mouse.down();
  await page.mouse.move(target.x, target.y, { steps: 12 });
  const dropIcon = page.locator("#agdropzone svg");
  await expect(dropIcon).toBeVisible();
  await dropIcon.evaluate(element => { (element as SVGElement).dataset.identity = "kept"; });
  await page.mouse.move(target.x - 1, target.y - 1);
  await expect(dropIcon).toHaveAttribute("data-identity", "kept");
  await page.mouse.up();
  await expect.poll(() => tab.evaluate(element => element.closest<HTMLElement>(".agpane")?.dataset.dock)).not.toBe(from);
  await expect(screen).toHaveAttribute("data-identity", "kept");
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "terminal_open").length)).toBe(1);
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "terminal_close").length)).toBe(0);
});


test("restoring a cached pane binds its terminal action once", async ({ page }) => {
  await openDesktop(page, true, { terminal_open: { id: "shell-one", project: "", machine_id: "build-box", machine_name: "build-box", name: "shell", command: "", cwd: "/srv/project", state: "running", code: null, started_at: 1 } });
  const open = () => page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await open();
  await page.evaluate(() => window.__navigation.open("home"));
  await open();
  await page.getByRole("button", { name: "+ Terminal", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "terminal_open").length)).toBe(1);
  await expect(page.locator('[role="tab"][data-mtab^="term:"]')).toHaveCount(1);
});

test("a session shows running terminals tagged with its session id without saved view memory", async ({ page }) => {
  await openDesktop(page, true, {
    terminals_for_session: [
      { id: "shell-session", project: projectName, machine_id: "build-box", machine_name: "build-box", name: "dev-server", command: "", cwd: "/srv/project", state: "running", code: null, started_at: 1, session_id: "notice-one" },
      { id: "shell-other", project: projectName, machine_id: "build-box", machine_name: "build-box", name: "other-shell", command: "", cwd: "/srv/project", state: "running", code: null, started_at: 1, session_id: "notice-two" },
    ],
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  const tab = page.locator('[role="tab"][data-mtab="term:shell-session"]');
  await expect(tab).toBeVisible();
  await expect(tab).toContainText("dev-server");
  await expect(page.locator('[role="tab"][data-mtab="term:shell-other"]')).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "terminal_attach").length)).toBeGreaterThan(0);
  // Opening a new terminal in the session passes sessionId to terminal_open.
  await page.getByRole("button", { name: "+ Terminal", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "terminal_open").length)).toBe(1);
  const openCall = await page.evaluate(() => window.__navigation.calls().find(c => c.command === "terminal_open"));
  expect((openCall?.args as { terminal?: { sessionId?: string } })?.terminal?.sessionId).toBe("notice-one");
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
