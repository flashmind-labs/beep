// Coding agent installation and setup state for a machine: pure functions so
// they can be tested without Tauri. setup-runner.ts runs the installs and
// setup-view.tsx renders both the Add a machine sheet and Machine detail.
import type { MachineEnv } from "../../parts/machines/machine-state.ts";
import { bareVersion } from "./machines-state.ts";
import { adapterOf, type AdapterInstall } from "./adapters-state.ts";

/// Coding agents Beep can install remotely on a machine, in display order.
export type SetupAgent = "claude" | "codex" | "agy" | "opencode" | "pi" | "omp" | "grok" | "flsh";
export const SETUP_AGENTS: readonly SetupAgent[] = ["claude", "codex", "agy", "opencode", "pi", "omp", "grok", "flsh"];
export const DEFAULT_SUGGESTED: readonly SetupAgent[] = ["claude", "codex"];

const NEEDS_NODE: ReadonlySet<SetupAgent> = new Set(["codex", "opencode", "pi"]);
const REMOTE_SIGN_IN: ReadonlySet<SetupAgent> = new Set(["claude", "codex", "opencode", "agy", "grok"]);

/// Whether installing `agent` requires Node.js / npm on the machine.
export const needsNode = (agent: SetupAgent) => NEEDS_NODE.has(agent);

/// Whether Beep can drive `agent`'s sign-in remotely over `sign-in/1`.
export const supportsRemoteSignIn = (agent: SetupAgent) => REMOTE_SIGN_IN.has(agent);

/// Saved mesh-wide tokens Beep already sends to every machine.
export interface SharedAgentTokens {
  claude: boolean;
  codex: boolean;
}
export const NO_SHARED_TOKENS: SharedAgentTokens = { claude: false, codex: false };

/// The subset of a machine the setup state reads.
export interface SetupMachine {
  id: string;
  name: string;
  online: boolean;
  can_host?: boolean;
  env?: Pick<MachineEnv, "os" | "tools" | "logins"> | null;
  adapters?: AdapterInstall[];
}

/// Active work on one coding agent.
export type AgentWork =
  | { kind: "idle" }
  | { kind: "installing_node" }
  | { kind: "installing" }
  | { kind: "signing_in" }
  | { kind: "failed"; reason: string };

/// Active work on Git setup.
export type GitWork =
  | { kind: "idle" }
  | { kind: "installing" }
  | { kind: "dialog" }
  | { kind: "failed"; reason: string };

export interface MachineSetupState {
  env: Pick<MachineEnv, "os" | "tools" | "logins"> | null;
  adapters: readonly AdapterInstall[];
  shared: SharedAgentTokens;
  /// Agents installed this session before the next probe reports them.
  installed: ReadonlySet<SetupAgent>;
  /// Node.js installed this session before the next probe reports it.
  nodeInstalled: boolean;
  /// Git installed this session before the next probe reports it.
  gitInstalled: boolean;
  work: Readonly<Record<SetupAgent, AgentWork>>;
  gitWork: GitWork;
  runningAll: boolean;
}

/// Derived status of one coding agent row.
export type SetupRow =
  | { kind: "installing_node" }
  | { kind: "installing" }
  | { kind: "configuring" }
  | { kind: "signing_in" }
  | { kind: "beep_token"; version: string | null; label: string }
  | { kind: "signed_in"; version: string | null; account: string | null }
  | { kind: "signed_out"; version: string | null }
  | { kind: "installed"; version: string | null }
  | { kind: "missing"; needsNode: boolean }
  | { kind: "adapter_failed"; reason: string }
  | { kind: "failed"; reason: string };

/// Derived status of the Git prerequisite row.
export type GitRow =
  | { kind: "installed"; version: string | null }
  | { kind: "missing"; canAutoInstall: boolean }
  | { kind: "installing" }
  | { kind: "dialog" }
  | { kind: "failed"; reason: string };

export const idleAgentWork = (): Record<SetupAgent, AgentWork> => ({
  claude: { kind: "idle" },
  codex: { kind: "idle" },
  agy: { kind: "idle" },
  opencode: { kind: "idle" },
  pi: { kind: "idle" },
  omp: { kind: "idle" },
  grok: { kind: "idle" },
  flsh: { kind: "idle" },
});

export function initialSetupState(
  machine: Pick<SetupMachine, "env" | "adapters">,
  shared: SharedAgentTokens = NO_SHARED_TOKENS,
): MachineSetupState {
  return {
    env: machine.env ?? null,
    adapters: machine.adapters ?? [],
    shared,
    installed: new Set(),
    nodeInstalled: false,
    gitInstalled: false,
    work: idleAgentWork(),
    gitWork: { kind: "idle" },
    runningAll: false,
  };
}

