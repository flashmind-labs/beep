import type { MacControl, MachineEnv, MachineView } from "../../parts/machines/machine-state.ts";
// What the "Add a machine" sheet shows, as pure functions so they can be
// tested without Tauri. addmachine.ts draws it and talks to the app.

/// The command that puts beep-node on a machine.
export const INSTALL = "curl -fsSL https://releases.flashmind.com/beep/node/install.sh | sh";

/// The same in PowerShell.
export const INSTALL_WINDOWS = "irm https://releases.flashmind.com/beep/node/install.ps1 | iex";

/// The command that puts beep-companion on a machine.
export const INSTALL_COMPANION = "curl -fsSL https://releases.flashmind.com/beep/companion/install.sh | sh";

/// The same in PowerShell.
export const INSTALL_COMPANION_WINDOWS = "irm https://releases.flashmind.com/beep/companion/install.ps1 | iex";

/// Where a new machine looks for projects unless told otherwise.
export const HOME_SEARCH = "~/";

/// The search folder as the node takes it: empty for home.
function searchFolder(typed: string) {
  const dir = typed.trim();
  return dir === "~" || dir === HOME_SEARCH ? "" : dir;
}

/// `command` with `--search <dir>` when the folder is not home, quoted
/// for the shell when it has to be.
export function withSearch(command: string, typed: string) {
  const dir = searchFolder(typed);
  if (!dir) return command;
  return `${command} --search ${/^[\w~./-]+$/.test(dir) ? dir : `'${dir.replace(/'/g, `'\\''`)}'`}`;
}

/// What a ticket is for: a node, a container (a node removed after a day
/// offline), another Mac, a phone, or a companion.
export type TicketKind = "node" | "container" | "desktop" | "phone" | "companion";

/// The kinds the sheet offers, in order, with their one line.
export const KINDS: readonly { kind: TicketKind; title: string; sub: string }[] = [
  { kind: "node", title: "Server", sub: "A computer that is always on. It runs commands and coding agents." },
  { kind: "container", title: "Container", sub: "Like a server, and removed after a day offline." },
  { kind: "desktop", title: "Desktop", sub: "Another computer with the Beep app, or Beep in a browser." },
  { kind: "phone", title: "Phone", sub: "Watch and answer your agents. It runs no code." },
  { kind: "companion", title: "Companion", sub: "Your own assistant or program. It can start agents and run commands on your machines." },
];

/// What `mesh_invite` takes for a ticket of `kind`.
export function inviteArgs(kind: TicketKind) {
  if (kind === "phone") return { kind: "Desktop", temporary: false, phone: true };
  if (kind === "companion") return { kind: "Node", temporary: false, companion: true };
  return kind === "desktop" ? { kind: "Desktop", temporary: false } : { kind: "Node", temporary: kind === "container" };
}

/// A machine the sheet names, as `list_machines` gives it.
type Machine = Pick<MachineView, "id" | "name"> & { env?: Pick<MachineEnv, "os" | "tools"> | null };

/// The sheet's state: loading a token, waiting for a machine to claim it,
/// linked, or why it stopped.
export type AddState =
  | { step: "loading" }
  | { step: "waiting"; token: string; command: string; expiresAt: number; qrSvg?: string }
  | { step: "linked"; machine: Machine }
  | { step: "paired" }
  | { step: "expired" }
  | { step: "error"; message: string };

/// What changes the sheet's state; see `next`.
export type AddEvent =
  | { type: "created"; token: string; command: string; expiresAt: number; qrSvg?: string }
  | { type: "failed"; message: string }
  | { type: "tick"; now: number }
  | { type: "found"; machine: Machine }
  | { type: "paired" }
  | { type: "renew" };

/// The sheet before its token arrives.
export const START: AddState = { step: "loading" };

/// The next state after `event`:
/// - `created` from create_node_token
/// - `failed` when it was refused
/// - `tick` every second, which expires a waiting token
/// - `found` when the machine linked
/// - `renew` for a new token
export function next(state: AddState, event: AddEvent): AddState {
  switch (event.type) {
    case "created":
      if (state.step !== "loading") return state;
      return { step: "waiting", token: event.token, command: event.command, expiresAt: event.expiresAt, qrSvg: event.qrSvg };
    case "failed":
      if (state.step !== "loading") return state;
      return { step: "error", message: event.message };
    case "tick":
      if (state.step === "waiting" && event.now >= state.expiresAt) return { step: "expired" };
      return state;
    case "found":
      if (state.step !== "waiting") return state;
      return { step: "linked", machine: event.machine };
    case "paired":
      return state.step === "waiting" ? { step: "paired" } : state;
    case "renew":
      return START;
    default:
      return state;
  }
}

/// The time left until `expiresAt` as `9:41`, never below `0:00`.
export function timeLeft(expiresAt: number, now: number) {
  const secs = Math.max(0, Math.ceil((expiresAt - now) / 1000));
  return `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
}

/// The machine with `id` in `machines`, as ticket_machine names the one
/// that claimed the ticket; null until the list has it.
export function machineById<T extends { id: string }>(machines: readonly T[] | null | undefined, id: string | null | undefined) {
  if (!id) return null;
  return (machines || []).find(m => m.id === id) || null;
}

const OS_NAMES: Record<string, string> = { linux: "Linux", macos: "macOS", windows: "Windows" };
const TOOL_NAMES: Record<string, string> = {
  docker: "Docker", claude: "Claude Code", codex: "Codex", agy: "Antigravity", opencode: "OpenCode", grok: "Grok",
  xcodebuild: "Xcode", adb: "Android SDK", node: "Node", cargo: "Rust", python3: "Python", go: "Go",
};

/// "Linux, Docker, Claude Code, Codex": the OS and the known tools a
/// machine reported. Empty before its first report.
export function describeMachine(machine: { env?: { os: string; tools?: readonly { name: string }[] } | null } | null | undefined) {
  const env = machine && machine.env;
  if (!env) return "";
  const parts = [];
  const os = OS_NAMES[env.os] || env.os;
  if (os) parts.push(os);

  for (const tool of env.tools || []) {
    const name = TOOL_NAMES[tool.name];
    if (name && !parts.includes(name)) parts.push(name);
  }

  return parts.join(", ");
}

/// What the sheet knows of this Mac: its mac_control view, or after a failed
/// try to turn it on, what that view had with the failure.
export type MacSeen = Pick<MacControl, "enabled" | "status" | "error"> & { name?: string };

/// The sheet's "Use this Mac" option: its line, and its button or how it
/// stands.
interface MacOption {
  text: string;
  button?: string;
  done?: boolean;
  bad?: boolean;
  busy?: boolean;
}

/// The sheet's "Use this Mac" option from the app's mac_control view: a line
/// saying where this Mac stands, and a button while it is off.
export function macOption(mac: MacSeen | null | undefined, asked: boolean): MacOption | null {
  if (!mac || mac.status === "unlinked") return null;
  const name = mac.name || "This computer";
  if (!mac.enabled) return { text: `Let Beep run commands and use the screen on ${name}.`, button: "Use this computer" };

  switch (mac.status) {
    case "connected": return asked ? { text: `${name} is linked. It shows under Machines.`, done: true } : null;
    case "failed": return { text: `Couldn't connect: ${mac.error || "unknown error"}. Beep tries again on its own.`, bad: true };
    default: return { text: `Connecting ${name}`, busy: true };
  }
}
