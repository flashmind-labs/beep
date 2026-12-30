// A prompt entry split as the node tags it (crates/node/src/agents/tags.rs):
// what Beep told the agent in <system-reminder> (<beep-context> before), what another session sent in
// <from-session id=".." name="..">, what a child it started came to in
// <beep-child id=".." name=".." state="finished|asking">, and the user's own
// words around them. Claude Code's own messages from another session
// (<cross-session-message from=".." from-name="..">) or one of its agents
// (<agent-message from="..">) count as another session's.

import { linkedModel, linkedSession } from "./nesting-state.ts";

export type PromptPart =
  | { kind: "user"; text: string }
  | { kind: "context"; text: string }
  | { kind: "session"; id: string; name: string; text: string }
  | { kind: "child"; id: string; name: string; state: string; text: string };

const OPEN = /<(system-reminder|beep-context|from-session|beep-child|cross-session-message|agent-message)([ >])/g;

const unescape = (s: string) => s.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");

function attribute(head: string, name: string) {
  const m = head.match(new RegExp(` ${name}="([^"]*)"`));
  return m ? unescape(m[1]) : "";
}

export function promptParts(text: string): PromptPart[] {
  const parts: PromptPart[] = [];
  const user = (s: string) => { const t = s.trim(); if (t) parts.push({ kind: "user", text: t }); };
  let rest = text;

  for (;;) {
    OPEN.lastIndex = 0;
    let m = OPEN.exec(rest);
    // Users write about <system-reminder> too: only a closed one is Beep's.
    while (m?.[1] === "system-reminder" && !rest.includes("</system-reminder>", m.index)) m = OPEN.exec(rest);
    if (!m) { user(rest); return parts; }
    user(rest.slice(0, m.index));
    const tag = m[1];
    const headEnd = rest.indexOf(">", m.index);
    if (headEnd < 0) { user(rest.slice(m.index)); return parts; }
    const head = rest.slice(m.index + 1 + tag.length, headEnd);
    const body = rest.slice(headEnd + 1);
    const close = `</${tag}>`;
    const end = body.indexOf(close);
    const inner = (end < 0 ? body : body.slice(0, end)).trim();
    rest = end < 0 ? "" : body.slice(end + close.length);
    parts.push(tag === "system-reminder" || tag === "beep-context"
      ? { kind: "context", text: inner }
      : tag === "beep-child"
        ? { kind: "child", id: attribute(head, "id"), name: attribute(head, "name"), state: attribute(head, "state"), text: inner }
        : tag === "from-session"
          ? { kind: "session", id: attribute(head, "id"), name: attribute(head, "name"), text: inner }
          : { kind: "session", id: attribute(head, "from"), name: attribute(head, "from-name"), text: inner });
  }
}

// Some imported session titles were taken from the first tagged prompt.
export function sessionMessageTitle(name: string): string {
  const title = name.trim();
  if (!/^<(from-session|beep-child|system-reminder|beep-context)([ >]|$)/.test(title)) return title;

  const part = promptParts(title)[0];
  if (part?.kind === "session" || part?.kind === "child") {
    const nested = part.name.trim();
    return nested.startsWith("<") ? "" : nested;
  }

  return "";
}

const PICTURE = /\.(?:png|jpe?g|gif|webp|heic|bmp|tiff?)$/i;

export const isPicture = (path: string) => PICTURE.test(path);

/// A prompt's Markdown HTML without its standalone file-reference
/// paragraphs, with inline `@` mentions marked as clickable chips, and the
/// standalone files they named. The stored prompt is unchanged.
export function promptAttachments(html: string): { html: string; files: string[] } {
  if (!html.includes("@") && !html.includes("beep://")) return { html, files: [] };

  const template = document.createElement("template");
  template.innerHTML = html;
  const files: string[] = [];

  for (const paragraph of template.content.querySelectorAll("p")) {
    if (paragraph.closest("pre, code, details, blockquote") || paragraph.querySelector("code, img, a")) continue;
    const text = paragraph.textContent?.trim() ?? "";
    const references = [...text.matchAll(/@(?:"([^"\n]+)"|([^\s"]+))/g)];
    if (!references.length || text.replace(/@(?:"[^"\n]+"|[^\s"]+)/g, "").trim()) continue;
    const named = references.map(match => match[1] ?? match[2]);
    if (named.some(path => !/[\\/.]/.test(path))) continue;
    files.push(...named);
    paragraph.remove();
  }

  markPromptMentions(template.content);
  return { html: template.innerHTML, files };
}

function markPromptMentions(root: DocumentFragment) {
  for (const anchor of root.querySelectorAll<HTMLAnchorElement>("a[href]")) {
    const href = anchor.getAttribute("href") ?? "";
    const model = linkedModel(href);
    if (model) {
      anchor.classList.add("dmention-ref");
      anchor.dataset.kind = "model";
      anchor.dataset.harness = model.agent;
      if (!anchor.getAttribute("title")) anchor.setAttribute("title", `${model.agent} · ${model.model}`);
    } else if (linkedSession(href)) {
      anchor.classList.add("dmention-ref");
      anchor.dataset.kind = "chat";
    }
  }

  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const textNodes: Text[] = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node instanceof Text && node.nodeValue?.includes("@") && !node.parentElement?.closest("code, pre, a, button")) {
      textNodes.push(node);
    }
  }

  for (const textNode of textNodes) {
    const text = textNode.nodeValue ?? "";
    const matches = [...text.matchAll(/(^|[\s([{"'“‘])(@(?:"([^"\n]+)"|([^\s"<>()[\]]+)))/g)];
    if (!matches.length) continue;
    const fragment = document.createDocumentFragment();
    let at = 0, changed = false;

    for (const match of matches) {
      const lead = match[1], quoted = match[3], bare = match[4];
      const trimmedBare = bare ? bare.replace(/[.,;:!?]+$/, "") : "";
      const path = quoted ?? trimmedBare;
      if (!path || !/[\\/.]/.test(path)) continue;
      const tokenStart = match.index + lead.length;
      const tokenLen = quoted !== undefined ? 3 + quoted.length : 1 + trimmedBare.length;
      if (tokenStart > at) fragment.append(text.slice(at, tokenStart));
      const anchor = document.createElement("a");
      anchor.className = "dmention-ref";
      anchor.dataset.kind = "file";
      anchor.setAttribute("href", encodeURI(path));
      anchor.setAttribute("title", path);
      anchor.textContent = text.slice(tokenStart, tokenStart + tokenLen);
      fragment.append(anchor);
      at = tokenStart + tokenLen;
      changed = true;
    }

    if (!changed) continue;
    if (at < text.length) fragment.append(text.slice(at));
    textNode.replaceWith(fragment);
  }
}

/// Only pair pictures with file references when every picture has a path.
/// Otherwise keep the files visible instead of guessing which one to open.
export function attachmentPictures(files: string[], count: number): string[] {
  const pictures = files.filter(isPicture);
  return pictures.length === count ? pictures : [];
}
