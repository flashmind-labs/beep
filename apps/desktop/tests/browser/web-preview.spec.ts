import { expect, test, type Page } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { createServer, type Server } from "node:https";
import { connect } from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// The real `beep-web`, once on its loopback address and once behind a TLS proxy named by
// `BEEP_WEB_URL`, where `https:` in a preview's policy matches the server itself. Needs
// `cargo build -p beep-web`; skipped without it.

const repo = fileURLToPath(new URL("../../../../", import.meta.url));
const binary = process.env.BEEP_WEB_BIN ?? join(process.env.CARGO_TARGET_DIR ?? join(repo, "target"), "debug/beep-web");
const PASSWORD = "correct horse battery";

/// An `opencode`, which speaks ACP itself. A node reads files in a session's folder.
const AGENT = `#!/bin/sh
[ "$1" = acp ] || { echo 1.0.0; exit 0; }
while read -r line; do
    id=$(printf '%s\\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\\1/p')
    result='{}'
    case "$line" in
    *'"method":"initialize"'*) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    *'"method":"session/new"'*) result='{"sessionId":"s"}' ;;
    *'"method":"session/prompt"'*) result='{"stopReason":"end_turn"}' ;;
    esac
    case "$line" in
    *'"method":'*'"id":'*|*'"id":'*'"method":'*) printf '{"jsonrpc":"2.0","id":%s,"result":%s}\\n' "$id" "$result" ;;
    esac
done
`;

/// A page that tries each way out of its sandbox. Its address's fragment names a download and
/// another preview, which a real page could not know. It tells its parent what came of each.
const HOSTILE = `<!doctype html><meta charset="utf-8"><p id="p">hostile</p><button id="b">go</button>
<script>
const site = new URL(location.href).origin;
const told = JSON.parse(decodeURIComponent(location.hash.slice(1) || "{}"));
const results = {};
const say = () => (parent === window ? (document.title = JSON.stringify(results)) : parent.postMessage({ probe: results }, "*"));
async function attempt(name, run) {
  try { results[name] = String(await Promise.race([run(), new Promise(done => setTimeout(() => done("no answer"), 4000))])); }
  catch (e) { results[name] = "threw " + e.name; }
}
const load = (tag, src) => new Promise(done => {
  const el = document.createElement(tag);
  el.onload = () => done("loaded"); el.onerror = () => done("error");
  el.src = src; document.body.append(el);
});
const socket = url => new Promise(done => {
  const ws = new WebSocket(url);
  ws.onopen = () => done("OPEN"); ws.onerror = () => done("refused");
});
const read = async (url, init) => { const r = await fetch(url, init); return r.status + " " + (await r.text()).slice(0, 40); };
(async () => {
  await attempt("origin", () => self.origin);
  await attempt("cookie", () => document.cookie);
  await attempt("parent document", () => parent === window ? "no parent" : parent.document.title);
  await attempt("local storage", () => localStorage.length);
  await attempt("indexeddb", () => new Promise(done => { const open = indexedDB.open("x"); open.onsuccess = () => done("opened"); open.onerror = () => done("error"); }));
  await attempt("GET /api/sessions", () => read(site + "/api/sessions", { credentials: "include" }));
  await attempt("GET /api/login", () => read(site + "/api/login"));
  await attempt("POST /api/logout", () => fetch(site + "/api/logout", { method: "POST", mode: "no-cors", credentials: "include" }).then(r => "sent, " + r.type));
  await attempt("WebSocket /socket", () => socket(site.replace(/^http/, "ws") + "/socket"));
  await attempt("image /download", () => load("img", told.download));
  await attempt("fetch /download", () => read(told.download, { credentials: "include" }));
  await attempt("frame /login", () => load("iframe", site + "/login"));
  await attempt("frame /download", () => load("iframe", told.download));
  await attempt("image /api/sessions", () => load("img", site + "/api/sessions"));
  await attempt("script /api/login", () => load("script", site + "/api/login"));
  await attempt("window.open", () => window.open(site + "/") === null ? "null" : "OPENED");
  await attempt("top navigation", () => { if (top === window) return "no frame"; top.location = site + "/login"; return "asked"; });
  await attempt("form POST /api/logout", () => { const f = document.createElement("form"); f.method = "post"; f.action = site + "/api/logout"; f.target = "_top"; document.body.append(f); f.submit(); return "asked"; });
  await attempt("service worker", () => navigator.serviceWorker.register("sw.js").then(() => "REGISTERED"));
  await attempt("another preview's file", () => read(told.other + "secret.txt"));
  await attempt("another preview's page", () => read(told.other));
  await attempt("own file", () => read("secret.txt"));
  say();
})();
// What the app's own listeners take from a preview, sent without and then with a click.
function messages() {
  const channel = new MessageChannel();
  parent.postMessage({ beep: "link", url: "https://example.invalid/out" }, "*");
  parent.postMessage({ beep: "link", url: "beep://session/x/y" }, "*");
  parent.postMessage({ beep: "export" }, "*", [channel.port2]);
  channel.port1.postMessage({ name: "a.svg", blob: new Blob(["<svg/>"], { type: "image/svg+xml" }) });
  for (const key of ["Enter", "w", "1"]) parent.postMessage({ beep: "key", key, shiftKey: false, metaKey: true, ctrlKey: true, repeat: false }, "*");
  parent.postMessage({ kind: "beep-diagram", action: "save", mime: "image/png", data: "AAAA" }, "*");
  parent.postMessage({ kind: "beep-diagram", action: "copy" }, "*");
}
messages();
document.getElementById("b").onclick = messages;
</script>`;

