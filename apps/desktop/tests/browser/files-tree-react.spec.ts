import { expect, test } from "@playwright/test";
import { openDesktop, pdfFixture } from "./harness.ts";

const listing = (names: string[]) => ({ folders: [{ path: "", entries: names.map(name => ({ name, folder: false, size: 1, ignored: false, change: null })), more: 0 }], truncated: false });

test("file tree keeps its menu and rows during refresh, and confirms bulk deletion", async ({ page }, info) => {
  await openDesktop(page, true, { agent_tree: listing(["a.txt", "b.txt", "report.html"]) });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  const tree = page.getByRole("tree", { name: "Working files" });
  const row = (name: string) => tree.locator("[data-fpath]").filter({ hasText: name });
  await expect(row("report.html")).toBeVisible();
  await row("report.html").click({ button: "right" });
  const menu = page.locator(".agctx");
  await expect(menu.locator('[data-fact="preview"]')).toBeVisible();
  await menu.evaluate(element => { element.dataset.identity = "kept"; });
  await row("a.txt").evaluate(element => { element.dataset.identity = "kept"; });
  await tree.evaluate(element => { element.style.maxHeight = "50px"; element.style.overflow = "auto"; element.scrollTop = 15; });
  const scroll = await tree.evaluate(element => element.scrollTop);
  await page.evaluate(() => window.__navigation.hold("agent_tree"));
  await page.locator('[data-frefresh]').evaluate(element => { if (element instanceof HTMLElement) element.click(); });
  await expect(menu).toHaveAttribute("data-identity", "kept");
  await page.evaluate(value => window.__navigation.respond("agent_tree", value), listing(["a.txt", "b.txt", "report.html", "new.txt"]));
  await page.evaluate(() => window.__navigation.release("agent_tree"));
  await expect(row("new.txt")).toBeVisible();
  await expect(menu).toHaveAttribute("data-identity", "kept");
  await expect(row("a.txt")).toHaveAttribute("data-identity", "kept");
  await expect(tree).toHaveJSProperty("scrollTop", scroll);
  await tree.evaluate(element => { if (element instanceof HTMLElement) element.click(); });
  await row("a.txt").click({ button: "right" });
  await expect(menu.locator('[data-fact="preview"]')).toHaveCount(0);
  await page.keyboard.press("Escape");
  await tree.evaluate(element => { if (element instanceof HTMLElement) element.click(); });
  const modifier = info.project.name === "Windows" ? "Control" : "Meta";
  await row("a.txt").click({ modifiers: ["Meta"] });
  await row("b.txt").click({ modifiers: ["Meta"] });
  await expect(tree.locator('[aria-selected="true"]')).toHaveCount(2);
  await row("a.txt").click({ button: "right" });
  await expect(tree.locator('[aria-selected="true"]')).toHaveCount(2);
  await expect(menu).toContainText("Delete 2 items permanently");
  await tree.press(`${modifier}+Backspace`);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree_edit").length)).toBe(0);
  const dialog = page.getByRole("dialog").filter({ hasText: "cannot be undone" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Delete 2 items" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_tree_edit")?.args)).toEqual({ machineId: "build-box", root: "/srv/project", action: { Delete: { paths: ["a.txt", "b.txt"] } } });
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "agent_tree" && call.args.fresh === true))).toBe(true);
});

test("file tree keeps keyboard navigation, filtering and drag payloads", async ({ page }) => {
  await openDesktop(page, true, { agent_tree: listing(["alpha.txt", "beta.txt"]) });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  const tree = page.getByRole("tree", { name: "Working files" });
  await expect(tree.locator('[data-fpath="alpha.txt"]')).toBeVisible();
  await tree.focus();
  await tree.press("Home");
  await expect(tree).toHaveAttribute("aria-activedescendant", "agfile-alpha.txt");
  await tree.press("ArrowDown");
  await expect(tree).toHaveAttribute("aria-activedescendant", "agfile-beta.txt");
  const drag = await tree.locator('[data-fpath="beta.txt"]').evaluate(element => {
    const data = new DataTransfer();
    element.dispatchEvent(new DragEvent("dragstart", { bubbles: true, dataTransfer: data }));
    return { path: data.getData("application/x-beep-path"), text: data.getData("text/plain") };
  });
  expect(drag).toEqual({ path: "beta.txt", text: "beta.txt" });
  const filter = page.getByRole("textbox", { name: "Filter files" });
  await expect(filter).toHaveAttribute("autocomplete", "off");
  await expect(filter).toHaveAttribute("autocorrect", "off");
  await expect(filter).toHaveAttribute("autocapitalize", "off");
  await filter.fill("beta");
  await expect(tree.locator('[data-fpath="alpha.txt"]')).toHaveCount(0);
  await expect(tree.locator('[data-fpath="beta.txt"]')).toBeVisible();
  await filter.press("Escape");
  await expect(filter).toHaveValue("");
  await expect(tree.locator('[data-fpath="alpha.txt"]')).toBeVisible();
});

