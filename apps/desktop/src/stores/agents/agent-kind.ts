import { base } from "../../ui/format.ts";

// How each coding agent is named and tinted, and a folder named by its last part.
export interface AgentKind {
  ini: string;
  name: string;
  cls: string;
}
export const AGENT_KINDS: Record<string, AgentKind> = {
  claude: { ini: "CC", name: "Claude Code", cls: "claude" },
  codex: { ini: "CX", name: "Codex", cls: "codex" },
  agy: { ini: "AG", name: "Antigravity", cls: "agy" },
  pi: { ini: "PI", name: "pi", cls: "pi" },
  omp: { ini: "OM", name: "omp", cls: "omp" },
  grok: { ini: "GK", name: "Grok", cls: "grok" },
  flsh: { ini: "FL", name: "flsh", cls: "flsh" },
  opencode: { ini: "OC", name: "OpenCode", cls: "opencode" },
};

// Older nodes and saved project lists can still offer Hermes.
export const selectableAgent = (agent: string) => agent !== "hermes";

export const agentKind = (a: string): AgentKind => AGENT_KINDS[a] ?? { ini: String(a || "?").slice(0, 2).toUpperCase(), name: a || "Agent", cls: "" };
export const folderName = (p: string) => base(p) || p || "";
