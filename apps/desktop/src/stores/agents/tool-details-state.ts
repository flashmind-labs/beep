// A command's actual input and output, separate from its display label.
import type { AgentToolCall } from "./agents-state.ts";

function json(text: string | null | undefined): unknown {
  try { return text == null ? null : JSON.parse(text); } catch { return null; }
}

function rawInput(call: AgentToolCall | null | undefined): Record<string, unknown> | null {
  if (call?.input_truncated) return null;
  const value = json(call?.input);
  return value != null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
}

/// Unwraps Codex (`arguments` with `tool`) and Antigravity's `call_mcp_tool`
/// (`Arguments` with `ToolName`) to the tool's own argument object.
function input(call: AgentToolCall | null | undefined): Record<string, unknown> | null {
  const raw = rawInput(call);
  if (!raw) return null;
  const nested = typeof raw.tool === "string" ? raw.arguments : typeof raw.ToolName === "string" ? raw.Arguments : null;
  return nested != null && typeof nested === "object" && !Array.isArray(nested) ? nested as Record<string, unknown> : raw;
}

/// A call's named string argument, such as a command's `description`.
export function argText(call: AgentToolCall | null | undefined, name: string): string | null {
  const value = input(call)?.[name];
  return typeof value === "string" && value.trim() ? value : null;
}

/// Whether the harness started a command in the background.
export const runsInBackground = (call: AgentToolCall | null | undefined) => input(call)?.run_in_background === true;

export function commandText(call: AgentToolCall | null | undefined): string | null {
  const args = input(call);
  const command = args?.command ?? args?.cmd;
  if (typeof command === "string") return command;
  if (Array.isArray(command) && command.length && command.every(arg => typeof arg === "string")) return JSON.stringify(command, null, 2);
  return null;
}

/// A known shell tool, or a call whose reported arguments carry a command.
export function isCommandCall(call: AgentToolCall | null | undefined) {
  if (!call) return false;
  return call.name ? ["bash", "shell", "exec", "exec_command", "shell_command", "terminal", "execute"].includes(call.name.toLowerCase()) : commandText(call) != null;
}

export function resultText(call: AgentToolCall | null | undefined) {
  if (!call?.result) return "";
  if (call.result_truncated) return call.result;
  const value = json(call.result);
  if (typeof value === "string") return value;

  // Claude's transcript stores tool output as text content blocks.
  if (Array.isArray(value) && value.every(item => item?.type === "text" && typeof item.text === "string")) {
    return value.map(item => item.text).join("\n");
  }

  return value == null ? call.result : JSON.stringify(value, null, 2);
}

const BEEP_PREFIX = /^mcp(?:__beep__|_beep_)/;
/// The Beep tools whose `id` names an agent; the others take a job or routine id, or none.
const AGENT_ID_TOOLS = new Set(["agent_status", "send_to_agent", "stop_agent"]);
const BEEP_TOOLS = new Set(["ToolSearch", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet", "harness_info", "list_agents", "agent_status", "read_session_transcript", "list_machines", "list_projects", "beep_status", "beep_logs", "send_to_agent", "stop_agent", "remote_run", "sync_project", "send_files"]);

function wrappedBeepTool(raw: Record<string, unknown> | null): string | null {
  if (!raw) return null;
  if (raw.server === "beep" && typeof raw.tool === "string" && raw.tool.trim()) return raw.tool.trim();
  if (raw.ServerName === "beep" && typeof raw.ToolName === "string" && raw.ToolName.trim()) return raw.ToolName.trim();
  return null;
}

/// A call to one of Beep's tools, by name (`mcp__beep__*`, `mcp_beep_*`, bare) or wrapped
/// (`call_mcp_tool` / Codex MCP): the tool, the agent session it names and the machine.
export function beepToolCall(call: AgentToolCall | null | undefined) {
  const name = call?.name ?? "";
  const wrapped = wrappedBeepTool(rawInput(call));
  const tool = wrapped ?? name.replace(BEEP_PREFIX, "");
  if (!tool || (!wrapped && !BEEP_PREFIX.test(name) && !BEEP_TOOLS.has(tool))) return null;
  const id = tool === "read_session_transcript" ? argText(call, "session") : AGENT_ID_TOOLS.has(tool) ? argText(call, "id") : null;
  return { tool, id, machine: argText(call, "machine") ?? "" };
}
