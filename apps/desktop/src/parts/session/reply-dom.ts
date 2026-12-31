import { motionAllowed } from "../../ui/motion.ts";
import type { ChatBody } from "../../ui/turn.ts";
import { clampItemPick, parseItemTitle, type ItemPick, type ReplyItemTitle } from "../../stores/agents/reply-items-state.ts";

// Sections (`#` / `##`) and item groups (`###`) of a rendered agent reply,
// read directly from `.reply-body` children so they follow streaming updates.

/// Attribute marking blocks hidden because another Read mode page or `###` item is active.
export const OFF_PAGE = "data-off-page";
/// Attribute marking each `<h3>` that starts an inline dropdown item.
export const ITEM_HEAD = "data-item-head";
/// Attribute on `.dbody` when Read mode displays one reply on its own.
export const READING = "data-reading";

/// Fewest `#` or `##` headings that give a reply a section rail and Read mode pages.
const FEWEST = 4;
/// Fewest `###` headings that turn a reply into an inline item switcher.
const FEWEST_ITEMS = 2;
/// Room, in pixels, left above a heading scrolled to.
export const LEAD = 12;
/// Custom event dispatched on `.reply-body` to step forward or back one section or item.
export const STEP = "reply-step";
/// Custom event dispatched on `.reply-body` to reveal a specific `###` item index.
export const SHOW_ITEM = "reply-show-item";

export const bodyOf = (element: Element | null): ChatBody | null => element?.closest<ChatBody>(".dbody") ?? null;

/// The `.dcoderen.agent` box around `.reply-body` (`.reply-body` itself uses `display: contents`).
export const replyCardOf = (element: Element | null): HTMLElement | null => element?.closest<HTMLElement>(".dcoderen.agent") ?? null;

/// The `#` or `##` headings starting sections of `text`, when `text` has at least four.
export function headings(text: HTMLElement): Element[] {
  const blocks = [...text.children];
  return ["H1", "H2"].map(level => blocks.filter(block => block.tagName === level)).find(found => found.length >= FEWEST) ?? [];
}

export const titlesOf = (text: HTMLElement): string[] => headings(text).map(heading => heading.textContent?.trim() ?? "");

/// The `###` headings forming an inline item switcher: two or more, when `text` has no `#` or `##`.
export function itemHeadings(text: HTMLElement): Element[] {
  const blocks = [...text.children];
  if (blocks.some(block => block.tagName === "H1" || block.tagName === "H2")) return [];

  const found = blocks.filter(block => block.tagName === "H3");
  return found.length >= FEWEST_ITEMS ? found : [];
}

export const itemTitlesOf = (text: HTMLElement): ReplyItemTitle[] =>
  itemHeadings(text).map(heading => parseItemTitle(heading.textContent ?? ""));

/// The section index each direct child `block` of `text` belongs to. Intro blocks belong to section 0.
export function sectionOf(text: HTMLElement, block: Element): number {
  return Math.max(0, headings(text).findLastIndex(heading => heading === block || !!(heading.compareDocumentPosition(block) & Node.DOCUMENT_POSITION_FOLLOWING)));
}

/// Which item `0..k-1` direct child `block` belongs to, or null for intro, `.ditems`, or trailing blocks after `---`.
export function itemOf(text: HTMLElement, block: Element): number | null {
  const starts = itemHeadings(text);
  if (!starts.length || block.classList.contains("ditems")) return null;

  const startSet = new Set(starts), lastStart = starts[starts.length - 1];
  let item = -1, pastLast = false;

  for (const child of text.children) {
    if (child.classList.contains("ditems")) continue;

    if (startSet.has(child)) {
      item++;
      pastLast = child === lastStart;
    } else if (pastLast && child.tagName === "HR") {
      item = -1;
      pastLast = false;
    }

    if (child === block) return item >= 0 ? item : null;
  }

  return null;
}

/// Marks blocks of `text` that are not on `page`; clears marks when `page` is null.
export function showPage(text: HTMLElement, page: number | null) {
  if (itemHeadings(text).length > 0) return;

  const starts = new Set(headings(text));
  let section = -1;

  for (const block of text.children) {
    if (starts.has(block)) section++;
    block.toggleAttribute(OFF_PAGE, page !== null && starts.size > 0 && Math.max(0, section) !== page);
  }
}

/// Marks blocks of an itemized reply for `pick`, keeping intro blocks and trailing blocks after `---` visible.
export function showItem(text: HTMLElement, pick: ItemPick) {
  const starts = itemHeadings(text);

  if (!starts.length) {
    text.removeAttribute("data-items");
    const clearOffPage = headings(text).length === 0;
    for (const block of text.children) {
      block.removeAttribute(ITEM_HEAD);
      if (clearOffPage) block.removeAttribute(OFF_PAGE);
    }
    return;
  }

  const chosen = clampItemPick(pick, starts.length);
  text.setAttribute("data-items", chosen.kind);

  const startSet = new Set(starts), lastStart = starts[starts.length - 1];
  let item = -1, pastLast = false;

  for (const block of text.children) {
    if (block.classList.contains("ditems")) continue;

    const isStart = startSet.has(block);
    if (isStart) {
      item++;
      pastLast = block === lastStart;
    } else if (pastLast && block.tagName === "HR") {
      item = -1;
      pastLast = false;
    }

    block.toggleAttribute(ITEM_HEAD, isStart);

    if (item < 0) {
      block.removeAttribute(OFF_PAGE);
      continue;
    }

    const interItemRule = !isStart && !pastLast && block.tagName === "HR";
    const hidden = chosen.kind === "one" && (item !== chosen.index || interItemRule);
    block.toggleAttribute(OFF_PAGE, hidden);
  }
}

/// Reveals the `###` item containing `node`, when `node` lies inside one.
export function revealItemOf(node: Node) {
  const element = node instanceof Element ? node : node.parentElement;
  const text = element?.closest<HTMLElement>(".reply-body");
  if (!text) return;

  const block = [...text.children].find(child => child.contains(node));
  const index = block ? itemOf(text, block) : null;
  if (index !== null) text.dispatchEvent(new CustomEvent<number>(SHOW_ITEM, { detail: index }));
}

/// Scrolls `element` to the top of its `.dbody`, releasing follow-end.
export function scrollToTop(element: Element, smooth: boolean) {
  const body = bodyOf(element);
  if (!body) return;

  body.stuck = false;
  const top = body.scrollTop + element.getBoundingClientRect().top - body.getBoundingClientRect().top - barHeight(element) - LEAD;
  body.scrollTo({ top, behavior: smooth && motionAllowed() ? "smooth" : "instant" });
}

/// Height taken by `.dsections` when stacked above the reply in a narrow pane.
function barHeight(element: Element) {
  const card = replyCardOf(element), list = card?.querySelector(".dsections");
  if (!card || !list || getComputedStyle(card).display === "grid") return 0;
  return list.getBoundingClientRect().height;
}
