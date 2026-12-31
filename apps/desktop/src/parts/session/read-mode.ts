import { createStore } from "zustand";
import type { ChatBody } from "../../ui/turn.ts";
import { bodyOf, headings, READING, replyCardOf, revealItemOf, scrollToTop, sectionOf, showPage, titlesOf } from "./reply-dom.ts";

// Read mode shows one long reply on its own, one section per page. The reply
// stays mounted inside `.dcoderlog`; surrounding turns and rows hide via CSS.

export const READ_MODE_LEFT = "beep-read-mode-left";

/// The reply currently open in Read mode.
export interface OpenReply {
  body: ChatBody;
  text: HTMLElement;
  turnKey: string | null;
  rowId: string | null;
  prompt: string;
  titles: readonly string[];
  page: number;
  atEnd: boolean;
  running: boolean;
}

/// `1` pulls toward the next prompt, `-1` toward the previous one.
export type PullWay = 1 | -1;

/// An active scroll-past-edge gesture toward an adjacent prompt.
export interface Pull {
  way: PullWay;
  to: string;
  done: number;
}

export const readMode = createStore<{ open: OpenReply | null; pull: Pull | null }>(() => ({ open: null, pull: null }));

const MAX_REMEMBERED_PAGES = 64;
const leftOnElement = new WeakMap<HTMLElement, number>();
const leftOnKey = new Map<string, number>();

function memoryKey(turnKey: string | null, rowId: string | null): string | null {
  return turnKey && rowId ? `${turnKey}:${rowId}` : null;
}

function rememberPage(text: HTMLElement, turnKey: string | null, rowId: string | null, page: number) {
  leftOnElement.set(text, page);
  const key = memoryKey(turnKey, rowId);
  if (!key) return;
  leftOnKey.delete(key);
  leftOnKey.set(key, page);
  while (leftOnKey.size > MAX_REMEMBERED_PAGES) {
    const oldest = leftOnKey.keys().next().value;
    if (oldest === undefined) break;
    leftOnKey.delete(oldest);
  }
}

export function rememberedPageOf(text: HTMLElement): number {
  const byEl = leftOnElement.get(text);
  if (byEl !== undefined) return byEl;
  const turnKey = text.closest<HTMLElement>(".agturn")?.dataset.findKey ?? null;
  const rowId = replyCardOf(text)?.dataset.row ?? null;
  const key = memoryKey(turnKey, rowId);
  return (key ? leftOnKey.get(key) : undefined) ?? 0;
}

export const isReading = (body: ChatBody): boolean => readMode.getState().open?.body === body;

/// Active page index of `text`, or null when Read mode does not show `text`.
export function pageOf(text: HTMLElement | null): number | null {
  const { open } = readMode.getState();
  return open && open.text === text ? open.page : null;
}

export function promptOfTurn(turn: Element | null): string {
  const said = turn?.querySelector(".dcoderen.user .said")?.textContent?.trim();
  if (said) return said;
  const file = turn?.querySelector(".dcoderen.user .attachment-file")?.textContent?.trim();
  return file || "Reply";
}

/// Opens sectioned reply `text` in Read mode at `page`.
export function openReply(
  text: HTMLElement,
  page: number,
  from: "start" | "end" = "start",
  running = false,
  promptOverride?: string,
) {
  const body = bodyOf(text), card = replyCardOf(text), titles = titlesOf(text);
  if (!body || !card || !titles.length) return;

  leaveReadMode();
  const turn = text.closest<HTMLElement>(".agturn");
  const turnKey = turn?.dataset.findKey ?? null;
  const rowId = card.dataset.row ?? null;
  const prompt = promptOverride || promptOfTurn(turn);

  body.setAttribute(READING, "");
  card.setAttribute("data-open", "");
  readMode.setState({ open: { body, text, turnKey, rowId, prompt, titles, page, atEnd: from === "end", running }, pull: null });
  turnPage(page, from);
}

/// Turns to `page` of the currently open Read mode reply.
export function turnPage(page: number, from: "start" | "end" = "start") {
  const { open } = readMode.getState();
  if (!open || page < 0 || page >= open.titles.length) return;

  const { body, text, turnKey, rowId } = open;
  const atEnd = from === "end";
  rememberPage(text, turnKey, rowId, page);
  readMode.setState({ open: { ...open, page, atEnd }, pull: null });
  drawPage();

  body.stuck = false;
  body.scrollTop = atEnd ? body.scrollHeight : 0;
}

export function clearReadEndPin() {
  const { open } = readMode.getState();
  if (open?.atEnd) readMode.setState({ open: { ...open, atEnd: false } });
}

function drawPage() {
  const { open } = readMode.getState();
  if (!open) return;
  showPage(open.text, open.page);
  open.body.toggleAttribute("data-last-page", open.page === open.titles.length - 1);
}

/// Syncs Read mode when a streaming reply updates its headings or running state.
export function replyChanged(text: HTMLElement, titles: readonly string[], running: boolean) {
  const { open } = readMode.getState();
  if (open?.text !== text) return;
  if (!titles.length) {
    leaveReadMode();
    return;
  }
  const nextPage = Math.min(open.page, titles.length - 1);
  if (nextPage === open.page && open.running === running && open.titles.length === titles.length && open.titles.every((t, i) => t === titles[i])) {
    return;
  }
  readMode.setState({ open: { ...open, titles, running, page: nextPage } });
  drawPage();
}

function clearReadModeDom(open: OpenReply) {
  const { body, text } = open;
  readMode.setState({ open: null, pull: null });
  for (const mark of [READING, "data-last-page", "data-pull"]) body.removeAttribute(mark);
  replyCardOf(text)?.removeAttribute("data-open");
  showPage(text, null);
}

/// Restores the full conversation DOM without scrolling.
export function leaveReadMode(): boolean {
  const { open } = readMode.getState();
  if (!open) return false;

  clearReadModeDom(open);
  open.body.dispatchEvent(new Event(READ_MODE_LEFT));
  return true;
}

/// Exits Read mode and scrolls the conversation to the section heading that was open.
export function closeReadMode(): boolean {
  const { open } = readMode.getState();
  if (!open) return false;

  const { body, text, page } = open;
  clearReadModeDom(open);
  const target = page > 0 ? headings(text)[page] ?? replyCardOf(text) ?? text : replyCardOf(text) ?? text;
  scrollToTop(target, false);
  body.dispatchEvent(new Event(READ_MODE_LEFT));
  return true;
}

/// Leaves Read mode ahead of virtualized turn measurement when Find jumps outside the open reply.
export function leaveReadModeOutside(turnKey: string, rowKey: string) {
  const { open } = readMode.getState();
  if (!open) return;
  if (open.turnKey === turnKey && open.rowId !== null && rowKey === `reply:${open.rowId}`) return;
  leaveReadMode();
}

/// Reveals `node` inside any `###` item switcher or Read mode page.
export function showPlaceOf(node: Node) {
  revealItemOf(node);
  const { open } = readMode.getState();
  if (!open || !open.body.contains(node)) return;
  if (!open.text.contains(node)) {
    leaveReadMode();
    return;
  }

  const block = [...open.text.children].find(child => child.contains(node));
  if (block) turnPage(sectionOf(open.text, block));
}
