import { expect, test, type BrowserContext, type Locator } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { extname, resolve } from "node:path";
import { openWeb, session } from "./web-env.ts";

// The headless shell has no notifications; the whole browser, headless, has.
test.use({ channel: "chromium" });

/// A server of the built pages: a browser fetches a service worker itself, past what a test
/// routes. The app's page is at `/`, as `beep-web` serves it.
let server: Server, origin: string;
const TYPES: Record<string, string> = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html", ".png": "image/png" };

test.beforeAll(async () => {
  const dist = resolve(import.meta.dirname, "../../dist");
  server = createServer((request, response) => {
    const path = new URL(request.url ?? "/", "http://localhost").pathname;
    const file = resolve(dist, path === "/" ? "center.html" : path.slice(1));
    void readFile(file).then(
      body => response.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" }).end(body),
      () => response.writeHead(404).end(),
    );
  });
  await new Promise<void>(listening => server.listen(0, "127.0.0.1", listening));
  const address = server.address();
  origin = `http://127.0.0.1:${typeof address === "object" && address ? address.port : 0}`;
});
test.afterAll(() => { server.close(); });

const shown = (context: BrowserContext) => context.serviceWorkers()[0]?.evaluate(async () => {
  const { registration } = self as unknown as { registration: ServiceWorkerRegistration };
  return (await registration.getNotifications()).map(n => n.title);
});

/// A click on the notification titled `title`, or on its button `action`.
const click = (context: BrowserContext, title: string, action = "") => context.serviceWorkers()[0]!.evaluate(async ({ title, action }) => {
  const { registration } = self as unknown as { registration: ServiceWorkerRegistration };
  const notification = (await registration.getNotifications()).find(n => n.title === title)!;
  const Click = Reflect.get(self, "NotificationEvent") as new (type: string, init: object) => Event;
  self.dispatchEvent(new Click("notificationclick", { notification, action }));
}, { title, action });

test("a notice shows once with two pages open, and its click shows or answers in one of them", async ({ context }) => {
  await context.grantPermissions(["notifications"], { origin });
  const pages = [await context.newPage(), await context.newPage()];
  for (const page of pages) await page.addInitScript(() => {
    const badges: number[] = [];
    Object.assign(navigator, { setAppBadge: async (n: number) => { badges.push(n); }, clearAppBadge: async () => { badges.push(0); } });
    Reflect.set(window, "badges", badges);
  });
  // The second is a project's own tab: it cannot show what is elsewhere, so it is not asked to.
  const alone = `#open=${encodeURIComponent(JSON.stringify({ alone: { kind: "project", project: "example/widget" } }))}`;
  for (const [page, hash] of [[pages[0]!, ""], [pages[1]!, alone]] as const) await openWeb(page, { agent_session_find: session }, { can: { notices: true }, url: `${origin}/${hash}` });
  const tell = async (notice: object) => {
    for (const page of pages) await page.evaluate(notice => window.__navigation.emit("web-notice", notice), notice);
  };

  const badge = () => pages[0]!.evaluate(() => (Reflect.get(window, "badges") as number[]).at(-1));
  for (const count of [2, 0]) {
    await pages[0]!.evaluate(count => window.__navigation.emit("web-waiting", count), count);
    await expect.poll(badge).toBe(count);
  }

  const done = { id: "notice:1", title: "Codex is done", body: "All tests pass.", target: { agent: session }, buttons: null };
  const asks = { id: "agent:1:build-box:codex:parity:build-box", title: "Codex asks", body: "Run it?", target: { agent: session }, buttons: ["Allow", "Deny"] };
  await tell(done);
  await tell(asks);
  await expect.poll(async () => (await shown(context))?.sort()).toEqual(["Codex asks", "Codex is done"]);
  // The same words told again have an id of their own, and are another notification.
  await tell({ ...done, id: "notice:2" });
  await expect.poll(async () => (await shown(context))?.sort()).toEqual(["Codex asks", "Codex is done", "Codex is done"]);

  const showing = async () => (await Promise.all(pages.map(page => page.locator("#agconv").isVisible()))).filter(Boolean).length;
  await click(context, "Codex is done");
  await expect.poll(showing).toBe(1);
  await expect(pages[0]!.locator("#agconv")).toBeVisible();

  await click(context, "Codex asks", "allow");
  const answers = async () => (await Promise.all(pages.map(page => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "notes_answer"))))).flat();
  await expect.poll(answers).toEqual([{ command: "notes_answer", args: { id: asks.id, allow: true } }]);
  await expect.poll(() => shown(context)).toEqual(["Codex is done"]);
});

