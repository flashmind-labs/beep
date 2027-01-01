import type { AgentRow, AgentSession, AgentToolCall } from "./agents-state.ts";

export const isNativeSession = (id: string) => /^subagent:(?:(?:codex|agy):[\w-]+|(?:claude|pi|flsh):[\w-]+:[\w-]+)$/.test(id);

/// A native thread shares its parent's machine and harness, with its own id and state.
export function nativeSession(parent: AgentRow, id: string, title: string, status: string, model?: string | null): AgentSession | null {
  if (!isNativeSession(id) || !id.startsWith(`subagent:${parent.agent}:`)) return null;
  return {
    machine_id: parent.machine_id, machine_name: parent.machine_name, agent: parent.agent,
    id, title, cwd: parent.cwd, external: true, status: status === "pending" || status === "in_progress" ? "working" : "idle",
    doing: null, question: null, started_at: 0, last_activity: 0, assistant: false, persona: null,
    model: model ?? null,
    parent: {
      machine_id: parent.machine_id, id: parent.id, key: "", independent: false,
      root_machine_id: parent.parent?.root_machine_id ?? parent.machine_id, root: parent.parent?.root ?? parent.id,
    },
  };
}

/// The task prompt that started a native subagent, from its tool title's trailing
/// lines or its structured tool input. Null when there is none beyond the title.
export function nativeBrief(title: string, tool?: Pick<AgentToolCall, "input"> | null): string | null {
  const [first, ...rest] = title.split("\n");
  const fromTitle = rest.join("\n").trim();
  if (fromTitle && fromTitle !== first.trim()) return fromTitle;
  if (!tool?.input) return null;

  let parsed: unknown;
  try { parsed = JSON.parse(tool.input); } catch { return null; }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
  const obj = parsed as Record<string, unknown>;
  const nested = obj.arguments ?? obj.Arguments;
  const source = nested && typeof nested === "object" && !Array.isArray(nested) ? nested as Record<string, unknown> : obj;

  for (const key of ["Prompt", "prompt", "task", "description"]) {
    const value = source[key];
    if (typeof value === "string" && value.trim() && value.trim() !== first.trim()) return value.trim();
  }

  return null;
}

/// The node describes native threads as external sessions. Keep their ancestry
/// across streamed updates without borrowing the parent's status or usage.
export function nativeUpdate(previous: AgentRow, update: AgentRow): AgentRow {
  if (!isNativeSession(update.id) || previous.id !== update.id || previous.machine_id !== update.machine_id) return update;
  return { ...update, parent: previous.parent, title: update.title || previous.title, model: update.model ?? previous.model, status: update.status === "ended" ? "idle" : update.status };
}
