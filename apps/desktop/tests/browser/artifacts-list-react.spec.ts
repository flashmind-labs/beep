import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test("artifact list updates retain focus and the selected preview frame", async ({ page }) => {
  const paneScript = readFileSync(new URL("../../../../crates/app/src/agents/preview-script.html", import.meta.url), "utf8");
  const svg = Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>').toString("base64");
  const html = paneScript + `<a href="data:image/svg+xml;base64,${svg}" download="graph.svg">Export SVG</a>`;
  const src = `data:text/html,${encodeURIComponent(html)}`;
  await openDesktop(page, true, { agent_sessions: [], agent_artifact: { kind: "html", size: html.length, src }, agent_preview_export: "/home/user/Downloads/graph.svg" });
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args?.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: "notice-one" });
      const send = (updated: boolean) => {
        const entries = [...Array.from({ length: 20 }, (_, i) => ({ kind: "tool", text: `Artifact: /srv/project/file-${i}.html` })), { kind: "tool", text: "Artifact: /srv/project/first.html" }, ...(updated ? [{ kind: "tool", text: "Artifact: /srv/project/second.html" }] : [])];
        channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: updated ? "two" : "one" }, page: { ...base, entries }, modes: null, tasks: [] });
      };
      window.addEventListener("test-artifact-update", () => send(true));
      send(false);
      return new Promise<T>(() => {});
    };
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: /Artifacts/ }).click();
  const list = page.getByRole("listbox", { name: "Artifacts" });
  const first = list.getByRole("option", { name: /first.html/ });
  await expect(first).toBeVisible();
  const frame = page.locator(".agartframe");
  await expect(frame).toBeVisible();
  const reads = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_artifact").length);
  await list.evaluate(element => { element.style.height = "100px"; element.style.overflow = "auto"; element.scrollTop = 60; });
  const active = list.getByRole("option", { name: /file-10.html/ });
  await active.focus();
  const position = await active.evaluate(element => element.getBoundingClientRect().top);
  await active.evaluate(element => { element.dataset.identity = "kept"; });
  await frame.evaluate(element => { element.dataset.identity = "kept"; });
  await page.evaluate(() => window.dispatchEvent(new Event("test-artifact-update")));
  await expect(list.getByRole("option", { name: /second.html/ })).toBeVisible();
  await expect(active).toHaveAttribute("data-identity", "kept");
  await expect(active).toBeFocused();
  await expect.poll(() => active.evaluate(element => element.getBoundingClientRect().top)).toBe(position);
  await expect(frame).toHaveAttribute("data-identity", "kept");
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_artifact").length)).toBe(reads);
  const fold = page.getByRole("button", { name: "Fold", exact: true });
  await fold.click();
  await expect(page.getByRole("button", { name: "Show", exact: true })).toHaveAttribute("aria-expanded", "false");
  await expect(frame).toBeHidden();
  await expect(frame).toHaveAttribute("src", "about:blank");
  await page.getByRole("button", { name: "Show", exact: true }).click();
  await expect(frame).toBeVisible();
  await expect(frame).toHaveAttribute("data-identity", "kept");
  await expect(frame).toHaveAttribute("src", /data:text\/html/);
  const exportLink = page.frameLocator(".agartframe").getByRole("link", { name: "Export SVG" });
  await exportLink.evaluate(el => { el.textContent = "Export current graph"; });
  await page.frameLocator(".agartframe").getByRole("link", { name: "Export current graph" }).click();
  const exported = page.getByRole("tab", { name: /^graph.svg Close/ });
  await expect(exported).toHaveAttribute("aria-selected", "true");
  await expect(frame).toHaveAttribute("src", /data:text\/html/);
  await exported.locator("[data-mclose]").click();
  await expect(page.getByRole("tab", { name: /Artifacts/ })).toHaveAttribute("aria-selected", "true");
  await expect(page.frameLocator(".agartframe").getByRole("link", { name: "Export current graph" })).toBeVisible();
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (value: string) => { Reflect.set(window, "artifactCopied", value); } } }));
  const copy = page.getByRole("button", { name: "Copy path", exact: true });
  await copy.evaluate(element => { element.dataset.identity = "kept"; });
  await copy.click();
  await expect.poll(() => page.evaluate(() => Reflect.get(window, "artifactCopied"))).toBe("/srv/project/first.html");
  await expect(page.locator(".agpview.arts .agpacts .meta")).toHaveText("Copied /srv/project/first.html");
  await expect(copy).toHaveAttribute("data-identity", "kept");
  await expect(copy).toBeFocused();
  await expect(page.getByRole("button", { name: "Open file", exact: true })).toBeEnabled();
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: () => new Promise<void>(resolve => window.addEventListener("test-release-copy", () => resolve(), { once: true })) } }));
  await copy.click();
  await list.getByRole("option", { name: /second.html/ }).click();
  const status = page.locator(".agpview.arts .agpacts .meta");
  await expect(status).toContainText("second.html");
  await page.evaluate(() => window.dispatchEvent(new Event("test-release-copy")));
  await expect(status).toContainText("second.html");
  await expect(status).not.toContainText("Copied /srv/project/first.html");
  await page.evaluate(() => window.__navigation.open("home"));
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: /Artifacts/ }).click();
  const reopened = page.getByRole("listbox", { name: "Artifacts" });
  await expect(reopened.getByRole("option", { name: /first.html/ })).toBeVisible();
  await expect(page.locator(".agartframe")).toBeVisible();
  await expect(page.locator(".agpview.arts")).toHaveCount(1);
  await expect(page.locator(".agartlist")).toHaveCount(1);
  await reopened.getByRole("option", { name: /first.html/ }).click();
  await expect(reopened.getByRole("option", { name: /first.html/ })).toHaveAttribute("aria-selected", "true");
  await expect(status).toContainText("first.html");
  await page.getByRole("button", { name: "Fold", exact: true }).click();
  await expect(page.getByRole("button", { name: "Show", exact: true })).toBeFocused();
  await expect(page.locator(".agartframe")).toBeHidden();
  await expect(page.locator(".agpview.arts")).toHaveClass(/folded/);
});

