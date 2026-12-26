import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test.use({ viewport: { width: 750, height: 832 }, hasTouch: true });

test("an artifact opens over the whole phone and Back leaves it", async ({ page }) => {
  const src = `data:text/html,${encodeURIComponent("<h1>Report</h1>")}`;
  await page.addInitScript(() => { Object.assign(window, { __BEEP_PHONE__: true }); });
  const session = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false };
  await openDesktop(page, false, {
    mobile_paired: true, agent_artifact: { kind: "html", size: 15, src },
    agent_view: { session: { ...session, question: null }, plan: [], entries: [{ kind: "tool", text: "Artifact: /srv/project/report.html" }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null },
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await page.getByRole("tab", { name: /Artifacts/ }).click();
  await expect(page.locator(".agartshow .agartframe")).toBeVisible();
  const shots = process.env.SHOTS;
  if (shots) await page.screenshot({ path: `${shots}/pane.png` });

  const full = page.getByRole("button", { name: "Full screen" });
  await full.click();
  const viewer = page.getByRole("dialog", { name: "report.html" });
  await expect(viewer).toBeVisible();
  expect(await viewer.boundingBox()).toEqual({ x: 0, y: 0, width: 750, height: 832 });
  const frame = viewer.locator("iframe");
  await expect(frame).toHaveAttribute("sandbox", "allow-scripts");
  await expect(viewer.frameLocator("iframe").getByRole("heading", { name: "Report" })).toBeVisible();
  expect((await frame.boundingBox())?.width).toBe(750);
  if (shots) await page.screenshot({ path: `${shots}/full.png` });

  // Android's Back sends Esc to what has the focus, here the page itself.
  await frame.focus();
  await frame.evaluate(el => el.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  await expect(viewer).toBeHidden();
  await expect(full).toBeFocused();

  await full.click();
  await viewer.getByRole("button", { name: "Close" }).click();
  await expect(viewer).toBeHidden();
});

const previewScript = () => readFileSync(new URL("../../../../crates/app/src/agents/preview-script.html", import.meta.url), "utf8");
const pageSrc = (html: string) => `data:text/html,${encodeURIComponent(previewScript() + html)}`;

/// Opens a session with artifacts named `names`, whose reads give `artifact`, on its Artifacts tab.
async function openArtifacts(page: Page, artifact: unknown, names = ["report.html"], responses: Record<string, unknown> = {}) {
  await page.setViewportSize({ width: 1280, height: 900 });
  const session = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false };
  await openDesktop(page, false, {
    agent_artifact: artifact, ...responses,
    agent_view: { session: { ...session, question: null }, plan: [], entries: names.map(name => ({ kind: "tool", text: `Artifact: /srv/project/${name}` })), earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null },
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await page.getByRole("tab", { name: /Artifacts/ }).click();
}

test("Esc after a click in a full screen document closes it and stays in the session", async ({ page }) => {
  await openArtifacts(page, { kind: "md", size: 9, html: "<p>Some notes</p>" }, ["notes.md"]);
  await page.getByRole("button", { name: "Full screen" }).click();
  const viewer = page.getByRole("dialog", { name: "notes.md" });
  await viewer.getByText("Some notes").click();
  await page.keyboard.press("Escape");
  await expect(viewer).toBeHidden();
  await expect(page.getByRole("tab", { name: /Artifacts/ })).toBeVisible();

  // Back on a phone sends Esc to the body when nothing has the focus.
  await page.getByRole("button", { name: "Full screen" }).click();
  await page.evaluate(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  });
  await expect(viewer).toBeHidden();
  await expect(page.getByRole("tab", { name: /Artifacts/ })).toBeVisible();
});

test("a web link in a full screen document opens in the browser", async ({ page }) => {
  await openArtifacts(page, { kind: "md", size: 9, html: '<p><a href="https://example.com/guide">Guide</a></p>' }, ["notes.md"]);
  await page.getByRole("button", { name: "Full screen" }).click();
  await page.getByRole("dialog", { name: "notes.md" }).getByRole("link", { name: "Guide" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "open_url").map(call => call.args))).toEqual([{ url: "https://example.com/guide" }]);
});

test("Esc inside a page leaves full screen, unless the page used it", async ({ page }) => {
  await openArtifacts(page, { kind: "html", size: 9, src: pageSrc('<h1>Report</h1><input aria-label="Search"><script>addEventListener("keydown", event => { if (event.target.matches("input")) event.preventDefault(); })</script>') });
  const pane = page.frameLocator(".agartshow iframe");
  await pane.getByRole("heading", { name: "Report" }).click();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("tab", { name: /Artifacts/ })).toBeVisible();

  await page.getByRole("button", { name: "Full screen" }).click();
  const viewer = page.getByRole("dialog", { name: "report.html" });
  await viewer.frameLocator("iframe").getByRole("textbox", { name: "Search" }).click();
  await page.keyboard.press("Escape");
  await page.waitForTimeout(100);
  await expect(viewer).toBeVisible();
  await viewer.frameLocator("iframe").getByRole("heading", { name: "Report" }).click();
  await page.keyboard.press("Escape");
  await expect(viewer).toBeHidden();
  await expect(page.getByRole("tab", { name: /Artifacts/ })).toBeVisible();
});

test("an export from full screen shows in the pane", async ({ page }) => {
  const svg = Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>').toString("base64");
  await openArtifacts(page, { kind: "html", size: 9, src: pageSrc(`<a href="data:image/svg+xml;base64,${svg}" download="graph.svg">Export</a>`) }, ["report.html"], { agent_preview_export: "/home/user/Downloads/graph.svg" });
  await page.getByRole("button", { name: "Full screen" }).click();
  const viewer = page.getByRole("dialog", { name: "report.html" });
  await viewer.frameLocator("iframe").getByRole("link", { name: "Export" }).click();
  await expect(page.getByRole("tab", { name: /^graph.svg Close/ })).toHaveAttribute("aria-selected", "true");
  await expect(viewer).toBeHidden();
});

test("full screen names the artifact it shows while another is read, and leaves that one alone", async ({ page }) => {
  await openArtifacts(page, { kind: "md", size: 9, html: "<p>First text</p>" }, ["first.md", "second.md"]);
  const list = page.getByRole("listbox", { name: "Artifacts" });
  await list.getByRole("option", { name: /first.md/ }).click();
  await expect(page.locator(".agartshow").getByText("First text")).toBeVisible();
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "agent_artifact") return invoke<T>(command, args);
      return new Promise<T>(done => window.addEventListener("test-read", () => done({ kind: "md", size: 9, html: "<p>Second text</p>" } as T), { once: true }));
    };
  });
  await list.getByRole("option", { name: /second.md/ }).click();
  await page.getByRole("button", { name: "Full screen" }).click();
  const viewer = page.getByRole("dialog", { name: "first.md" });
  await expect(viewer.getByText("First text")).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("test-read")));
  await expect(page.locator(".agartshow").getByText("Second text")).toBeAttached();
  await expect(viewer.getByText("First text")).toBeVisible();
});

const otherSession = { agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-two", agent: "codex", title: "Other session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } } as const;

for (const [place, target] of [["another session", otherSession], ["Home", "home"]] as const) test(`opening ${place} takes full screen away`, async ({ page }) => {
  await openArtifacts(page, { kind: "md", size: 9, html: "<p>Some notes</p>" }, ["notes.md"]);
  await page.getByRole("button", { name: "Full screen" }).click();
  const viewer = page.getByRole("dialog", { name: "notes.md" });
  await expect(viewer).toBeVisible();
  await page.evaluate(to => window.__navigation.open(to), target);
  await expect(viewer).toBeHidden();
});
