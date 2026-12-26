import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const read = (path: string) => readFileSync(join(root, path), "utf8");

/** `invoke` and the functions of the page that hand it the name they are given. */
const CALLS = /\b(?:invoke|runInvoke|saveFile|read|view)\b/g;

/** Where the first argument of each call in `CALLS`, with or without a type, starts, and
 * whether the call is `invoke` itself, whose every name is a command's. */
function* calls(source: string): Generator<{ at: number; direct: boolean }> {
  for (const found of source.matchAll(CALLS)) {
    let at = found.index + found[0].length;

    if (source[at] === "<") {
      let depth = 0;

      for (; at < source.length; at++) {
        if (source[at] === "<") depth++;
        else if (source[at] === ">" && source[at - 1] !== "=" && --depth === 0) break;
      }

      at++;
    }

    if (source[at] === "(") yield { at: at + 1, direct: found[0] === "invoke" };
  }
}

/** The command names the page passes as literals, a choice of two included. */
function invoked(): Map<string, string> {
  const names = new Map<string, string>();
  const files = readdirSync(join(root, "src"), { recursive: true, encoding: "utf8" })
    .filter(file => /\.tsx?$/.test(file));

  for (const file of files) {
    const source = read(join("src", file));

    for (const { at, direct } of calls(source)) {
      const argument = source.slice(at, at + 200).match(/^\s*(?:[^"(),?]+\?\s*)?"([\w]+)"(?:\s*:\s*"([\w]+)")?/);

      for (const name of argument?.slice(1) ?? []) {
        // `read` and `view` take other names too: a command's has an underscore there.
        if (name && (direct || name.includes("_"))) names.set(name, file);
      }
    }
  }

  return names;
}

/** The names `commands!` and Tauri's handler list answer. */
function answered(): Set<string> {
  const block = (path: string, open: string, close: string) => {
    const source = read(path);
    const start = source.indexOf(open);
    assert.ok(start >= 0, `${open} in ${path}`);

    return source.slice(start + open.length, source.indexOf(close, start));
  };
  const shared = block("../../crates/app/src/commands.rs", "\ncommands! {", "\n}");
  const tauri = block("src-tauri/src/lib.rs", "generate_handler![", "]))");
  const names = [...shared.matchAll(/^\s*[\w:]*?(\w+)\(/gm), ...tauri.matchAll(/^\s*(?:\w+::)+(\w+),/gm)];

  return new Set(names.map(found => found[1]!));
}

test("every command the page invokes is answered", () => {
  const known = answered();
  const names = invoked();
  assert.ok(names.size > 300, `only ${names.size} names were read`);

  const lost = [...names].filter(([name]) => !known.has(name)).map(([name, file]) => `${name} (${file})`);
  assert.deepEqual(lost, []);
});