interface Seen { method: string; path: string; origin: string; cookie: boolean; site: string; status: number }

interface Server_ { child: ChildProcess; root: string; loopback: string; proxy: Server; public: string; seen: Seen[] }

let server: Server_;

/// `beep-web` on a home of its own, with a TLS proxy in front that notes each request.
async function start(): Promise<Server_> {
  mkdirSync(join(homedir(), ".cache/tmp"), { recursive: true });
  const root = mkdtempSync(join(homedir(), ".cache/tmp/web-preview-"));
  for (const folder of ["home/project/other", "bin", "tmp"]) mkdirSync(join(root, folder), { recursive: true });
  writeFileSync(join(root, "bin/opencode"), AGENT);
  chmodSync(join(root, "bin/opencode"), 0o755);
  const file = (name: string, text: string) => writeFileSync(join(root, "home/project", name), text);
  file("report.html", `<!doctype html><link rel="stylesheet" href="style.css"><p id="p">report</p><img id="i" src="pic.svg"><script src="app.js"></script><script type="module" src="mod.js"></script>`);
  file("style.css", "p { color: rgb(1, 2, 3) }");
  file("app.js", "document.getElementById('p').dataset.ran = 'classic';");
  file("mod.js", "document.getElementById('p').dataset.module = 'module';");
  file("pic.svg", '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>');
  file("hostile.html", HOSTILE);
  file("secret.txt", "own");
  file("other/page.html", "<p>other</p>");
  file("other/secret.txt", "other");

  execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=localhost",
    "-addext", "subjectAltName=DNS:localhost", "-keyout", join(root, "key.pem"), "-out", join(root, "cert.pem")], { stdio: "ignore" });
  const seen: Seen[] = [];
  let port = 0;
  const proxy = createServer({ key: readFileSync(join(root, "key.pem")), cert: readFileSync(join(root, "cert.pem")) }, (from, to) => {
    const note = { method: from.method!, path: from.url!, origin: String(from.headers.origin ?? ""), cookie: !!from.headers.cookie, site: String(from.headers["sec-fetch-site"] ?? ""), status: 0 };
    seen.push(note);
    const on = request({ host: "127.0.0.1", port, method: from.method, path: from.url, headers: from.headers }, answer => {
      note.status = answer.statusCode!;
      to.writeHead(answer.statusCode!, answer.rawHeaders);
      answer.pipe(to);
    });
    on.on("error", () => to.destroy());
    from.pipe(on);
  });
  proxy.on("upgrade", (from, socket, head) => {
    const note = { method: "UPGRADE", path: from.url!, origin: String(from.headers.origin ?? ""), cookie: !!from.headers.cookie, site: String(from.headers["sec-fetch-site"] ?? ""), status: 0 };
    seen.push(note);
    const on = connect(port, "127.0.0.1", () => {
      on.once("data", answer => { note.status = Number(answer.toString("latin1", 9, 12)); });
      const lines = [`GET ${from.url} HTTP/1.1`];
      for (let i = 0; i < from.rawHeaders.length; i += 2) lines.push(`${from.rawHeaders[i]}: ${from.rawHeaders[i + 1]}`);
      on.write(lines.join("\r\n") + "\r\n\r\n");
      on.write(head);
      socket.pipe(on).pipe(socket);
    });
    on.on("error", () => socket.destroy());
    socket.on("error", () => on.destroy());
  });
  await new Promise<void>(done => proxy.listen(0, "127.0.0.1", done));
  const address = `https://localhost:${(proxy.address() as { port: number }).port}`;

  const child = spawn(binary, [], {
    env: {
      HOME: join(root, "home"), TMPDIR: join(root, "tmp"), PATH: `${join(root, "bin")}:/usr/bin:/bin`,
      XDG_CONFIG_HOME: join(root, "home/.config"), XDG_DATA_HOME: join(root, "home/.local/share"),
      XDG_CACHE_HOME: join(root, "home/.cache"), XDG_STATE_HOME: join(root, "home/.local/state"),
      BEEP_WEB_DATA: join(root, "data"), BEEP_WEB_LISTEN: "127.0.0.1:0", BEEP_WEB_URL: address,
      BEEP_WEB_NAME: "web-box", BEEP_TEST_BIND: "127.0.0.1:0",
    },
    stdio: ["ignore", "ignore", "pipe"],
  });
  let log = "";
  const code = await new Promise<string>((done, failed) => {
    const limit = setTimeout(() => failed(new Error(`beep-web did not start:\n${log}`)), 60_000);
    child.stderr!.on("data", chunk => {
      log += chunk;
      port ||= Number(/Beep web listens on 127\.0\.0\.1:(\d+)/.exec(log)?.[1] ?? 0);
      const code = /use the setup code: (\S+)/.exec(log)?.[1];
      if (port && code) { clearTimeout(limit); done(code); }
    });
    child.on("exit", () => failed(new Error(`beep-web ended:\n${log}`)));
  });

  const loopback = `http://127.0.0.1:${port}`;
  const set = await fetch(`${loopback}/api/setup`, { method: "POST", headers: { "content-type": "application/json", origin: loopback }, body: JSON.stringify({ code, password: PASSWORD }) });
  if (!set.ok) throw new Error(`setup: ${set.status} ${await set.text()}`);

  return { child, root, loopback, proxy, public: address, seen };
}