test("diff-written artifacts outside the folder appear in Artifacts and open from chat links", async ({ page }) => {
  const artifact = "/home/user/.gemini/antigravity-cli/brain/session-1/mock.html";
  const src = `data:text/html,${encodeURIComponent("<p>Mock preview</p>")}`;
  await openDesktop(page, true, { agent_sessions: [], agent_artifact: { kind: "html", size: 20, src } });
  await page.evaluate(path => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args?.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: "notice-one" });
      const entries = [
        { kind: "user", text: "make a mock" },
        { kind: "tool", text: `File ../../.gemini/antigravity-cli/brain/session-1/mock.html [completed]\n[diff] ${path} +1 -0\n+<p>Mock preview</p>` },
        { kind: "agent", text: `Preview: \`${path}\``, html: `<p>Preview: <code>${path}</code></p>` },
      ];
      channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: "diff-1" }, page: { ...base, session: { ...(base.session as Record<string, unknown>), cwd: "/home/user/work/repo" }, entries }, modes: null, tasks: [] });
      return new Promise<T>(() => {});
    };
  }, artifact);
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "antigravity", title: "Mock session", cwd: "/home/user/work/repo", status: "idle", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await expect(page.getByRole("tab", { name: /Artifacts/ })).toBeVisible();
  await page.locator("code.fref[data-file]").click();
  await expect(page.getByRole("tab", { name: /Artifacts/ })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("listbox", { name: "Artifacts" }).getByRole("option", { name: /mock.html/ })).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".agartframe")).toBeVisible();
});

