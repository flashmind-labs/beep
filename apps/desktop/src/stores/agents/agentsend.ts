// One-shot sends to a session: a steer and an answer to its question.
import { invoke } from "../../ui/tauri.ts";
import { type OpenAgent, type Steer, AGENT_SEND_WAIT_MS, where } from "./agents-state.ts";
import type { Extras } from "./agentqueue.ts";
import { type SendError, sendError } from "./reconnect-state.ts";

/// What the open session showed before a message, so a check after a
/// dropped send counts only what came after it.
export type Seen = { entries: number; queued: string[] };

/// Sends `reply` to question `id` of `o`: null when the node took it, else what it refused with.
export async function replyToQuestion(o: OpenAgent, id: number, reply: string): Promise<{ error: unknown } | null> {
  try {
    await invoke("center_answer_agent", { ...where(o), question: id, reply });
    return null;
  } catch (error) {
    return { error };
  }
}

/// One `agent_steer` call: null when the node took it, else why not.
export async function sendOnce(o: OpenAgent, steer: Steer, seen: Seen | null, extras: Extras = {}): Promise<SendError | null> {
  try {
    await invoke<string[]>("agent_steer", { ...where(o), steer: "prompt" in steer || "steer" in steer || "configure" in steer || "mode" in steer || "stop_task" in steer || "drop_steers" in steer ? steer : Object.keys(steer)[0], seen, ...(extras.attach ? { attach: extras.attach } : {}), ...(extras.resume ? { resume: extras.resume } : {}) }, AGENT_SEND_WAIT_MS);
    return null;
  } catch (e) {
    return sendError(e);
  }
}