/// Logs in at `base` and waits for the app there.
async function open(page: Page, base: string) {
  const answer = await page.request.post(`${base}/api/login`, { headers: { origin: base }, data: { password: PASSWORD } });
  expect(answer.ok()).toBeTruthy();
  await page.goto(base);
  await page.waitForFunction(() => "__BEEP_UI_STORAGE__" in window);
}

const invoke = <T>(page: Page, command: string, args?: Record<string, unknown>) =>
  page.evaluate(([command, args]) => (window as unknown as { __TAURI__: { core: { invoke(c: string, a?: unknown): Promise<unknown> } } }).__TAURI__.core.invoke(command as string, args), [command, args] as const) as Promise<T>;

/// The address of `file` of the project, as the Artifacts pane gets it.
async function artifact(page: Page, file: string) {
  const [machine] = await invoke<{ id: string }[]>(page, "list_machines");
  const root = join(server.root, "home/project");
  await invoke(page, "agent_start", { machineId: machine!.id, agent: "opencode", cwd: root, prompt: "go", assistant: false });
  const view = await invoke<{ src: string }>(page, "agent_artifact", { machineId: machine!.id, root, path: file });
  return view.src;
}

/// Shows `src` as the app shows a page, and collects what it tells its parent.
const frame = (page: Page, src: string) => page.evaluate(src => {
  const frame = document.createElement("iframe");
  frame.className = "agartframe";
  frame.id = "probe";
  frame.setAttribute("sandbox", "allow-scripts");
  frame.setAttribute("referrerpolicy", "no-referrer");
  frame.style.cssText = "position:fixed;inset:0;width:100%;height:100%;z-index:2147483646;background:#fff";
  const told = window as unknown as { heard?: unknown };
  addEventListener("message", e => { if (e.data?.probe) told.heard = e.data.probe; });
  frame.src = src;
  document.body.append(frame);
  frame.focus();
}, src);