/// Coding agents installed on other hosting machines, in canonical order.
/// Falls back to Claude Code and Codex when no other machine reports any.
export function suggestedAgents(
  machineId: string,
  machines: readonly SetupMachine[],
): { agents: SetupAgent[]; fromOthers: boolean } {
  const seen = new Set<string>();

  for (const m of machines) {
    if (m.id === machineId || m.can_host === false || !m.env) continue;
    for (const tool of m.env.tools) seen.add(tool.name);
  }

  const picked = SETUP_AGENTS.filter(agent => seen.has(agent));
  return picked.length ? { agents: picked, fromOthers: true } : { agents: [...DEFAULT_SUGGESTED], fromOthers: false };
}

/// Suggested agents first, followed by the remaining supported agents.
export function orderedAgents(suggested: readonly SetupAgent[]): SetupAgent[] {
  const picked = new Set(suggested);
  return [...suggested, ...SETUP_AGENTS.filter(agent => !picked.has(agent))];
}

export function hasNode(state: MachineSetupState): boolean {
  return state.nodeInstalled || !!state.env?.tools.some(t => t.name === "node");
}

export function hasGit(state: MachineSetupState): boolean {
  return state.gitInstalled || !state.env || state.env.tools.some(t => t.name === "git");
}

export function gitRow(state: MachineSetupState): GitRow {
  const tool = state.env?.tools.find(t => t.name === "git");
  const version = tool ? bareVersion("git", tool.version) : null;

  if (state.gitWork.kind === "dialog" && (tool || state.gitInstalled)) return { kind: "installed", version };
  if (state.gitWork.kind !== "idle") return state.gitWork;
  if (tool || state.gitInstalled) return { kind: "installed", version };

  const os = state.env?.os;
  return { kind: "missing", canAutoInstall: os === "macos" || os === "windows" };
}

export function agentRow(state: MachineSetupState, agent: SetupAgent): SetupRow {
  const work = state.work[agent];
  if (work.kind !== "idle") return work;

  const tool = state.env?.tools.find(t => t.name === agent);
  const found = !!tool || state.installed.has(agent);
  if (!found) return { kind: "missing", needsNode: needsNode(agent) && !hasNode(state) };

  const version = tool ? bareVersion(agent, tool.version) : null;
  const adapter = adapterOf(state.adapters as AdapterInstall[], agent);
  if (adapter) {
    if (adapter.failed !== null) return { kind: "adapter_failed", reason: adapter.failed };
    return { kind: "configuring" };
  }

  if (agent === "claude" && state.shared.claude) return { kind: "beep_token", version, label: "Beep token" };
  if (agent === "codex" && state.shared.codex) return { kind: "beep_token", version, label: "Beep API key" };

  const login = state.env?.logins.find(l => l.tool === agent && l.signed_in);
  if (login) return { kind: "signed_in", version, account: login.account };

  if (supportsRemoteSignIn(agent)) return { kind: "signed_out", version };
  return { kind: "installed", version };
}

/// Agents in `list` that still need installing, configuring, or signing in.
export function pendingAgents(state: MachineSetupState, list: readonly SetupAgent[]): SetupAgent[] {
  return list.filter(agent => {
    const r = agentRow(state, agent);
    return r.kind === "missing" || r.kind === "signed_out" || r.kind === "failed" || r.kind === "adapter_failed";
  });
}

/// Whether any agent in `list` is actively installing, configuring, or signing in.
export function busyAgents(state: MachineSetupState, list: readonly SetupAgent[]): boolean {
  if (state.runningAll || state.gitWork.kind === "installing") return true;
  return list.some(agent => {
    const kind = agentRow(state, agent).kind;
    return kind === "installing_node" || kind === "installing" || kind === "signing_in";
  });
}

/// Whether every agent in `list` (and Git, if reported) is ready.
export function readyForAgents(state: MachineSetupState, list: readonly SetupAgent[]): boolean {
  if (!state.env) return false;
  if (!hasGit(state) && gitRow(state).kind !== "installed") return false;
  return pendingAgents(state, list).length === 0 && !busyAgents(state, list);
}

/// Whether any missing/failed agent in `list` will auto-install Node.js.
export function needsNodeForAny(state: MachineSetupState, list: readonly SetupAgent[]): boolean {
  if (hasNode(state)) return false;
  return list.some(agent => {
    const r = agentRow(state, agent);
    return (r.kind === "missing" || r.kind === "failed") && needsNode(agent);
  });
}

/// Safely reads whether Beep has a shared Claude Code token or Codex API key
/// from an `agent_accounts` response.
export function readSharedTokens(value: unknown): SharedAgentTokens {
  if (typeof value !== "object" || value === null) return NO_SHARED_TOKENS;
  const record = value as Record<string, unknown>;
  const usable = (token: unknown) =>
    typeof token === "object" && token !== null && (token as Record<string, unknown>).unreadable !== true;
  return { claude: usable(record.claude), codex: usable(record.codex_key) };
}
