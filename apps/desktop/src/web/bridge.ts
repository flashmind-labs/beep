// Tauri's global API over `/socket`, for the pages a browser opens from `beep-web`. Only
// web.html loads it: it connects, seeds the UI storage, then loads the app.
// The frames are in crates/web/src/socket/frame.rs.
import { decode, encode } from "@msgpack/msgpack";
import { tabHash, windowCommands } from "./window.ts";
import { canonical, hold, plan, recover, take, type Kept, type StoreName } from "./kept.ts";

const RETRY_MS = 5_000;
const CONNECT_MS = 10_000;
/// How long the page may be without a connection before it says so.
const NOTICE_MS = 2_000;
const ACK_MS = 200;
const ACK_BYTES = 1024 * 1024;
/// A shown page that heard nothing for this long asks whether the connection lives.
const IDLE_MS = 45_000;
/// How long it waits for the answer, doubled after each silence: a large frame on a slow
/// link holds the answer back.
const ANSWER_MS = 5_000;
const ANSWER_MOST_MS = 60_000;

/// The server refuses a larger frame.
export const FRAME_LIMIT = 64 * 1024 * 1024;
/// The close code of a connection whose login session ended.
export const ENDED = 4001;
/// The close code of a connection for which the session has no room.
const FULL = 4002;
/// Schemes a link may have to open a tab.
const LINKS = new Set(["http:", "https:", "mailto:"]);