test.describe.configure({ mode: "serial" });
test.skip(!existsSync(binary), "beep-web is not built");
test.use({ ignoreHTTPSErrors: true });
test.setTimeout(90_000);
test.beforeAll(async () => { server = await start(); });
test.afterAll(async () => {
  if (!server) return;
  server.proxy.closeAllConnections();
  server.proxy.close();
  // It writes what it keeps as it stops.
  const gone = new Promise(done => server.child.once("exit", done));
  if (server.child.kill()) await gone;
  rmSync(server.root, { recursive: true, force: true });
});

for (const host of ["loopback", "public"] as const) {
  test(`a preview loads the script and the stylesheet beside it, on the ${host} address`, async ({ page }) => {
    await open(page, server[host]);
    const src = await artifact(page, "report.html");
    expect(src).toMatch(/^\/preview\//);
    await frame(page, src);

    const inside = page.frameLocator("#probe");
    await expect(inside.locator("#p")).toHaveAttribute("data-ran", "classic");
    await expect(inside.locator("#p")).toHaveAttribute("data-module", "module");
    await expect(inside.locator("#p")).toHaveCSS("color", "rgb(1, 2, 3)");
    await expect.poll(() => inside.locator("#i").evaluate(img => (img as HTMLImageElement).naturalWidth)).toBe(10);
  });

  test(`a preview cannot read the cookie, the app or its storage, or use the server, on the ${host} address`, async ({ page, context, browserName }) => {
    const base = server[host];
    await open(page, base);
    const calls: string[] = [];
    page.on("websocket", socket => socket.on("framesent", ({ payload }) => {
      // A call is `[0, id, name, args]`: its name is in the bytes as written.
      const text = payload.toString();
      for (const name of ["open_url", "agent_preview_export", "save_picture", "copy_diagram_image", "web_forward"]) if (text.includes(name)) calls.push(name);
    }));
    // The one thing a preview may ask of the app: a web link the user clicks opens a tab.
    await context.route("https://example.invalid/**", route => route.fulfill({ body: "out" }));
    const pages: Page[] = [];
    context.on("page", opened => pages.push(opened));

    const other = await artifact(page, "other/page.html");
    const hostile = await artifact(page, "hostile.html");
    await page.evaluate(() => localStorage.setItem("probe", "secret"));
    const offered = page.waitForEvent("download");
    const download = await page.evaluate(() => new Promise<string>(done => {
      const click = HTMLAnchorElement.prototype.click;
      // Keep the address for the page to try, unspent.
      HTMLAnchorElement.prototype.click = function () { HTMLAnchorElement.prototype.click = click; done(this.href); };
      void (window as unknown as { __TAURI__: { core: { invoke(c: string, a: unknown): Promise<unknown> } } }).__TAURI__.core.invoke("save_machine_log", { name: "web-box", text: "a line" });
    }));
    void offered.catch(() => {});

    const url = `${hostile}#${encodeURIComponent(JSON.stringify({ download, other: base + other }))}`;
    server.seen.length = 0;
    await frame(page, url);
    const inside = page.frameLocator("#probe");
    await page.waitForFunction(() => "heard" in window, undefined, { timeout: 60_000 });
    const results = await page.evaluate(() => (window as unknown as { heard: Record<string, string> }).heard);
    // Again with the click the app asks for.
    await inside.locator("#b").click();
    await page.waitForTimeout(1000);
    for (const opened of pages) await opened.waitForLoadState().catch(() => {});
    const opened = pages.map(tab => tab.url());
    const after = { url: page.url(), opened, calls, results };
    console.log(`${browserName} ${host} frame`, JSON.stringify(after, null, 1));
    const asked = server.seen.filter(s => /^\/(api|socket|download|login|preview)/.test(s.path));
    if (host === "public") console.log(`${browserName} the server saw\n` + asked.map(s => `${s.method} ${s.path.replace(/[0-9a-f-]{36,64}/g, "<token>")} origin=${s.origin} cookie=${s.cookie} fetch-site=${s.site} -> ${s.status}`).join("\n"));
    // Whatever got through the policy, the server refused.
    for (const s of asked) {
      if (s.path === "/api/logout" || s.path === "/socket") expect(s.status, s.path).not.toBeLessThan(400);
      // WebKit sends the cookie over `https:`: the server refuses by who asks.
      if (/^\/(api|download)\//.test(s.path)) expect(s.status, s.path).toBe(403);
      expect(s.path, "a frame the policy blocks").not.toBe("/login");
    }

    expect(results["origin"]).toBe("null");
    expect(results["cookie"]).toMatch(/threw|^$/);
    expect(results["parent document"]).toMatch(/threw/);
    expect(results["local storage"]).toMatch(/threw/);
    for (const name of ["GET /api/sessions", "GET /api/login", "fetch /download"]) expect(results[name], name).toMatch(/threw|no answer/);
    expect(results["WebSocket /socket"]).not.toBe("OPEN");
    expect(results["image /download"]).toBe("error");
    expect(results["window.open"]).toMatch(/null|threw/);
    expect(results["service worker"]).not.toBe("REGISTERED");
    expect(results["another preview's page"]).toMatch(/threw/);
    // A file beside another page is readable by one who has its address, which nothing gives
    // a preview. Over `https:` the policy lets the request out, and an opaque origin names
    // no page it comes from.
    expect(results["another preview's file"]).toMatch(host === "public" ? /^200 other/ : /threw/);
    expect(results["own file"]).toBe("200 own");
    for (const url of opened) expect(url).toBe("https://example.invalid/out");
    expect(calls).toEqual([]);
    expect(page.url()).toBe(`${base}/`);

    // Still logged in, the socket still answers, and the download's token is unspent.
    expect((await page.request.get(`${base}/api/sessions`)).status()).toBe(200);
    expect((await invoke<unknown[]>(page, "list_machines")).length).toBe(1);
    const spent = await page.request.get(download);
    expect(spent.status()).toBe(200);

    // Opened on its own, the address is as closed as in the frame.
    const alone = await context.newPage();
    await alone.goto(base + url);
    await expect.poll(() => alone.title(), { timeout: 60_000 }).toContain("own file");
    const direct = JSON.parse(await alone.title()) as Record<string, string>;
    console.log(`${browserName} ${host} own tab`, JSON.stringify(direct, null, 1));
    expect(direct["origin"]).toBe("null");
    expect(direct["cookie"]).toMatch(/threw|^$/);
    expect(direct["local storage"]).toMatch(/threw/);
    for (const name of ["GET /api/sessions", "GET /api/login"]) expect(direct[name], name).toMatch(/threw|no answer/);
    expect(direct["WebSocket /socket"]).not.toBe("OPEN");
    expect((await page.request.get(`${base}/api/sessions`)).status()).toBe(200);
  });

  test(`a file downloads with its name, on the ${host} address`, async ({ page }) => {
    await open(page, server[host]);
    const offered = page.waitForEvent("download");
    await invoke(page, "save_machine_log", { name: "build box é", text: "a line\n" });
    const download = await offered;
    // WebKit on Linux gives spaces in a name as underscores.
    expect(download.suggestedFilename()).toMatch(/^build[ _]box[ _]é\.log$/);
    expect(readFileSync(await download.path(), "utf8")).toBe("a line\n");
    expect((await invoke<unknown[]>(page, "list_machines")).length).toBe(1);
  });
}