test("artifacts folder can be minimized and its top list bar resized and reset", async ({ page }) => {
  const src = `data:text/html,${encodeURIComponent("<p>Preview body</p>")}`;
  await openDesktop(page, true, { agent_sessions: [], agent_artifact: { kind: "html", size: 20, src } });
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args?.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: "notice-one" });
      const entries = Array.from({ length: 8 }, (_, i) => ({ kind: "tool", text: `Artifact: /srv/project/doc-${i}.html` }));
      channel.onmessage({ kind: "snapshot", resumed: false, cursor: { start: 0, next: entries.length, fingerprint: "arts-8" }, page: { ...base, entries }, modes: null, tasks: [] });
      return new Promise<T>(() => {});
    };
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Artifacts resize", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: /Artifacts/ }).click();

  const list = page.getByRole("listbox", { name: "Artifacts" });
  const grip = page.getByRole("separator", { name: "Resize artifacts list" });
  const frame = page.locator(".agartframe");
  await expect(list).toBeVisible();
  await expect(grip).toBeVisible();
  await expect(frame).toBeVisible();

  const box = await grip.boundingBox();
  expect(box).not.toBeNull();
  const startY = box!.y + box!.height / 2;
  const startX = box!.x + box!.width / 2;
  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(startX, startY + 60);
  await page.mouse.up();

  const draggedHeight = await list.evaluate(el => Math.round(el.getBoundingClientRect().height));
  expect(draggedHeight).toBeGreaterThanOrEqual(120);

  await grip.focus();
  await page.keyboard.press("ArrowUp");
  const steppedUp = await list.evaluate(el => Math.round(el.getBoundingClientRect().height));
  expect(steppedUp).toBe(draggedHeight - 16);
  await page.keyboard.press("ArrowDown");
  const steppedDown = await list.evaluate(el => Math.round(el.getBoundingClientRect().height));
  expect(steppedDown).toBe(draggedHeight);

  await grip.dblclick();
  await expect(page.locator(".agpview.arts")).not.toHaveClass(/sized/);

  await page.getByRole("button", { name: "Minimize artifacts folder" }).click();
  await expect(list).toBeHidden();
  await expect(grip).toBeHidden();
  await expect(frame).toBeVisible();
  await expect(page.locator(".agartbar .cur")).toHaveText("doc-7.html");

  await page.getByRole("button", { name: "Expand artifacts folder" }).click();
  await expect(list).toBeVisible();
  await expect(grip).toBeVisible();
});

async function openEditablePage(page: Page, html: string) {
  const script = readFileSync(new URL("../../../../crates/app/src/agents/preview-script.html", import.meta.url), "utf8");
  const src = "https://preview.test/second.html";
  await page.route("https://preview.test/**", route => route.fulfill({
    contentType: "text/html",
    body: script + (route.request().url() === src ? html : "<h1>Other page</h1>"),
  }));
  const entries = ["first", "second"].map(name => ({ kind: "tool", text: "Artifact: /srv/project/" + name + ".html" }));
  await openDesktop(page, false, {
    agent_view: { entries },
    agent_artifact: { kind: "html", size: html.length, src },
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: /Artifacts/ }).click();
  return page.locator(".art-editor").first();
}

