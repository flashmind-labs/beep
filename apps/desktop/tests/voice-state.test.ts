import test from "node:test";
import assert from "node:assert/strict";
import { hideStyleTags, parseVoiceUpdate, resetsResponse, voiceReduce, VOICE_IDLE, type VoiceUpdate, type VoiceView } from "../src/stores/voice/voice-state.ts";

const connecting: VoiceView = { ...VOICE_IDLE, phase: { kind: "connecting" } };
const step = (view: VoiceView, ...updates: VoiceUpdate[]) => updates.reduce(voiceReduce, view);

test("ready listens, audio speaks, turn_done listens again", () => {
  const listening = step(connecting, { kind: "ready" });
  assert.equal(listening.phase.kind, "listening");
  const speaking = step(listening, { kind: "agent_audio", pcmBase64: "AA==" });
  assert.equal(speaking.phase.kind, "speaking");
  assert.equal(step(speaking, { kind: "turn_done" }).phase.kind, "listening");
});

test("direct tools set thinking phase with the tool name", () => {
  const listening = step(connecting, { kind: "ready" });
  assert.deepEqual(step(listening, { kind: "tool_call", callId: "2", name: "list_sessions", arguments: {} }).phase, { kind: "thinking", tool: "list_sessions" });
});

test("missing_key and error set their phases and survive closed", () => {
  const missing = step(connecting, { kind: "missing_key", provider: "openai" }, { kind: "closed" });
  assert.deepEqual(missing.phase, { kind: "missing_key", provider: "openai" });
  const failed = step(connecting, { kind: "error", message: "boom" }, { kind: "closed" });
  assert.deepEqual(failed.phase, { kind: "error", message: "boom" });
  assert.equal(step(step(connecting, { kind: "ready" }), { kind: "closed" }).phase.kind, "idle");
});

test("lines keep the last two and join deltas into the final text", () => {
  const view = step(connecting,
    { kind: "user_text", text: "hel", done: false },
    { kind: "user_text", text: "lo", done: false },
    { kind: "user_text", text: "hello", done: true });
  assert.deepEqual(view.lines, [{ id: 0, role: "user", text: "hello", done: true }]);

  const more = step(view,
    { kind: "agent_text", text: "hi", done: true },
    { kind: "user_text", text: "next", done: true });
  assert.deepEqual(more.lines.map(line => line.text), ["hi", "next"]);
});

test("a user transcript ending after the agent line began joins its own open line", () => {
  const view = step(connecting,
    { kind: "user_text", text: "hel", done: false },
    { kind: "agent_text", text: "Sure", done: false },
    { kind: "user_text", text: "hello", done: true });
  assert.deepEqual(view.lines.map(line => [line.role, line.text, line.done]), [["user", "hello", true], ["agent", "Sure", false]]);
});

test("user speech while speaking returns to listening", () => {
  const speaking = step(connecting, { kind: "ready" }, { kind: "agent_audio", pcmBase64: "AA==" });
  assert.equal(step(speaking, { kind: "user_speech_started" }).phase.kind, "listening");
});

test("parseVoiceUpdate validates", () => {
  assert.deepEqual(parseVoiceUpdate({ kind: "agent_audio", pcmBase64: "AA==" }), { kind: "agent_audio", pcmBase64: "AA==" });
  assert.deepEqual(parseVoiceUpdate({ kind: "missing_key", provider: "gemini" }), { kind: "missing_key", provider: "gemini" });
  assert.equal(parseVoiceUpdate({ kind: "missing_key", provider: "x" }), null);
  assert.equal(parseVoiceUpdate({ kind: "user_text", text: 1, done: true }), null);
  assert.equal(parseVoiceUpdate("ready"), null);
});

test("a late user transcript while speaking does not start a new exchange", () => {
  const speaking = { kind: "speaking" } as const;
  const listening = { kind: "listening" } as const;
  assert.equal(resetsResponse(speaking, { kind: "user_text", text: "hi", done: true }), false);
  assert.equal(resetsResponse(listening, { kind: "user_text", text: "hi", done: true }), true);
  assert.equal(resetsResponse(speaking, { kind: "user_speech_started" }), true);
  assert.equal(resetsResponse(speaking, { kind: "tool_call", callId: "1", name: "x", arguments: {} }), true);
  assert.equal(resetsResponse(speaking, { kind: "agent_audio", pcmBase64: "AA==" }), false);
});

test("agent lines drop expressive tags, user lines keep them", () => {
  assert.equal(hideStyleTags("[happy] Hey there!"), "Hey there!");
  assert.equal(hideStyleTags("Ok. [laughs] Sure [whispers] now"), "Ok. Sure now");
  assert.equal(hideStyleTags("use a[0] index and [1] item"), "use a[0] index and [1] item");
  assert.equal(hideStyleTags("[happy][excited] hi"), "hi");
  assert.equal(hideStyleTags("Ok.[laughs] Sure"), "Ok. Sure");
  assert.equal(hideStyleTags("Ok.[laughs]"), "Ok.");
  assert.equal(hideStyleTags("see [docs](http://x) and [A] or [x]"), "see [docs](http://x) and [A] or [x]");
  const agent = step(connecting, { kind: "agent_text", text: "[hap", done: false }, { kind: "agent_text", text: "py] Hey", done: false });
  assert.equal(agent.lines[0]?.text, "Hey");
  const user = step(connecting, { kind: "user_text", text: "[happy] hi", done: true });
  assert.equal(user.lines[0]?.text, "[happy] hi");
});
