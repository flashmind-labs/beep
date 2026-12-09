// Run as `node --import ./tests/ts.mjs --test tests/*.test.ts`.
import test from "node:test";
import assert from "node:assert/strict";
import type { AgentSession } from "../src/stores/agents/agents-state.ts";
import { type AgentCommand, commandText, filePaths, filterChats, filterCommands, filterFiles, indexFiles, menuKey, picked, triggerAt } from "../src/stores/agents/mention-state.ts";

const end = (text: string) => triggerAt(text, text.length);
const keys = { shift: false, alt: false, ctrl: false, meta: false, composing: false };

test("a slash opens the commands only at the start of the message", () => {
  assert.deepEqual(end("/"), { kind: "command", start: 0, query: "" });
  assert.deepEqual(end("/rev"), { kind: "command", start: 0, query: "rev" });
  assert.deepEqual(end("/skill:plan"), { kind: "command", start: 0, query: "skill:plan" });
  assert.equal(end("/review "), null, "a space ends the name");
  assert.equal(end("fix /rev"), null, "not mid-sentence");
  assert.equal(end(" /rev"), null, "not after a space");
  assert.equal(end("/usr/bin"), null, "a path is not a command");
  assert.equal(end("/usr/"), null);
  assert.equal(end("line\n/rev"), null, "only the message's start");
});

test("the caret, not the end of the text, says what is typed", () => {
  assert.deepEqual(triggerAt("/rev and more", 4), { kind: "command", start: 0, query: "rev" });
  assert.equal(triggerAt("/rev and more", 9), null);
});

test("an at sign opens the files at the start or after whitespace", () => {
  assert.deepEqual(end("@"), { kind: "file", start: 0, query: "" });
  assert.deepEqual(end("look at @src/lo"), { kind: "file", start: 8, query: "src/lo" });
  assert.deepEqual(end("a\n@x"), { kind: "file", start: 2, query: "x" });
  assert.deepEqual(end("/review @ma"), { kind: "file", start: 8, query: "ma" });
  assert.equal(end("mail me@example"), null, "an address is not a mention");
  assert.equal(end("@src/a.ts and"), null, "the word ended");
  assert.equal(end('@"my file'), null, "a quoted mention is typed by hand");
});

const commands: AgentCommand[] = [
  { name: "compact", description: "Free up context", hint: "" },
  { name: "review", description: "Review the pending changes", hint: "[branch]" },
  { name: "skill:plan", description: "Plan the work, then review it", hint: "" },
  { name: "$imagegen", description: "Make an image", hint: "" },
  { name: "init", description: "Write a project file", hint: "" },
];

test("commands match by name first, then by description", () => {
  assert.deepEqual(filterCommands(commands, "").map(r => r.label), ["/compact", "/review", "/skill:plan", "$imagegen", "/init"]);
  // `review` starts a name; `skill:plan` only mentions it in its description.
  assert.deepEqual(filterCommands(commands, "rev").map(r => r.label), ["/review", "/skill:plan"]);
  // A name that holds the text comes before a description that does.
  assert.deepEqual(filterCommands(commands, "plan").map(r => r.label), ["/skill:plan"]);
  assert.deepEqual(filterCommands(commands, "IMAGE").map(r => r.label), ["$imagegen"], "case does not matter and a sigil is not typed");
  assert.deepEqual(filterCommands(commands, "zzz"), []);
});

test("a command row carries its description and hint, and what a pick writes", () => {
  const [row] = filterCommands(commands, "review");
  assert.deepEqual(row, { insert: "/review", label: "/review", detail: "Review the pending changes", hint: "[branch]" });
  assert.equal(commandText("$imagegen"), "$imagegen");
  assert.equal(commandText("compact"), "/compact");
});

const index = indexFiles(["README.md", "src/main.rs", "src/auth/login.rs", "web/src/login_form.ts", "docs/log.md", "src/logging.rs", "Cargo.toml"]);