test("HTML element edits stay in their frame and draft only the requested change", async ({ page }) => {
  const html = '<h1 id="hero">Orbit<br>Studio</h1><button onclick="this.textContent=123"><i></i>Start</button><p><strong>Keep</strong> this</p><svg width="30" height="30"><rect width="30" height="30"/></svg>';
  const editor = await openEditablePage(page, html);
  const frame = editor.frameLocator("iframe");
  const title = frame.locator("h1");
  const chat = page.locator("#agmsg");
  await chat.fill("Keep my draft.");
  await editor.getByRole("button", { name: "Edit element" }).click();
  await frame.locator("button").click();
  await expect(frame.locator("button")).toHaveText("Start");
  const text = editor.getByLabel("Element text");
  await text.fill("Launch");
  await expect(frame.locator("button i")).toHaveCount(1);
  await expect(frame.locator("button")).toHaveText("Launch");
  await title.click();
  await expect(text).toHaveValue("Orbit\nStudio");
  await text.fill("Planet");
  await editor.getByRole("button", { name: "Undo" }).click();
  await expect(title.locator("br")).toHaveCount(1);
  await text.fill("Planet");
  await expect(title).toHaveText("Planet");
  await editor.getByRole("spinbutton").fill("42");
  await expect(title).toHaveCSS("font-size", "42px");
  await editor.getByRole("button", { name: "Undo" }).click();
  await expect(title).not.toHaveCSS("font-size", "42px");
  await editor.getByLabel("Text", { exact: true }).fill("#4455cc");
  await expect(title).toHaveCSS("color", "rgb(68, 85, 204)");
  await editor.getByLabel("Element request").fill("Make this bold.");
  await editor.getByText("Draft in chat").click();
  await expect(chat).toHaveValue(/^Keep my draft\.\n\nEdit only.*second\.html.*#hero.*Orbit.*Planet.*Make this bold\.$/s);
  await expect(chat).toHaveValue(/#4455cc/);
  await expect(chat).not.toHaveValue(/Launch/);
  await frame.locator("p").click({ position: { x: 100, y: 5 } });
  await expect(text).toBeHidden();
  await frame.locator("rect").click();
  await editor.getByLabel("Hue").fill("90");
  await expect(frame.locator("svg")).toHaveCSS("filter", "hue-rotate(90deg)");
  await editor.getByRole("button", { name: "Undo" }).click();
  await expect(frame.locator("svg")).toHaveCSS("filter", "none");
  await editor.getByText("Done", { exact: true }).click();
  await frame.locator("button").click();
  await expect(frame.locator("button")).toHaveText("123");
  await editor.getByRole("button", { name: "Compare with" }).click();
  await page.getByRole("menuitemradio", { name: "first.html" }).click();
  await expect(page.locator(".art-editor").last().frameLocator("iframe").locator("h1")).toHaveText("OrbitStudio");
  const comparison = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_artifact").at(-1));
  expect(comparison?.args.alongside).toBe(await editor.locator("iframe").getAttribute("src"));
  await expect(title).toHaveText("Planet");
  await editor.getByRole("button", { name: "Zoom out" }).click();
  await expect(editor.getByRole("button", { name: "Reset preview zoom" })).toHaveText("75%");
  await expect(page.locator(".art-editor").last().getByRole("button", { name: "Reset preview zoom" })).toHaveText("100%");
  await page.getByRole("button", { name: "Close comparison" }).click();
  await expect(page.locator(".art-editor")).toHaveCount(1);
});

test("element picking blocks page capture handlers until Done", async ({ page }) => {
  const editor = await openEditablePage(page, `<button>Start</button><script>
    window.addEventListener("click", e => e.target.textContent = "Activated", true);
  </script>`);
  const button = editor.frameLocator("iframe").locator("button");
  await editor.getByText("Edit element").click();
  await button.click();
  await expect(editor.getByLabel("Element text")).toBeVisible();
  expect(await button.innerText()).toBe("Start");
  await editor.getByText("Done", { exact: true }).click();
  await button.click();
  await expect(button).toHaveText("Activated");
});

test("navigating to a sibling page cannot draft edits against the original artifact", async ({ page }) => {
  const editor = await openEditablePage(page, '<a href="other.html">Next</a>');
  const frame = editor.frameLocator("iframe");
  await frame.getByText("Next").click();
  await expect(frame.getByText("Other page")).toBeVisible();
  await editor.getByText("Return to artifact").click({ timeout: 2500 });
  await expect(frame.getByText("Next")).toBeVisible();
  await expect(editor.getByText("Edit element")).toBeEnabled();
});

test("reselecting a component after a page update reads its current contents", async ({ page }) => {
  const editor = await openEditablePage(page, '<h1>First</h1><button onclick="document.querySelector(\'h1\').textContent=\'Second\'">Refresh</button>');
  const frame = editor.frameLocator("iframe");
  await editor.getByText("Edit element").click();
  await frame.locator("h1").click();
  await expect(editor.getByLabel("Element text")).toHaveValue("First");
  await editor.getByText("Done", { exact: true }).click();
  await frame.locator("button").click();
  await editor.getByText("Edit element").click();
  await frame.locator("h1").click();
  await expect(editor.getByLabel("Element text")).toHaveValue("Second", { timeout: 2000 });
});

test("unsent element requests stay with the selected element until drafted", async ({ page }) => {
  const editor = await openEditablePage(page, "<h1>Title</h1><p>Caption</p>");
  const frame = editor.frameLocator("iframe");
  const request = editor.getByLabel("Element request");
  await editor.getByText("Edit element").click();
  await frame.locator("h1").click();
  await request.fill("Shorten the title");
  await frame.locator("p").click();
  await expect(request).toHaveValue("");
  await request.fill("Change the caption");
  await frame.locator("h1").click();
  await expect(request).toHaveValue("Shorten the title");
  await editor.getByText("Draft in chat").click();
  await expect(request).toHaveValue("");
  await expect(page.locator("#agmsg")).not.toHaveValue(/caption/);
  await frame.locator("p").click();
  await expect(request).toHaveValue("Change the caption");
});
