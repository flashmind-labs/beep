import test from "node:test";
import assert from "node:assert/strict";
import { cachedCommandHtml } from "../src/stores/agents/command-state.ts";

test("the command is colored and everything is escaped", () => {
  const html = cachedCommandHtml("echo \"<b>hi</b>\" # <script>\npython3 - <<'PY'\nif x:\n    print('<img onerror=1>')\nPY");
  assert.ok(html.includes('<span class="s">&quot;&lt;b&gt;hi&lt;/b&gt;&quot;</span>'));
  assert.ok(html.includes('<span class="c"># &lt;script&gt;</span>'));
  assert.ok(html.includes('<span class="k">if</span>'));
  assert.ok(!/<(b|script|img)[ >]/.test(html));
  assert.equal(cachedCommandHtml("echo done"), "echo done");
});
