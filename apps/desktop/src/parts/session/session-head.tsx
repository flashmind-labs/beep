// The open session's head and answer keys: its title, folder, usage and the
// editors that open its folder.
import { isManagerChat } from "../../stores/agents/assistant-state.ts";
import { homeDataChanged, state } from "../../stores/center/state.ts";
import { agentMessage, setSessionEditors, updateFieldPlace, updateSessionHints } from "../../stores/agents/session-frame-state.ts";
import { updateSessionHead } from "./session-frame.tsx";
import { sessionProject } from "../project/sessionproject.ts";
import { hintModel, type Hint } from "../../stores/bar/hints.ts";
import { type AgentRow, AG, openModes, sessionUsage } from "../../stores/agents/agents-state.ts";
import { agentKind, folderName } from "../../stores/agents/agent-kind.ts";
import { editorsFor, openInEditor } from "../project/editors.ts";
import { ProjectEditors } from "../project/header-view.tsx";
import { ICON, PROJECT_COLORS } from "../../ui/icons.tsx";
import { projectRows } from "../../stores/project/projectrows.ts";
import { invoke } from "../../ui/tauri.ts";
import { onPlaces, placeOf } from "../../stores/agents/place.ts";
import { placeName, placeRepo } from "../../stores/agents/place-state.ts";
import { agentKey } from "../../stores/agents/conversation-state.ts";
import { runningKey } from "../../stores/agents/running-state.ts";
import { continuePicks } from "./open-state.ts";

/// The keys that answer an open question. The Keyboard shortcuts sheet has the others.
export function agentHints() {
  const s = AG.page?.session, q = s?.question;
  const project = AG.draft ?? (s && sessionProject(s)?.name) ?? null;
  const items: readonly Hint[] = AG.draft || !q ? []
    : openModes()?.plan != null ? [[`⌘${ICON.ret}`, "approve"], ["⌘D", "keep planning"]]
    : [[`⌘${ICON.ret}`, "allow"], ["⌘D", "deny"]];

  return { value: hintModel(items), project };
}

/// Puts the session's key hints in place of those on screen.
export function redrawAgentHints() {
  const input = agentMessage.current, s = AG.page?.session;
  const next = s ? continuePicks.get(s.id) : undefined;
  const name = s ? (isManagerChat(s, state.home?.projects ?? []) ? "the manager" : agentKind(next?.agent ?? s.agent).name) : "";
  const placeholder = !s ? null : AG.att.length ? "Add a message (optional)" : next || s.status === "ended" ? `Message ${name} to continue` : `Message ${name}`;
  // Each delta redraws the hints; an unchanged write would still invalidate style.
  if (input && placeholder !== null && input.placeholder !== placeholder) input.placeholder = placeholder;
  updateSessionHints(agentHints());
}

/// A session's folder as the header shows it: the repository and its
/// worktree (`widget · fix-login`), else the folder's name.
function shortCwd(cwd: string) {
  const m = /^(.*?)\/(?:\.claude\/worktrees|\.worktrees)\/(.+?)\/?$/.exec(cwd);
  if (m) return `${folderName(m[1])} · ${m[2]}`;
  return folderName(cwd) || cwd;
}

/// The folder on this Mac the head's Open in button opens, for ⌘O.
let editorFolder: string | null = null;
let editorKey: string | null = null;

/// ⌘O: the folder in the first editor, when this Mac has it.
export function openEditorKey() {
  if (editorFolder) void openInEditor(editorFolder);
}

/// Open in an editor, in the head, when this Mac has the folder `cwd` of
/// `machine`; `current` says the head still belongs to it.
export async function drawEditors(machine: string, cwd: string, current: () => boolean) {
  const key = JSON.stringify([machine, cwd]);
  if (!document.getElementById("agedit") || editorKey === key) return;
  editorKey = key;
  editorFolder = null;
  setSessionEditors(null);
  const folder = await invoke<string | null>("session_folder_here", { machineId: machine, cwd })
    .catch(e => { console.warn("session folder not read", e); return null; });
  const draw = () => {
    if (!current() || editorKey !== key || !document.getElementById("agedit")) return;
    editorFolder = folder;
    const editors = editorsFor(folder, draw);
    setSessionEditors(folder && editors.length ? <ProjectEditors editors={editors} folder={folder} /> : null);
  };
  draw();
}

// Titles, usage and checkout details can arrive after the frame first draws.
export function drawAgentHeading() {
  const page = AG.page;
  if (!page) return;

  const s = page.session;
  const usage = page.usage ? sessionUsage(page.usage) : null;
  if (!updateSessionHead({ ...headText(s), machine: s.machine_name, usage })) return;
  updateFieldPlace({ machine: s.machine_name, branch: checkoutName(s), usage });
  void drawEditors(s.machine_id, s.cwd, () => !!AG.page && agentKey(AG.page.session) === agentKey(s));
}
onPlaces(drawAgentHeading);
homeDataChanged.follow(drawAgentHeading);

/// What the session's checkout is called; empty until its machine says.
export function checkoutName(s: AgentRow) {
  const place = placeOf(s);
  return place ? placeName(place) : "";
}

/// The head's title, the folder and worktree the session works in with its project's colour, the
/// lines changed there, and the custom agent it runs as.
export function headText(s: AgentRow) {
  const project = sessionProject(s), place = placeOf(s), name = agentKind(s.agent).name;
  const at = project ? projectRows()?.findIndex(row => row.name === project.name) ?? -1 : -1;
  return {
    title: s.title || name,
    color: at < 0 ? null : PROJECT_COLORS[at % PROJECT_COLORS.length],
    folder: project?.label || (place ? placeRepo(place) : shortCwd(s.cwd)) || name,
    branch: place?.linked ? placeName(place) : "",
    persona: s.persona ?? null,
    changes: state.home?.running?.find(row => runningKey(row) === runningKey(s))?.changes ?? null,
  };
}
