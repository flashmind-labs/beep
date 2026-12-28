// The app's notices as a browser's notifications. Every open page hears each one, and the
// service worker (sw.ts) shows it under the notice's id, so that it shows once.
import { notice } from "../parts/session/viewer-overlay.tsx";
import { invoke, listen, useBuildCapabilities } from "../ui/tauri.ts";
import { targetFrom } from "./window.ts";
import type { CenterTarget } from "../stores/project/projectwindow.ts";

const field = (value: unknown, key: string): unknown => typeof value === "object" && value !== null ? Reflect.get(value, key) : undefined;

/// Asks to show notifications, on a click, and says what the user chose.
export async function allowNotices(): Promise<NotificationPermission> {
  const chosen = await Notification.requestPermission();
  if (chosen === "granted") await worker();
  return chosen;
}

async function worker() {
  await navigator.serviceWorker.register("/sw.js");
  return navigator.serviceWorker.ready;
}

async function show(sent: unknown) {
  const id = field(sent, "id"), title = field(sent, "title"), body = field(sent, "body"), buttons = field(sent, "buttons");
  if (Notification.permission !== "granted" || typeof id !== "string" || typeof title !== "string" || typeof body !== "string") return;
  const [allow, deny] = Array.isArray(buttons) ? buttons.map(String) : [];
  // The DOM's types leave out the buttons only a service worker's notification has.
  const options: NotificationOptions & { actions: { action: string; title: string }[] } = {
    body, tag: id, icon: "/icons/256.png", data: { id, target: field(sent, "target") },
    actions: allow && deny ? [{ action: "allow", title: allow }, { action: "deny", title: deny }] : [],
  };
  await (await worker()).showNotification(title, options);
}

/// Shows the notices the server tells of, and does what a click on one asks of this page:
/// show what it is about with `open`, or answer its question.
export function followNotices(open: (target: CenterTarget) => unknown) {
  if (!useBuildCapabilities.getState().notices) return;

  navigator.serviceWorker.addEventListener("message", ({ data }) => {
    const answer = field(data, "answer"), id = field(answer, "id"), allow = field(answer, "allow");
    if (typeof id === "string" && typeof allow === "boolean") {
      void invoke("notes_answer", { id, allow }).catch((error: unknown) => notice(`Beep could not send your answer: ${error}`, { bad: true }));
      return;
    }
    const target = targetFrom(field(data, "target"));
    if (target) void open(target);
  });
  navigator.serviceWorker.startMessages();
  void listen<unknown>("web-notice", ({ payload }) => void show(payload).catch((error: unknown) => console.warn("notification:", error)));
}
