import TurndownService from "turndown";
import { gfm } from "turndown-plugin-gfm";

const markdown = new TurndownService({ headingStyle: "atx", codeBlockStyle: "fenced" });
markdown.use(gfm);

function stripControls(root: ParentNode) {
  root.querySelectorAll("button, .ditems, .dsections").forEach(control => control.remove());
}

/// The markdown of a rendered quote, without its copy buttons. Turndown reads
/// a detached copy, so the page is left as it is.
export function quotedMarkdown(quote: Element): string {
  const container = document.createElement("div");
  container.append(...[...quote.childNodes].map(node => node.cloneNode(true)));
  stripControls(container);
  fullFileRefs(container);
  return markdown.turndown(container);
}

/// Puts back the full paths that file references show shortened.
function fullFileRefs(root: ParentNode) {
  root.querySelectorAll("code.fref[data-file]").forEach(code => {
    const file = code.getAttribute("data-file");
    if (file) code.textContent = file;
  });
}

function elementOf(node: Node | null): Element | null {
  return node instanceof Element ? node : node?.parentElement ?? null;
}

function output(node: Node | null): Element | null {
  return elementOf(node)?.closest(".dcoderen.agent.md") ?? null;
}

/// The sole `<pre>` or `<code>` carrying non-empty text in `parent`, unwrapping
/// plain `<div>` wrappers (such as `.reply-body`). Dragging past the end of a
/// code block often lands at offset 0 of the next sibling, leaving an empty
/// element beside `<pre>`.
function soleCode(parent: ParentNode): Element | null {
  let sole: Element | null = null;

  for (const node of parent.childNodes) {
    if (!(node.textContent ?? "").trim()) continue;
    if (sole || !(node instanceof Element)) return null;
    sole = node;
  }

  if (!sole) return null;
  if (sole.tagName === "PRE" || sole.tagName === "CODE") return sole;
  return sole.tagName === "DIV" ? soleCode(sole) : null;
}

/// The selected text as written, with file references' full paths.
export function selectedText(range: Range): string {
  const inside = elementOf(range.commonAncestorContainer)?.closest("code.fref[data-file]");
  if (inside) return inside.getAttribute("data-file") ?? "";

  const fragment = range.cloneContents();
  stripControls(fragment);
  fullFileRefs(fragment);
  return fragment.textContent ?? "";
}

function copiedText(range: Range, fragment: DocumentFragment): string {
  const inside = elementOf(range.commonAncestorContainer)?.closest("pre, code");
  if (inside?.matches("code.fref[data-file]")) return inside.getAttribute("data-file") ?? "";
  if (inside) return fragment.textContent ?? "";

  fullFileRefs(fragment);

  const code = soleCode(fragment);
  if (code) return code.textContent ?? "";

  if (!fragment.firstElementChild) return fragment.textContent ?? "";

  const container = document.createElement("div");
  container.append(fragment);
  return markdown.turndown(container);
}

document.addEventListener("copy", event => {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || !selection.rangeCount || !event.clipboardData) return;

  const start = output(selection.anchorNode), end = output(selection.focusNode);
  if (!start || start !== end) return;

  const range = selection.getRangeAt(0);
  const fragment = range.cloneContents();
  stripControls(fragment);

  const text = copiedText(range, fragment);
  if (!text) return;

  event.clipboardData.setData("text/plain", text);
  event.preventDefault();
});