/// The parts of `WebSocket` the bridge uses.
export interface Socket {
  binaryType: string;
  onopen: (() => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onclose: ((event: { code: number }) => void) | null;
  /// The bytes not yet on the network.
  bufferedAmount: number;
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
  /// Says that the session holds too many pages.
  full(): void;
  /// Holds `kept` for the page after the reload.
  keep(kept: Kept): void;
  /// What the tab's address says after `#`.
  hash(): string;
  /// Whether the browser lets a page put a picture on the clipboard.
  pictures(): boolean;
  /// Puts a PNG, as base64, on the clipboard.
  copyPicture(png: string): Promise<void>;
  /// Whether the page has a window of its own, as the installed app does.
  ownWindow(): boolean;
  /// Whether the browser can show notifications.
  notices(): boolean;
}

interface Call {
  name: string;
  args: string;
  made: number;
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

function number(sent: unknown): number {
  if (typeof sent !== "number") throw new Error("The server sent no number where one belongs.");
  return sent;
}

function text(sent: unknown): string {
  if (typeof sent !== "string") throw new Error("The server sent no text where one belongs.");
  return sent;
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
  /// What the server held in each store when the page last knew, and which stores it read
  /// whole: a key absent from one of those holds nothing.
  const stores: Record<StoreName, { values: Map<string, string>; whole: boolean }> = {
    ui_storage: { values: new Map(), whole: false },
    view_memory: { values: new Map(), whole: false },
  };
  let socket: Socket | null = null;
  let label: string | null = null;
  /// Whether the server has greeted this connection: only then are calls sent.
  let attached = false;
  let received = 0;
  let unacknowledged = 0;
  let lastCall = 0;
  let lastCallback = 0;
  /// Set once the page is reloading.
  let leaving = false;
  let patience = ANSWER_MS;
  /// The pieces of a frame still coming.
  let pieces: Uint8Array[] = [];
  let idleTimer: ReturnType<typeof setTimeout> | null = null;
  let answerTimer: ReturnType<typeof setTimeout> | null = null;
  let ackTimer: ReturnType<typeof setTimeout> | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;

  function send(frame: unknown[]) {
    socket?.send(encode(frame));
  }

  function known(store: StoreName, key: string): string | null | undefined {
    const { values, whole } = stores[store];
    return values.get(key) ?? (whole ? null : undefined);
  }

  /// Notes what a key of a store holds on the server, null for nothing.
  function note(store: StoreName, key: unknown, held: unknown) {
    if (typeof key !== "string") return;
    if (held === null || held === undefined) stores[store].values.delete(key);
    else stores[store].values.set(key, store === "ui_storage" && typeof held === "string" ? held : canonical(held));
  }

  /// Follows what the answered call `name` said or changed of the stores.
  function follow(name: string, args: string, answer: unknown) {
    const store: StoreName = name.startsWith("view_memory") ? "view_memory" : "ui_storage";
    if (name === `${store}_all` && typeof answer === "object" && answer) {
      stores[store] = { values: new Map(), whole: true };
      for (const [key, held] of Object.entries(answer)) note(store, key, held);
      return;
    }
    if (name !== "ui_storage_set" && name !== "ui_storage_remove" && name !== "view_memory_set") return;
    const given: unknown = JSON.parse(args);
    if (typeof given !== "object" || !given || !("key" in given)) return;
    note(store, given.key, "value" in given ? given.value : null);
  }

  function acknowledge() {
    if (ackTimer !== null) clearTimeout(ackTimer);
    ackTimer = null;
    unacknowledged = 0;
    if (attached) send([2, received]);
  }

  function still() {
    if (idleTimer !== null) clearTimeout(idleTimer);
    if (answerTimer !== null) clearTimeout(answerTimer);
    idleTimer = answerTimer = null;
  }

  /// Asks whether the connection lives, and gives it up when nothing comes back.
  function check() {
    if (!attached || answerTimer !== null) return;
    send([4]);
    const waiting = socket?.bufferedAmount ?? 0;
    answerTimer = setTimeout(() => {
      answerTimer = null;
      // Bytes still leave, so the connection lives and the answer waits behind them.
      if (socket && socket.bufferedAmount < waiting) return check();
      patience = Math.min(patience * 2, ANSWER_MOST_MS);
      drop();
      connect();
    }, patience);
  }

  /// Something came: the connection lives, and is asked again after a quiet while.
  function heard() {
    still();
    if (browser.shown()) idleTimer = setTimeout(check, IDLE_MS);
  }

  function keep() {
    // Keeping may fail, as with a full store: the page reloads all the same.
    try {
      browser.keep(plan(calls.values(), known));
    } catch (error) {
      console.warn("keeping what was not answered:", error);
    }
  }

  function greeted(next: string, resumed: boolean, lastId: number) {
    // The server dropped this page's state: only a fresh page matches it.
    if (label !== null && !resumed) {
      leaving = true;
      keep();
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

  function settle(id: number, sent: unknown, succeeded: boolean) {
    const call = calls.get(id);
    if (!call) return;
    calls.delete(id);
    try {
      const answer = value(sent);
      if (succeeded) follow(call.name, call.args, answer);
      if (succeeded) call.resolve(answer);
      else call.reject(answer);
    } catch {
      call.reject("The answer could not be read.");
    }
  }

  /// What the server asks of the browser itself, which the app does not hear.
  function asked(event: string, sent: unknown): boolean {
    if (event !== "web-download" && event !== "web-open") return false;
    const what = value(sent);
    if (typeof what !== "object" || what === null) return true;
    const url = "url" in what ? what.url : null, name = "name" in what ? what.name : null;
    if (event === "web-download") {
      // Only this server's own downloads.
      if (typeof url === "string" && /^\/download\/[0-9a-f]+$/.test(url)) browser.download(url, String(name));
    } else {
      const link = address(url);
      if (link && LINKS.has(link.protocol)) browser.offer(link.href);
    }
    return true;
  }

  function handle(frame: unknown, size: number) {
    if (!Array.isArray(frame) || leaving) return;
    const [kind, ...rest]: unknown[] = frame;
    heard();
    if (kind === 6) {
      patience = ANSWER_MS;
      return;
    }
    if (kind === 5) {
      const [next, resumed, lastId] = rest;
      greeted(text(next), resumed === true, number(lastId));
      return;
    }

    const [first] = rest;
    const seq = number(first);
    if (seq <= received) return;
    received = seq;
    patience = ANSWER_MS;
    unacknowledged += size;
    if (unacknowledged >= ACK_BYTES) acknowledge();
    else ackTimer ??= setTimeout(acknowledge, ACK_MS);

    if (kind !== 7) {
      deliver(kind, rest.slice(1));
      return;
    }
    const [, last, part] = rest;
    if (!(part instanceof Uint8Array)) return;
    pieces.push(part.slice());
    if (last !== true) return;
    const whole = new Uint8Array(pieces.reduce((length, piece) => length + piece.length, 0));
    let at = 0;
    for (const piece of pieces) {
      whole.set(piece, at);
      at += piece.length;
    }
    pieces = [];
    const inner: unknown = decode(whole);
    // Its own place in the sequence is the pieces'.
    if (Array.isArray(inner)) deliver(inner[0], inner.slice(2));
  }

  /// Acts on a frame of kind `kind`, `parts` what follows its place in the sequence.
  function deliver(kind: unknown, parts: unknown[]) {
    if (kind === 0 || kind === 1) {
      settle(number(parts[0]), parts[1], kind === 0);
    } else if (kind === 2) {
      callbacks.get(number(parts[0]))?.({ message: value(parts[2]), index: number(parts[1]) });
    } else if (kind === 3) {
      callbacks.get(number(parts[0]))?.({ end: true, index: number(parts[1]) });
    } else if (kind === 4) {
      const event = text(parts[0]);
      if (asked(event, parts[1])) return;
      const payload = value(parts[1]);
      if ((event === "ui-storage-changed" || event === "view-memory-changed") && typeof payload === "object" && payload && "key" in payload && "value" in payload) {
        note(event === "ui-storage-changed" ? "ui_storage" : "view_memory", payload.key, payload.value);
      }
      tell(event, payload);
    }
  }

  function lost(code: number) {
    socket = null;
    const wasAttached = attached;
    attached = false;
    still();
    // The server ends what needs this connection, such as a dictation.
    if (wasAttached) tell("web-lost", null);
    if (code === ENDED) {
      browser.toLogin();
      return;
    }

    retryTimer ??= setTimeout(connect, RETRY_MS);
    if (code === FULL) {
      browser.full();
      return;
    }
    noticeTimer ??= setTimeout(() => browser.offline(true), NOTICE_MS);
    // A browser does not say why a socket was refused: ask whether the session ended.
    if (!wasAttached) void browser.loggedIn().then(holds => { if (holds === false) browser.toLogin(); });
  }

  function connect() {
    if (retryTimer !== null) clearTimeout(retryTimer);
    retryTimer = null;
    if (socket || leaving) return;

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
      if (!(event.data instanceof ArrayBuffer)) return;
      const bytes = new Uint8Array(event.data);
      handle(decode(bytes), bytes.byteLength);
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

  /// The network is back.
  function online() {
    if (attached) check();
    else connect();
  }

  function shownChanged() {
    if (!attached) return;
    send([1, browser.shown()]);
    // A page that slept may hold a connection that is long gone.
    if (browser.shown()) check();
    else still();
  }

  /// Says that the page unloads. One the browser keeps to come back to says nothing.
  function pageHidden(event: { persisted: boolean }) {
    if (!event.persisted && attached) send([5]);
  }

  const inTab = windowCommands(browser.hash(), browser.open);

  /// Hands `payload` to what listens to `event` in this page.
  function tell(event: string, payload: unknown) {
    for (const listener of [...listeners.get(event) ?? []]) listener({ payload });
  }

  /// Whether the voice panel is open: the page draws it itself, in place of the voice window.
  let voiceOpen = false;
  let leases = 0;

  function voiceWindow(name: string): Promise<unknown> | undefined {
    switch (name) {
      case "voice_orb_shown": return Promise.resolve(voiceOpen);
      case "voice_orb_open":
      case "voice_orb_close":
        voiceOpen = name === "voice_orb_open";
        tell("voice-orb", voiceOpen);
        return Promise.resolve(null);
      // The panel takes its own height.
      case "voice_orb_fit": return Promise.resolve(null);
      // A browser pauses no other app's sound while the microphone is on.
      case "dictation_mic_enter": return Promise.resolve(`mic-${++leases}`);
      case "dictation_mic_leave": return Promise.resolve(true);
      case "dictation_mic_status": return Promise.resolve(null);
      default: return undefined;
    }
  }

  function invoke(name: string, args?: Record<string, unknown>): Promise<unknown> {
    const tabbed = inTab(name, args) ?? voiceWindow(name);
    if (tabbed) return tabbed;
    if (name === "copy_diagram_image") return browser.copyPicture(String(args?.png)).then(() => null);
    // The server says what it can do; the browser adds what it can.
    if (name === "build_capabilities") {
      return call(name, args).then(can => typeof can === "object" && can
        ? { ...can, image_clipboard: browser.pictures(), own_window: browser.ownWindow(), notices: browser.notices() }
        : can);
    }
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

    return call(name, args);
  }

  /// Asks the server.
  function call(name: string, args?: Record<string, unknown>): Promise<unknown> {
    return new Promise((resolve, reject) => {
      const id = ++lastCall;
      const json = serialize(args);
      const frame = encode([0, id, name, json]);
      if (frame.byteLength > FRAME_LIMIT) {
        reject("This is too large to send.");
        return;
      }
      calls.set(id, { name, args: json, made: Date.now(), frame, resolve, reject });
      // Made as the page reloads: it waits with the others.
      if (leaving) keep();
      else if (attached) socket?.send(frame);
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
    online,
    shownChanged,
    pageHidden,
  };
}

/// A random id, as `crypto.randomUUID` makes it. A browser has that only over HTTPS or on
/// localhost, and `BEEP_WEB_ALLOW_HTTP` serves the app without either.
function randomUUID(): `${string}-${string}-${string}-${string}-${string}` {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  const marked = bytes.map((byte, at) => at === 6 ? (byte & 0x0f) | 0x40 : at === 8 ? (byte & 0x3f) | 0x80 : byte);
  const hex = Array.from(marked, byte => byte.toString(16).padStart(2, "0")).join("");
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
/// The blocked links that keep a line each; older ones are only counted.
const OFFERED = 3;

/// A link the browser would not open by itself, for the user to click.
function offer(url: string) {
  // Empty at first, so that the link's page never has this one as its opener.
  const tab = window.open("about:blank", "_blank");
  if (tab) {
    tab.opener = null;
    tab.location.href = url;
    return;
  }

  let stack = document.getElementById(OFFERS);
  if (!stack) {
    stack = document.createElement("div");
    stack.id = OFFERS;
    stack.style.cssText = "position:fixed;bottom:12px;left:50%;transform:translateX(-50%);z-index:2147483647;"
      + "display:flex;flex-direction:column;gap:6px;max-width:90vw";
    const dropped = document.createElement("div");
    dropped.hidden = true;
    dropped.dataset.count = "0";
    dropped.style.cssText = "text-align:center;font:12px/18px system-ui,sans-serif;color:var(--fg,#eee);"
      + "background:var(--elev,#222);border-radius:6px";
    stack.append(dropped);
    document.body.append(stack);
  }

  const line = document.createElement("div");
  line.style.cssText = "display:flex;align-items:center;gap:8px;padding:6px 8px 6px 12px;border-radius:6px;"
    + "background:var(--elev,#222);color:var(--fg,#eee);border:1px solid var(--border,#444);"
    + "font:12px/18px system-ui,sans-serif";
  const gone = () => {
    line.remove();
    // With no line left there is only the count.
    if (stack.childElementCount === 1) stack.remove();
  };
  const link = document.createElement("a");
  link.href = url;
  link.target = "_blank";
  link.rel = "noopener noreferrer";
  // An address of the app itself says nothing to a person.
  link.textContent = url.startsWith("/") ? "Open in a new tab" : `Open ${url}`;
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

  const dropped = stack.querySelector<HTMLElement>("[data-count]");
  if (!dropped || stack.childElementCount <= OFFERED + 1) return;
  dropped.nextElementSibling?.remove();
  const count = Number(dropped.dataset.count) + 1;
  dropped.dataset.count = String(count);
  dropped.textContent = count === 1 ? "1 more link was blocked." : `${count} more links were blocked.`;
  dropped.hidden = false;
}

const PANEL = "position:fixed;left:50%;transform:translateX(-50%);z-index:2147483647;"
  + "padding:4px 12px;border-radius:6px;background:var(--elev,#222);color:var(--fg,#eee);"
  + "border:1px solid var(--border,#444);font:12px/18px system-ui,sans-serif";

/// The line at the top of a page without a connection; null takes it away.
function notice(): (words: string | null) => void {
  const line = document.createElement("div");
  line.role = "status";
  line.style.cssText = `${PANEL};top:8px`;
  return words => {
    if (words === null) return line.remove();
    line.textContent = words;
    document.body.append(line);
  };
}

/// Where the lines that wait to be dismissed stack, one above the other.
const said = () => document.getElementById("beep-web-said") ?? document.body.appendChild(Object.assign(document.createElement("div"), {
  id: "beep-web-said",
  style: "position:fixed;bottom:16px;left:50%;transform:translateX(-50%);z-index:2147483647;display:grid;gap:8px;max-height:80vh;overflow:auto",
}));

/// A line that stays until dismissed, with the texts a person can copy.
function say(words: string, texts: string[]) {
  const panel = document.createElement("div");
  panel.role = "alert";
  panel.style.cssText = `${PANEL};position:static;transform:none;width:min(480px,calc(100vw - 32px));box-sizing:border-box;display:grid;gap:6px;padding:12px`;
  panel.append(words);
  for (const value of texts) {
    const box = document.createElement("textarea");
    box.readOnly = true;
    box.value = value;
    box.rows = 3;
    box.style.cssText = "width:100%;box-sizing:border-box;background:var(--surface,#111);color:inherit;font:inherit";
    panel.append(box);
  }
  const dismiss = document.createElement("button");
  dismiss.type = "button";
  dismiss.textContent = "Dismiss";
  dismiss.style.cssText = "justify-self:end";
  dismiss.onclick = () => panel.remove();
  panel.append(dismiss);
  said().append(panel);
}

/// The browser's `WebSocket` as the bridge takes it.
function webSocket(): Socket {
  const real = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/socket`);
  const socket: Socket = {
    set binaryType(type: string) { if (type === "arraybuffer") real.binaryType = type; },
    get binaryType() { return real.binaryType; },
    get bufferedAmount() { return real.bufferedAmount; },
    onopen: null,
    onmessage: null,
    onclose: null,
    send: frame => real.send(frame),
    close: () => real.close(),
  };
  real.onopen = () => socket.onopen?.();
  real.onmessage = event => socket.onmessage?.({ data: event.data });
  real.onclose = event => socket.onclose?.({ code: event.code });
  return socket;
}

async function boot() {
  const line = notice();
  const bridge = createBridge({
    socket: webSocket,
    shown: () => !document.hidden,
    // Outside a click the browser blocks the tab, which `noopener` would hide: offer it.
    open: url => { if (navigator.userActivation?.isActive === false) offer(url); else window.open(url, "_blank", "noopener"); },
    offer,
    download,
    reload: () => location.reload(),
    toLogin: () => location.assign("/login"),
    loggedIn: () => fetch("/api/login")
      .then(async response => {
        if (!response.ok) return null;
        const state: unknown = await response.json();
        return typeof state === "object" && state !== null && "loggedIn" in state && typeof state.loggedIn === "boolean" ? state.loggedIn : null;
      })
      .catch(() => null),
    offline: offline => line(offline ? "Reconnecting" : null),
    full: () => line("Beep is open in too many tabs. Close one."),
    keep: hold,
    hash: tabHash,
    pictures: () => window.isSecureContext && typeof ClipboardItem === "function" && !!navigator.clipboard?.write,
    ownWindow: () => matchMedia("(display-mode: standalone)").matches,
    notices: () => window.isSecureContext && "Notification" in window && "serviceWorker" in navigator,
    copyPicture: png => {
      const bytes = Uint8Array.from(atob(png), c => c.charCodeAt(0));
      return navigator.clipboard.write([new ClipboardItem({ "image/png": new Blob([bytes], { type: "image/png" }) })]);
    },
  });
  Object.assign(window, { __TAURI__: bridge.tauri, __TAURI_INTERNALS__: bridge.internals, __BEEP_PHONE__: false });
  // Android's keyboard must shrink the page, so the composer stays above it. Other browsers
  // do not know the key, and WebKit logs an error for it.
  if (/Android/.test(navigator.userAgent)) {
    const viewport = document.querySelector<HTMLMetaElement>('meta[name="viewport"]');
    if (viewport) viewport.content += ", interactive-widget=resizes-content";
  }
  if (!("randomUUID" in crypto)) Object.defineProperty(crypto, "randomUUID", { value: randomUUID });
  document.addEventListener("visibilitychange", bridge.shownChanged);
  window.addEventListener("offline", bridge.drop);
  window.addEventListener("online", bridge.online);
  window.addEventListener("pagehide", bridge.pageHidden);
  bridge.connect();

  const kept = take();
  // Nothing of it may keep the app from opening.
  if (kept) await recover(kept, bridge.tauri.core.invoke, say).catch((error: unknown) => console.warn("recovering:", error));

  // The app reads its UI storage and what it can do as its modules load.
  const [storage, capabilities] = await Promise.all([bridge.tauri.core.invoke("ui_storage_all"), bridge.tauri.core.invoke("build_capabilities")]);
  Object.assign(window, { __BEEP_UI_STORAGE__: storage, __BEEP_CAPABILITIES__: capabilities });
  const app = "./center.js";
  await import(app);
}

// Tests load this module with no page.
if (typeof document !== "undefined") void boot();