test("files match by subsequence of the path, best first", () => {
  assert.deepEqual(filterFiles(index, "log").map(r => r.label), ["log.md", "logging.rs", "login.rs", "login_form.ts"]);
  assert.deepEqual(filterFiles(index, "smn").map(r => r.label), ["main.rs"], "letters in order across the path");
  assert.deepEqual(filterFiles(index, "xyz"), []);
  assert.deepEqual(filterFiles(index, "auth/log").map(r => r.label), ["login.rs"]);
});

test("files nearest the top come first when nothing is typed, and the list is capped", () => {
  assert.deepEqual(filterFiles(index, "").slice(0, 2).map(r => r.label), ["README.md", "Cargo.toml"]);
  assert.equal(filterFiles(index, "", p => p, 3).length, 3);
});

test("a file row names its folder apart and what a pick writes", () => {
  const [row] = filterFiles(index, "login.rs");
  assert.deepEqual(row, { insert: "@src/auth/login.rs", label: "login.rs", detail: "src/auth/", hint: "" });
  const [top] = filterFiles(index, "readme");
  assert.equal(top.detail, "");
  assert.equal(filterFiles(index, "main.rs", p => `/srv/other/${p}`)[0].insert, "@/srv/other/src/main.rs", "another worktree is named in full");
  assert.equal(filterFiles(indexFiles(["my notes.md"]), "notes")[0].insert, '@"my notes.md"', "a space is quoted as a mention is");
});

test("a tree's listings flatten to the files, folders and ignored entries left out", () => {
  const listings = new Map([
    ["", { entries: [{ name: "a.ts", folder: false, ignored: false }, { name: "src", folder: true, ignored: false }, { name: "target", folder: true, ignored: true }] }],
    ["src", { entries: [{ name: "b.ts", folder: false, ignored: false }, { name: "out.log", folder: false, ignored: true }] }],
    ["src/empty", { entries: null }],
  ]);
  assert.deepEqual(filePaths(listings), ["a.ts", "src/b.ts"]);
});

test("the menu's keys: arrows move round the ends, Enter and Tab pick, Esc closes", () => {
  assert.deepEqual(menuKey(3, 0, "ArrowDown", keys), { type: "move", index: 1 });
  assert.deepEqual(menuKey(3, 2, "ArrowDown", keys), { type: "move", index: 0 });
  assert.deepEqual(menuKey(3, 0, "ArrowUp", keys), { type: "move", index: 2 });
  assert.deepEqual(menuKey(3, 1, "Enter", keys), { type: "accept" });
  assert.deepEqual(menuKey(3, 1, "Tab", keys), { type: "accept" });
  assert.deepEqual(menuKey(3, 1, "Escape", keys), { type: "close" });
  assert.deepEqual(menuKey(3, 1, "a", keys), { type: "none" });
});

test("the menu leaves keys alone when it is empty, with a modifier, or while an input method composes", () => {
  assert.deepEqual(menuKey(0, 0, "Enter", keys), { type: "none" }, "Enter sends when no menu shows");

  for (const mod of ["shift", "alt", "ctrl", "meta"] as const) {
    assert.deepEqual(menuKey(3, 0, "Enter", { ...keys, [mod]: true }), { type: "none" }, mod);
  }

  assert.deepEqual(menuKey(3, 0, "Enter", { ...keys, composing: true }), { type: "none" });
  assert.deepEqual(menuKey(3, 0, "ArrowDown", { ...keys, composing: true }), { type: "none" });
});

test("a pick replaces what was typed after the trigger and leaves the rest", () => {
  const command = { insert: "/review", label: "/review", detail: "", hint: "" };
  assert.deepEqual(picked("/rev", 4, { kind: "command", start: 0, query: "rev" }, command), { text: "/review ", caret: 8 });
  const file = { insert: "@src/a.ts", label: "a.ts", detail: "src/", hint: "" };
  const text = "look at @sr please";
  assert.deepEqual(picked(text, 11, { kind: "file", start: 8, query: "sr" }, file), { text: "look at @src/a.ts please", caret: 18 }, "no second space");
  assert.deepEqual(picked("see @s", 6, { kind: "file", start: 4, query: "s" }, file), { text: "see @src/a.ts ", caret: 14 });
});

