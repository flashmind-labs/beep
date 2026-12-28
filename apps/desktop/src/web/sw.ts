// The service worker of `beep-web`: it shows nothing and caches nothing by itself. The pages
// show notifications through it (notices.ts), and it says what a click on one asks.

export {};

/// An open page of this server, as the worker sees it.
interface Client {
  url: string;
  focused: boolean;
  visibilityState: DocumentVisibilityState;
  focus(): Promise<unknown>;
  postMessage(message: unknown): void;
}

declare const clients: {
  matchAll(options: { type: "window"; includeUncontrolled: true }): Promise<readonly Client[]>;
  openWindow(url: string): Promise<unknown>;
};

interface Click extends Event {
  action: string;
  notification: Notification;
  waitUntil(done: Promise<unknown>): void;
}

/// Whether the tab was opened on one project alone: it cannot show what is elsewhere.
function alone({ url }: Client) {
  try {
    const value: unknown = JSON.parse(decodeURIComponent(new URL(url).hash.slice("#open=".length)));
    return typeof value === "object" && value !== null && !!Reflect.get(value, "alone");
  } catch {
    return false;
  }
}

const isClick = (event: Event): event is Click => "notification" in event && "action" in event && "waitUntil" in event;

async function clicked(action: string, data: unknown) {
  const field = (value: unknown, key: string): unknown => typeof value === "object" && value !== null ? Reflect.get(value, key) : undefined;
  const id = field(data, "id"), target = field(data, "target"), link = field(target, "link");

  // A pull request or an issue: its own page on its git host.
  if (typeof link === "string") {
    if (/^https?:\/\//i.test(link)) await clients.openWindow(link);
    return;
  }

  // The app's pages only: not the login's, and not a page an agent made.
  const pages = (await clients.matchAll({ type: "window", includeUncontrolled: true })).filter(page => new URL(page.url).pathname === "/");
  const answer = typeof id === "string" && (action === "allow" || action === "deny") ? { id, allow: action === "allow" } : null;
  // Any page can answer or come to the front; to show something, one that shows the whole app.
  const able = answer || !target ? pages : pages.filter(page => !alone(page));
  const page = able.find(page => page.focused) ?? able.find(page => page.visibilityState === "visible") ?? able[0];

  if (page) {
    page.postMessage(answer ? { answer } : { target });
    // An answer needs no page in front. The browser may refuse to bring one there.
    if (!answer) await page.focus().catch((error: unknown) => console.warn("focus:", error));
    return;
  }

  // With no page open a button only opens the session: an address never answers anything.
  await clients.openWindow(target ? `/#open=${encodeURIComponent(JSON.stringify({ target }))}` : "/");
}

addEventListener("notificationclick", event => {
  if (!isClick(event)) return;
  event.notification.close();
  event.waitUntil(clicked(event.action, event.notification.data));
});
