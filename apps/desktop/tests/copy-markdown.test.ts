import { test } from "node:test";
import { strict as assert } from "node:assert";
import { JSDOM } from "jsdom";

const dom = new JSDOM('<div class="dcoderen agent md"><p>Hello <strong>world</strong></p><table><thead><tr><th>Name</th><th>Value</th></tr></thead><tbody><tr><td>One</td><td>Two</td></tr></tbody></table></div><p>Outside</p>');
Object.assign(globalThis, { document: dom.window.document, window: dom.window, Element: dom.window.Element });
await import("../src/stores/agents/copy-markdown.ts");

function copyRange(range: Range): { copied: string; prevented: boolean } {
  const selection = window.getSelection()!;
  selection.removeAllRanges();
  selection.addRange(range);
  let copied = "";
  const event = new dom.window.Event("copy", { cancelable: true });
  Object.defineProperty(event, "clipboardData", { value: { setData: (_type: string, value: string) => { copied = value; } } });
  document.dispatchEvent(event);
  return { copied, prevented: event.defaultPrevented };
}

test("copies selected output as Markdown", () => {
  const row = document.querySelector(".agent")!;
  const range = document.createRange();
  range.setStart(row.querySelector("p")!.firstChild!, 0);
  range.setEnd(row.querySelector("td:last-child")!.firstChild!, 3);
  const { copied, prevented } = copyRange(range);
  assert.match(copied, /Hello \*\*world\*\*/);
  assert.match(copied, /\| Name\s*\| Value\s*\|/);
  assert.match(copied, /\| One\s*\| Two\s*\|/);
  assert.equal(prevented, true);
});

test("copying inside a code block keeps text, backslashes and newlines verbatim", () => {
  const row = document.createElement("div");
  row.className = "dcoderen agent md";
  const lines = [
    "cd /path/to/work",
    "ansible 'tag_role_web:tag_role_api' -b -m raw \\",
    '  -a "apt-get update -qq && apt-get install -y python3-apt"',
    "ansible-playbook site.yaml",
  ].join("\n");
  row.innerHTML = `<div class="reply-body"><p>Run this:</p><pre class="dcode"><button class="dcopy">Copy</button><code>${lines}</code></pre><p>Done.</p></div>`;
  document.body.append(row);

  const code = row.querySelector("code")!.firstChild!;
  const start = lines.indexOf("ansible '");
  const end = lines.indexOf("\nansible-playbook");
  const range = document.createRange();
  range.setStart(code, start);
  range.setEnd(code, end);

  const { copied, prevented } = copyRange(range);
  assert.equal(
    copied,
    "ansible 'tag_role_web:tag_role_api' -b -m raw \\\n  -a \"apt-get update -qq && apt-get install -y python3-apt\"",
  );
  assert.equal(prevented, true);
  row.remove();
});

test("copying a code block strips its copy button and tolerates trailing empty siblings", () => {
  const row = document.createElement("div");
  row.className = "dcoderen agent md";
  row.innerHTML = '<div class="reply-body"><pre class="dcode"><button class="dcopy">Copy</button><code><span>foo_bar</span> \\\n  --flag</code></pre><p>Next</p></div>';
  document.body.append(row);

  // Selection spans the copy button and highlighted code inside <pre>.
  const preRange = document.createRange();
  preRange.setStart(row.querySelector("pre")!, 0);
  preRange.setEnd(row.querySelector("code")!.lastChild!, row.querySelector("code")!.lastChild!.textContent!.length);
  assert.equal(copyRange(preRange).copied, "foo_bar \\\n  --flag");

  // Dragging past the end of <pre> into offset 0 of the following <p>.
  const overRange = document.createRange();
  overRange.setStart(row.querySelector("code")!.firstChild!.firstChild!, 0);
  overRange.setEnd(row.querySelector("p")!.firstChild!, 0);
  assert.equal(copyRange(overRange).copied, "foo_bar \\\n  --flag");

  row.remove();
});

test("copying inline code or plain prose text does not escape Markdown characters", () => {
  const row = document.createElement("div");
  row.className = "dcoderen agent md";
  row.innerHTML = '<p>Check foo_bar and <code>tag_role_web</code> next.</p>';
  document.body.append(row);

  // Plain prose slice with underscores.
  const proseRange = document.createRange();
  const proseText = row.querySelector("p")!.firstChild!;
  proseRange.setStart(proseText, 6);
  proseRange.setEnd(proseText, 13);
  assert.equal(copyRange(proseRange).copied, "foo_bar");

  // Selection inside inline <code>.
  const codeText = row.querySelector("code")!.firstChild!;
  const innerRange = document.createRange();
  innerRange.setStart(codeText, 0);
  innerRange.setEnd(codeText, codeText.textContent!.length);
  assert.equal(copyRange(innerRange).copied, "tag_role_web");

  // Selection wrapping inline <code> from its parent <p>.
  const wrapRange = document.createRange();
  wrapRange.selectNode(row.querySelector("code")!);
  assert.equal(copyRange(wrapRange).copied, "tag_role_web");

  row.remove();
});

test("copying prose together with a code block keeps fenced Markdown", () => {
  const row = document.createElement("div");
  row.className = "dcoderen agent md";
  row.innerHTML = '<p>Run <code>raw</code>:</p><pre class="dcode"><button class="dcopy">Copy</button><code>echo foo_bar \\</code></pre>';
  document.body.append(row);

  const range = document.createRange();
  range.setStart(row.querySelector("p")!.firstChild!, 0);
  range.setEnd(row.querySelector("pre code")!.firstChild!, row.querySelector("pre code")!.firstChild!.textContent!.length);
  const { copied } = copyRange(range);
  assert.equal(copied, "Run `raw`:\n\n```\necho foo_bar \\\n```");

  row.remove();
});


test("quote copying preserves paragraphs, links and nested content without controls", async () => {
  const { quotedMarkdown } = await import("../src/stores/agents/copy-markdown.ts");
  const quote = document.createElement("blockquote");
  quote.innerHTML = '<button>Copied</button><p>First <code>command</code>.</p><p><a href="https://example.com">Details</a></p><blockquote><button>Copy</button><p>Nested quote</p></blockquote><pre><button>Copy</button><code>echo hello</code></pre>';
  const text = quotedMarkdown(quote);
  assert.match(text, /First `command`\.\n\n/);
  assert.match(text, /\[Details\]\(https:\/\/example.com\)/);
  assert.match(text, /> Nested quote/);
  assert.match(text, /echo hello/);
  assert.doesNotMatch(text, /Copied|Copy/);
});

test("copying a shortened file reference keeps its full path", () => {
  const row = document.createElement("div");
  row.className = "dcoderen agent md";
  row.innerHTML = '<div class="reply-body"><p>See <code class="fref" data-file="src/features/mod.rs:12">mod.rs:12</code> first.</p><p>Then run it.</p></div>';
  document.body.append(row);

  const range = document.createRange();
  range.setStart(row.querySelector("p")!.firstChild!, 0);
  range.setEnd(row.querySelector("p + p")!.firstChild!, 4);
  assert.match(copyRange(range).copied, /`src\/features\/mod\.rs:12`/);

  const inside = document.createRange();
  inside.setStart(row.querySelector("code")!.firstChild!, 0);
  inside.setEnd(row.querySelector("code")!.firstChild!, 3);
  assert.equal(copyRange(inside).copied, "src/features/mod.rs:12");
  row.remove();
});
