// Tauri's global API over `/socket`, for the pages a browser opens from `beep-web`. Only
// web.html loads it: it connects, seeds the UI storage, then loads the app.
// The frames are in crates/web/src/socket/frame.rs.
import { decode, encode } from "@msgpack/msgpack";

const RETRY_MS = 5_000;
const CONNECT_MS = 10_000;
/// How long the page may be without a connection before it says so.
const NOTICE_MS = 2_000;
const ACK_MS = 200;
const ACK_BYTES = 1024 * 1024;
/// The server refuses a larger frame.
export const FRAME_LIMIT = 64 * 1024 * 1024;
/// The close code of a connection whose login session ended.
export const ENDED = 4001;
/// Schemes a link may have to open a tab.
const LINKS = new Set(["http:", "https:", "mailto:"]);

/// The parts of `WebSocket` the bridge uses.
export interface Socket {
  binaryType: string;
  onopen: (() => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onclose: ((event: { code: number }) => void) | null;
  send(frame: Uint8Array<ArrayBuffer>): void;
  close(): void;
}

/// What the bridge asks of the browser.
export interface Browser {
  socket(): Socket;
  shown(): boolean;
  /// Opens a link in a new tab; it must run inside the click that asked.
  open(url: string): void;
  /// Opens a link no click asked for, or shows it when the browser does not let that.
  offer(url: string): void;
  download(url: string, name: string): void;
  reload(): void;
  toLogin(): void;
  /// Whether the session still holds, or null when the server does not answer.
  loggedIn(): Promise<boolean | null>;
  offline(offline: boolean): void;
}

interface Call {
  frame: Uint8Array<ArrayBuffer>;
  resolve(value: unknown): void;
  reject(error: unknown): void;
}

type ChannelCall = { message: unknown; index: number } | { end: true; index: number };
type Listener = (event: { payload: unknown }) => void;

/// A JSON value comes as its text, bytes as an `ArrayBuffer` of their own.
function value(sent: unknown): unknown {
  if (typeof sent === "string") return JSON.parse(sent);
  if (sent instanceof Uint8Array) return new Uint8Array(sent).buffer;
  throw new Error("The server sent a value of an unknown type.");
}

/// A command's arguments as Tauri serializes them.
export function serialize(args: unknown): string {
  return JSON.stringify(args ?? {}, (_key, part: unknown) => {
    if (part instanceof Map) return Object.fromEntries(part);
    if (part instanceof Uint8Array) return Array.from(part);
    if (part instanceof ArrayBuffer) return Array.from(new Uint8Array(part));
    return part;
  });
}

/// `URL.parse`, which Safari has only from version 18.
function address(text: unknown): URL | null {
  try {
    return new URL(String(text));
  } catch {
    return null;
  }
}

export function createBridge(browser: Browser) {
  const calls = new Map<number, Call>();
  const callbacks = new Map<number, (call: ChannelCall) => void>();
  const listeners = new Map<string, Set<Listener>>();
  let socket: Socket | null = null;
  let label: string | null = null;
  /// Whether the server has greeted this connection: only then are calls sent.
  let attached = false;
  let received = 0;
  let unacknowledged = 0;
  let lastCall = 0;
  let lastCallback = 0;
  let ackTimer: ReturnType<typeof setTimeout> | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;

  function send(frame: unknown[]) {
    socket?.send(encode(frame));
  }

  function acknowledge() {
    if (ackTimer !== null) clearTimeout(ackTimer);
    ackTimer = null;
    unacknowledged = 0;
    if (attached) send([2, received]);
  }

  function greeted(next: string, resumed: boolean, lastId: number) {
    // The server dropped this page's state: only a fresh page matches it.
    if (label !== null && !resumed) {
      browser.reload();
      return;
    }

    label = next;
    attached = true;
    if (noticeTimer !== null) clearTimeout(noticeTimer);
    noticeTimer = null;
    browser.offline(false);
    send([1, browser.shown()]);
    for (const [id, call] of calls) {
      if (id > lastId) socket?.send(call.frame);
    }
  }

  function settle(id: number, settled: (call: Call) => void) {
    const call = calls.get(id);
    if (!call) return;
    calls.delete(id);
    settled(call);
  }

  /// What the server asks of the browser itself, which the app does not hear.
  function asked(event: string, sent: unknown): boolean {
    if (event !== "web-download" && event !== "web-open") return false;
    const { url, name } = value(sent) as { url?: unknown; name?: unknown };
    if (event === "web-download") {
      // Only this server's own downloads.
      if (typeof url === "string" && /^\/download\/[0-9a-f]+$/.test(url)) browser.download(url, String(name));
    } else {
      const link = address(url);
      if (link && LINKS.has(link.protocol)) browser.offer(link.href);
    }
    return true;
  }

  function handle(frame: unknown[], size: number) {
    const [kind, ...rest] = frame;
    if (kind === 5) {
      const [next, resumed, lastId] = rest as [string, boolean, number];
      greeted(next, resumed, lastId);
      return;
    }

    const [seq, ...parts] = rest as [number, ...unknown[]];
    if (seq <= received) return;
    received = seq;
    unacknowledged += size;
    if (unacknowledged >= ACK_BYTES) acknowledge();
    else ackTimer ??= setTimeout(acknowledge, ACK_MS);

    if (kind === 0) {
      settle(parts[0] as number, call => call.resolve(value(parts[1])));
    } else if (kind === 1) {
      settle(parts[0] as number, call => call.reject(value(parts[1])));
    } else if (kind === 2) {
      callbacks.get(parts[0] as number)?.({ message: value(parts[2]), index: parts[1] as number });
    } else if (kind === 3) {
      callbacks.get(parts[0] as number)?.({ end: true, index: parts[1] as number });
    } else if (kind === 4) {
      if (asked(parts[0] as string, parts[1])) return;
      const heard = listeners.get(parts[0] as string);
      if (!heard) return;
      const payload = value(parts[1]);
      for (const listener of [...heard]) listener({ payload });
    }
  }

  function lost(code: number) {
    socket = null;
    const wasAttached = attached;
    attached = false;
    if (code === ENDED) {
      browser.toLogin();
      return;
    }

    noticeTimer ??= setTimeout(() => browser.offline(true), NOTICE_MS);
    retryTimer ??= setTimeout(connect, RETRY_MS);
    // A browser does not say why a socket was refused: ask whether the session ended.
    if (!wasAttached) void browser.loggedIn().then(holds => { if (holds === false) browser.toLogin(); });
  }

  function connect() {
    if (retryTimer !== null) clearTimeout(retryTimer);
    retryTimer = null;
    if (socket) return;

    const opening = browser.socket();
    socket = opening;
    opening.binaryType = "arraybuffer";
    const giveUp = setTimeout(() => dropped(1006), CONNECT_MS);
    function dropped(code: number) {
      clearTimeout(giveUp);
      if (socket !== opening) return;
      opening.onclose = opening.onmessage = opening.onopen = null;
      opening.close();
      lost(code);
    }
    opening.onopen = () => send([3, label, received]);
    opening.onmessage = event => {
      clearTimeout(giveUp);
      const bytes = new Uint8Array(event.data as ArrayBuffer);
      handle(decode(bytes) as unknown[], bytes.byteLength);
    };
    opening.onclose = event => dropped(event.code);
  }

  /// Drops a connection the browser knows is dead, such as when the network goes.
  function drop() {
    const open = socket;
    if (!open) return;
    const closed = open.onclose;
    open.close();
    closed?.({ code: 1006 });
  }

  function shownChanged() {
    if (attached) send([1, browser.shown()]);
  }

  function invoke(name: string, args?: Record<string, unknown>): Promise<unknown> {
    if (name === "open_url") {
      const url = address(args?.url);
      if (!url || !LINKS.has(url.protocol)) return Promise.reject("Only web and mail links open here.");
      browser.open(url.href);
      return Promise.resolve(null);
    }

    // A picture the page holds: the browser saves it, as the desktop does to Downloads.
    if (name === "save_picture") {
      const url = String(args?.url);
      const file = String(args?.name).split(/[\\/]/).pop() || "picture";
      if (!/^(data|blob):/.test(url)) return Promise.reject("This picture cannot be saved here.");
      browser.download(url, file);
      return Promise.resolve(`Downloads/${file}`);
    }

    return new Promise((resolve, reject) => {
      const id = ++lastCall;
      const frame = encode([0, id, name, serialize(args)]);
      if (frame.byteLength > FRAME_LIMIT) {
        reject("This is too large to send.");
        return;
      }
      calls.set(id, { frame, resolve, reject });
      if (attached) socket?.send(frame);
    });
  }

  function transformCallback(callback: (call: ChannelCall) => void): number {
    const id = ++lastCallback;
    callbacks.set(id, callback);
    return id;
  }

  function unregisterCallback(id: number) {
    callbacks.delete(id);
  }

  /// Tauri's channel: hands messages over in their order.
  class Channel {
    id: number;
    onmessage: (message: unknown) => void = () => {};

    constructor() {
      const waiting = new Map<number, unknown>();
      let next = 0;
      let count: number | null = null;
      this.id = transformCallback(call => {
        if ("end" in call) count = call.index;
        else waiting.set(call.index, call.message);

        while (waiting.has(next)) {
          const message = waiting.get(next);
          waiting.delete(next);
          next++;
          this.onmessage(message);
        }
        if (next === count) unregisterCallback(this.id);
      });
    }

    toJSON() {
      return `__CHANNEL__:${this.id}`;
    }
  }

  const window_ = {
    // The UI reads the label for the kind of window: a browser tab is the main one.
    label: "center",
    async listen(event: string, handler: Listener) {
      const heard = listeners.get(event) ?? new Set<Listener>();
      listeners.set(event, heard.add(handler));
      return () => { heard.delete(handler); };
    },
    async startDragging() {},
  };

  return {
    tauri: {
      core: { invoke, Channel },
      webviewWindow: { getCurrentWebviewWindow: () => window_ },
    },
    internals: { transformCallback, unregisterCallback },
    connect,
    drop,
    shownChanged,
  };
}

/// A random id, as `crypto.randomUUID` makes it. A browser has that only over HTTPS or on
/// localhost, and `BEEP_WEB_ALLOW_HTTP` serves the app without either.
export function randomUUID(): `${string}-${string}-${string}-${string}-${string}` {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 0x0f) | 0x40;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = Array.from(bytes, byte => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

function download(url: string, name: string) {
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  document.body.append(link);
  link.click();
  link.remove();
}

const OFFERS = "web-offers";

/// A link the browser would not open by itself, for the user to click.
export function offer(url: string) {
  const tab = window.open(url, "_blank");
  if (tab) {
    tab.opener = null;
    return;
  }

  let stack = document.getElementById(OFFERS);
  if (!stack) {
    stack = document.createElement("div");
    stack.id = OFFERS;
    stack.style.cssText = "position:fixed;bottom:12px;left:50%;transform:translateX(-50%);z-index:2147483647;"
      + "display:flex;flex-direction:column;gap:6px;max-width:90vw";
    document.body.append(stack);
  }

  const line = document.createElement("div");
  line.style.cssText = "display:flex;align-items:center;gap:8px;padding:6px 8px 6px 12px;border-radius:6px;"
    + "background:var(--elev,#222);color:var(--fg,#eee);border:1px solid var(--border,#444);"
    + "font:12px/18px system-ui,sans-serif";
  const gone = () => {
    line.remove();
    if (!stack.childElementCount) stack.remove();
  };
  const link = document.createElement("a");
  link.href = url;
  link.target = "_blank";
  link.rel = "noopener noreferrer";
  link.textContent = `Open ${url}`;
  link.style.cssText = "overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:inherit";
  link.addEventListener("click", gone);
  const dismiss = document.createElement("button");
  dismiss.type = "button";
  dismiss.ariaLabel = "Dismiss";
  dismiss.textContent = "\u00d7";
  dismiss.style.cssText = "border:0;background:none;color:inherit;cursor:pointer;font:16px/16px system-ui";
  dismiss.addEventListener("click", gone);
  line.append(link, dismiss);
  stack.append(line);
}

/// The line a page without a connection shows.
function notice(): (offline: boolean) => void {
  const line = document.createElement("div");
  line.role = "status";
  line.textContent = "Reconnecting";
  line.style.cssText = "position:fixed;top:8px;left:50%;transform:translateX(-50%);z-index:2147483647;"
    + "padding:4px 12px;border-radius:6px;background:var(--elev,#222);color:var(--fg,#eee);"
    + "border:1px solid var(--border,#444);font:12px/18px system-ui,sans-serif";
  return offline => {
    if (offline) document.body.append(line);
    else line.remove();
  };
}

async function boot() {
  const bridge = createBridge({
    socket: () => new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/socket`) as unknown as Socket,
    shown: () => !document.hidden,
    open: url => { window.open(url, "_blank", "noopener"); },
    offer,
    download,
    reload: () => location.reload(),
    toLogin: () => location.assign("/login"),
    loggedIn: () => fetch("/api/login")
      .then(response => response.json() as Promise<{ loggedIn: boolean }>)
      .then(state => state.loggedIn, () => null),
    offline: notice(),
  });
  const page = window as unknown as Record<string, unknown>;
  page.__TAURI__ = bridge.tauri;
  page.__TAURI_INTERNALS__ = bridge.internals;
  page.__BEEP_PHONE__ = false;
  if (!("randomUUID" in crypto)) Object.defineProperty(crypto, "randomUUID", { value: randomUUID });
  document.addEventListener("visibilitychange", bridge.shownChanged);
  window.addEventListener("offline", bridge.drop);
  window.addEventListener("online", bridge.connect);
  bridge.connect();

  // The app reads its UI storage as its modules load.
  page.__BEEP_UI_STORAGE__ = await bridge.tauri.core.invoke("ui_storage_all");
  const app = "./center.js";
  await import(app);
}

// Tests load this module with no page.
if (typeof document !== "undefined") void boot();