test("switching worktrees ignores an older pending tree refresh", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    let hold = false;
    window.addEventListener("test-hold-tree", () => { hold = true; });
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "agent_tree") return invoke<T>(command, args);
      const root = args?.root;
      if (root === "/srv/project" && hold) {
        Reflect.set(window, "treeReadPending", true);
        await new Promise<void>(resolve => window.addEventListener("test-release-tree", () => resolve(), { once: true }));
      }
      const name = root === "/srv/project" ? hold ? "stale.txt" : "main.txt" : "branch.txt";
      return { folders: [{ path: "", entries: [{ name, folder: false, size: 1, ignored: false, change: null }], more: 0 }], truncated: false } as T;
    };
    window.__navigation.worktrees([{ path: "/srv/project", branch: "main", head: "abc1234", own: true, created: false }, { path: "/srv/project/.worktrees/fix", branch: "fix", head: "abc1234", own: false, created: true }]);
    window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } });
  });
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  const tree = page.getByRole("tree", { name: "Working files" });
  await expect(tree.locator('[data-fpath="main.txt"]')).toBeVisible();
  await tree.evaluate(element => { element.dataset.identity = "kept"; });
  await page.evaluate(() => window.dispatchEvent(new Event("test-hold-tree")));
  await page.locator("[data-frefresh]").evaluate(element => { if (element instanceof HTMLElement) element.click(); });
  await expect.poll(() => page.evaluate(() => Reflect.get(window, "treeReadPending"))).toBe(true);
  await page.locator(".agwt:visible").click();
  await page.getByRole("menuitemradio", { name: /fix/ }).click();
  await expect(tree.locator('[data-fpath="branch.txt"]')).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("test-release-tree")));
  await expect(tree.locator('[data-fpath="stale.txt"]')).toHaveCount(0);
  await expect(tree.locator('[data-fpath="branch.txt"]')).toBeVisible();
  await expect(tree).toHaveAttribute("data-identity", "kept");
});