test("a hash opens the chats at the start or after whitespace", () => {
  assert.deepEqual(end("#"), { kind: "chat", start: 0, query: "" });
  assert.deepEqual(end("see #sync"), { kind: "chat", start: 4, query: "sync" });
  assert.deepEqual(end("a\n#x"), { kind: "chat", start: 2, query: "x" });
  assert.equal(end("# heading"), null, "a space ends it");
  assert.equal(end("issue#12"), null, "not mid-word");
  assert.equal(end("see #1420"), null, "an issue number is not a chat query");
  assert.equal(end("#12"), null);
  assert.deepEqual(end("#12a"), { kind: "chat", start: 0, query: "12a" });
});

const chat = (over: Partial<AgentSession>): AgentSession => ({
  machine_id: "m1", machine_name: "build-box", id: "s", agent: "claude", title: "Chat", cwd: "/srv/app", status: "idle", doing: null,
  started_at: 0, last_activity: 0, external: false, question: null, assistant: false, persona: null, ...over,
});

test("chats are matched on title, project, machine and an untitled chat's reply", () => {
  const now = 10 * 60_000;
  const rows = [
    chat({ id: "me", title: "Open one", cwd: "/srv/app" }),
    chat({ id: "a", title: "Fix sync", cwd: "/srv/other", last_activity: now - 60_000 }),
    chat({ id: "b", title: "Sync tests", cwd: "/srv/app", last_activity: now - 5 * 60_000 }),
    chat({ id: "c", title: null, reply_html: "<b>Parser</b> &amp; lexer", cwd: "/srv/lib", machine_name: "gpu-box", last_activity: now - 120_000 }),
    chat({ id: "d", title: "Sync assistant", assistant: true }),
    chat({ id: "e", title: "Sync review", reviewer: true }),
  ];
  const current = { machine_id: "m1", id: "me", cwd: "/srv/app" };
  const ask = (q: string) => filterChats(rows, current, [], q, now);

  assert.deepEqual(ask("sync").map(r => r.label), ["Sync tests", "Fix sync"], "same project first, then newest; assistants and reviewers left out");
  assert.equal(ask("").length, 3, "the open chat is never offered");
  assert.deepEqual(ask("GPU").map(r => r.label), ["Parser & lexer"], "machine, case-insensitive");
  assert.equal(ask("lexer").length, 1, "an untitled chat matches its reply text");
  assert.equal(ask("app")[0].label, "Sync tests", "project name");
  assert.equal(ask("sync")[0].detail, "app · build-box · 5 min");
  assert.equal(ask("sync")[0].insert, "[Sync tests](beep://session/b@build-box)");
});

test("a title is escaped in the link and the cap holds", () => {
  const rows = Array.from({ length: 20 }, (_, i) => chat({ id: `s${i}`, title: i ? `n${i}` : "a [b] c" }));
  const out = filterChats(rows, { machine_id: "m1", id: "x", cwd: "/srv/app" }, [], "", 0);
  assert.equal(out.length, 12);
  assert.ok(out.some(r => r.insert.startsWith("[a \\[b\\] c](")));
});

test("link text escapes backslashes and brackets, and an untitled chat is named by its reply", () => {
  const link = (title: string | null, reply_html?: string) => filterChats([chat({ id: "z", title, reply_html })], { machine_id: "m1", id: "x", cwd: "/srv/app" }, [], "", 0)[0];
  assert.equal(link("C:\\tmp\\").insert, "[C:\\\\tmp\\\\](beep://session/z@build-box)");
  assert.equal(link("a\\[b").insert, "[a\\\\\\[b](beep://session/z@build-box)");
  assert.equal(link("", "<p>Hello   there</p>").label, "Hello there", "an empty title is untitled");
  assert.equal(link(null, `<b>${"word ".repeat(30)}</b>`).label.length, 62);
  assert.equal(link(null).label, "Untitled chat");
});