test("Open in links to another machine's folder by the SSH name the browser keeps", async ({ page }) => {
  await page.addInitScript(() => document.addEventListener("click", event => {
    const link = event.target instanceof HTMLAnchorElement ? event.target.href : "";
    if (!/^(vscode|cursor|zed):/.test(link)) return;
    event.preventDefault();
    Reflect.set(window, "followed", [...(Reflect.get(window, "followed") ?? []), link]);
  }, true));
  const machine = (name: string, folder: string) => ({ id: name, name, online: true, folder, checking: false, checked_at: 1 });
  // A browser resolves `..` into the name before it: that folder gets no link.
  // The server is neither gpu-box nor build-box, where the sessions run.
  const mac = { id: "server", name: "server", enabled: true, status: "connected", error: null, permissions: {}, always_on: true };
  await openWeb(page, { mac_control: mac, project_machines: [machine("gpu-box", "C:\\Users\\example\\My #1"), machine("bad-box", "/../other")] });
  await page.evaluate(() => window.__navigation.open({ projects: { project: "example/widget" } }));
  const followed = () => page.evaluate(() => Reflect.get(window, "followed"));
  const open = async (item: RegExp) => {
    await page.getByRole("button", { name: "Open in", exact: true }).click();
    await page.getByRole("menuitem", { name: item }).click();
  };

  await page.getByRole("button", { name: "Open in", exact: true }).click();
  await expect(page.getByRole("menu")).not.toContainText("bad-box");
  await page.keyboard.press("Escape");

  await open(/^VS Code/);
  const sheet = page.getByRole("dialog", { name: "SSH name of gpu-box on your computer" });
  await sheet.getByRole("textbox").fill("-oProxyCommand=x");
  await sheet.getByRole("button", { name: "Save" }).click();
  await expect(sheet).toContainText("do not start with a hyphen");
  expect(await followed()).toBeUndefined();

  await sheet.getByRole("textbox").fill("dev@gpu-box");
  await sheet.getByRole("button", { name: "Save" }).click();
  await expect.poll(followed).toEqual(["vscode://vscode-remote/ssh-remote+dev@gpu-box/C:/Users/example/My%20%231"]);
  await open(/^Zed/);
  await expect.poll(followed).toContain("zed://ssh/dev@gpu-box/C:/Users/example/My%20%231");

  // A project's and a session's menu give the same, for a folder on another machine.
  const fromMenu = async (row: Locator, item: RegExp) => {
    await row.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Open in", exact: true }).click();
    await page.getByRole("menuitem", { name: item }).click();
  };
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await fromMenu(page.getByText("example/widget", { exact: true }).last(), /^Cursor/);
  await expect.poll(followed).toContain("cursor://vscode-remote/ssh-remote+dev@gpu-box/C:/Users/example/My%20%231");
  await page.evaluate(() => window.__navigation.open("home"));
  await page.getByText("First notification").filter({ visible: true }).first().click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Open in new tab" })).toBeVisible();
  await page.getByRole("menuitem", { name: "Open in", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Zed/ }).click();
  await page.getByRole("dialog", { name: "SSH name of build-box on your computer" }).getByRole("textbox").fill("build-box");
  await page.keyboard.press("Enter");
  await expect.poll(followed).toContain("zed://ssh/build-box/srv/project");

  expect(await page.evaluate(() => JSON.stringify(window.__navigation.calls()))).not.toContain("dev@gpu-box");
});