test("a folder event refreshes the open HTML preview after a same-size agent edit", async ({ page }) => {
  const text = (word: string) => ({ size: word.length, text: word, cut: false, binary: false, editable: true });
  const artifact = (word: string) => ({ kind: "html", src: `data:text/html,${word}` });
  const session = { kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false, question: null };
  await page.clock.install();
  const path = ".worktrees/site/index.html";
  const entries = [{ kind: "agent", text: `[Preview](${path})`, html: `<p><a href="${path}">Preview</a></p>` }];
  await openDesktop(page, false, {
    agent_view: { session, entries, earlier: 0, plan: [], error: null, turns: 1, queued: 0, queued_messages: [] },
    agent_tree_text: text("first"),
    agent_file_hashes: ["first"],
    agent_page_files: [],
    agent_artifact: artifact("first"),
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await page.getByRole("link", { name: "Preview", exact: true }).click();
  const body = page.frameLocator('iframe[title="Preview of index.html"]').locator("body");
  await expect(body).toHaveText("first");

  await page.evaluate(({ nextText, nextArtifact }) => {
    window.__navigation.respond("agent_file_hashes", ["later"]);
    window.__navigation.respond("agent_tree_text", nextText);
    window.__navigation.respond("agent_artifact", nextArtifact);
  }, { nextText: text("later"), nextArtifact: artifact("later") });

  const hashReads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_file_hashes").length);
  const before = await hashReads();
  await page.clock.fastForward(15_000);
  await page.clock.fastForward(1_000);
  expect(await hashReads()).toBe(before);
  await expect(body).toHaveText("first");

  const site = "files.%2Fsrv%2Fproject%2F%2Eworktrees%2Fsite";
  // A change to another file of the folder asks nothing.
  await page.evaluate(topic => window.__navigation.publish(topic, 1000, { Sessions: { Tree: { changed: ["notes.txt"] } } }), site);
  await page.clock.fastForward(1_000);
  expect(await hashReads()).toBe(before);
  await expect(body).toHaveText("first");

  await page.evaluate(topic => window.__navigation.publish(topic, 1001, { Sessions: { Tree: { changed: ["index.html"] } } }), site);
  await expect(body).toHaveText("later");
});

test("video and PDF tabs retain their controls and native media", async ({ page }) => {
  const pdf = pdfFixture();
  await openDesktop(page, true, { agent_tree: listing(["clip.mp4", "report.pdf"]), agent_file: { size: Buffer.from(pdf, "base64").length, mime: "application/octet-stream", data: pdf } });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="clip.mp4"]').click();
  const video = page.locator(".agpview:visible").filter({ has: page.getByRole("button", { name: "Open in QuickTime" }) });
  await expect(video.getByText("This video does not play here. Open it in QuickTime instead.")).toBeVisible();
  await video.getByRole("button", { name: "Open in QuickTime" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_file_open").length)).toBe(1);
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="report.pdf"]').click();
  await expect(page.getByRole("img", { name: "report.pdf, page 1" })).toBeVisible();
  await page.getByRole("button", { name: "Next", exact: true }).click();
  await expect(page.getByRole("img", { name: "report.pdf, page 2" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Open in Preview" })).toBeVisible();
});

test("a text file edits in the pane, saves with the shortcut and stops when it changed", async ({ page }) => {
  const modifier = process.platform === "darwin" ? "Meta" : "Control";
  await openDesktop(page, true, { agent_tree: listing(["notes.txt"]), agent_tree_text: { size: 6, text: "hello\n", cut: false, binary: false, editable: true }, agent_tree_edit: null });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="notes.txt"]').click();
  await page.locator("[data-tedit]").click();

  const editor = page.locator(".agcm .cm-content");
  await expect(editor).toBeFocused();
  await page.keyboard.press(`${modifier}+End`);
  await page.keyboard.type("world");
  await page.keyboard.press(`${modifier}+s`);
  const writes = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree_edit").map(call => call.args));
  await expect.poll(writes).toEqual([{ machineId: "build-box", root: "/srv/project", action: { Write: { path: "notes.txt", text: "hello\nworld" } } }]);
  await expect(page.locator("[data-tsave]")).toBeDisabled();

  // The agent changed the file since: the save stops and asks.
  await page.evaluate(() => window.__navigation.respond("agent_tree_text", { size: 3, text: "new", cut: false, binary: false, editable: true }));
  await page.keyboard.type("!");
  await page.keyboard.press(`${modifier}+s`);
  await expect(page.locator("[data-toverwrite]")).toBeVisible();
  expect(await writes()).toHaveLength(1);
  await page.locator("[data-treload]").click();
  await expect(editor).toHaveText("new");

  await page.keyboard.type("x");
  await page.locator("[data-tdone]").click();
  const dialog = page.getByRole("dialog").filter({ hasText: "Discard changes" });
  await dialog.getByRole("button", { name: "Discard" }).click();
  await expect(page.locator("[data-tedit]")).toBeVisible();
  expect(await writes()).toHaveLength(1);
});

test("file filter only reads ignored folders named by a path prefix", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    const requested: string[] = [];
    Reflect.set(window, "ignoredTreePaths", requested);
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "agent_tree") return invoke<T>(command, args);
      const path = String(args?.path ?? "");
      const ignored = Boolean(args?.ignored);
      requested.push(`${path}:${ignored}`);
      if (path === "") {
        const entries = [
          { name: "src", folder: true, size: 0, ignored: false, change: null },
          ...(ignored ? [
            { name: "docs", folder: true, size: 0, ignored: true, change: null },
            { name: "target", folder: true, size: 0, ignored: true, change: null },
          ] : []),
        ];
        return {
          folders: [
            { path: "", entries, more: 0, git: true },
            { path: "src", entries: [{ name: "main.rs", folder: false, size: 1, ignored: false, change: null }], more: 0, git: true },
          ],
          truncated: false,
        } as T;
      }
      if (path === "docs") {
        return {
          folders: [{ path: "docs", entries: [{ name: "mock.html", folder: false, size: 1, ignored: true, change: null }], more: 0, git: true }],
          truncated: false,
        } as T;
      }
      return { folders: [{ path, entries: [], more: 0, git: true }], truncated: false } as T;
    };
    window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } });
  });
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  const tree = page.getByRole("tree", { name: "Working files" });
  await expect(tree.locator('[data-fpath="src"]')).toBeVisible();
  await page.getByLabel("Show ignored").check();
  await expect(tree.locator('[data-fpath="docs"]')).toBeVisible();

  const filter = page.getByRole("textbox", { name: "Filter files" });
  await filter.fill("mock");
  await expect(page.getByText("No files match.")).toBeVisible();
  const afterPlain = await page.evaluate(() => [...(Reflect.get(window, "ignoredTreePaths") as string[])]);
  expect(afterPlain.some(entry => entry.startsWith("docs:") || entry.startsWith("target:"))).toBe(false);

  await filter.fill("docs/mock");
  await expect(tree.locator('[data-fpath="docs/mock.html"]')).toBeVisible();
  const afterPrefix = await page.evaluate(() => [...(Reflect.get(window, "ignoredTreePaths") as string[])]);
  expect(afterPrefix).toContain("docs:true");
  expect(afterPrefix.some(entry => entry.startsWith("target:"))).toBe(false);
});
