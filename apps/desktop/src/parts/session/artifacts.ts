// The Artifacts tab of a coding agent session's pane: the pages and documents
// the agent published or wrote, newest first, and the picked one rendered.
// `ArtifactsView` in artifacts-list.tsx draws `artifactsModel`.
import { createStore } from "zustand";
import type { ArtifactAction, ArtifactPreview, ArtifactsModel } from "./artifacts-list.tsx";

import { type Artifact, artifactVersion, goneArtifacts, goneMessage, KIND_NAMES, readPlace, relativeTo } from "../../stores/agentpane/artifacts-state.ts";
import { errorText, isMissing, tooOld } from "../../stores/agentpane/read-file.ts";
import { revealPath } from "./files.ts";
import { fileSize, openFullScreen, refreshFullScreen, type ViewerFile } from "./media.tsx";
import { openPath } from "./pane-open.ts";
import { paneSession, refollow } from "../../stores/agentpane/pane-state.ts";
import { writeClipboard } from "../../ui/clipboard.ts";
import { invoke } from "../../ui/tauri.ts";
import { onShownChange, paneShown } from "../../ui/active.ts";

/// An artifact made ready to show, as `agent_artifact` gives it.
type Shown =
  | { kind: "html"; size: number; src: string }
  | { kind: "md"; size: number; html: string }
  | { kind: "image"; size: number; mime: string; data: string };

const A = {
  /// The session's machine and folder the list is of.
  key: "",
  list: [] as Artifact[],
  picked: null as string | null,
  /// The version of the picked one on screen, or being read.
  version: "",
  /// When this window first saw each version, for ones written while it looked.
  seen: new Map<string, number>(),
  /// The list came at least once, so versions after it were seen live.
  primed: false,
  /// The listed ones the machine said it no longer has, and the paths and
  /// time of the last ask, so showing the tab asks again only when the list
  /// changed or a while passed.
  gone: new Set<string>(),
  asked: "",
  askedAt: 0,
  /// When each turn started, by its message's place, as the log knows.
  turnStart: (_turn: number): number | undefined => undefined,
  /// The pane drew the tab for this session.
  made: false,
  note: "",
};

/// The sessions whose preview the user folded, by `A.key`, kept while the
/// window is open so going back to a session finds it as it was left.
const folded = new Set<string>();
/// The sessions whose top artifacts list the user minimized, by `A.key`.
const listFolded = new Set<string>();
/// `of` is the artifact it shows, which stays the last one while the picked one is read.
let preview: { key: number; value: ArtifactPreview; of: Artifact } | null = null;
let previewRevision = 0;
/// Whether the last render let the page frame run.
let drawnLive = false;

/// What the view draws: null until the tab is drawn for the session.
export const artifactsModel = createStore<{ model: ArtifactsModel | null; folded: boolean; listFolded: boolean }>(() => ({ model: null, folded: false, listFolded: false }));

/// Starts again when the pane shows another session than the one the
/// tab is of.
function syncSession() {
  const s = paneSession();
  const key = s ? `${s.machine_id}\n${s.cwd}` : "";
  if (A.key === key) return;
  preview = null;
  artifactsModel.setState({ model: null, folded: false, listFolded: false });
  Object.assign(A, { made: false, key, list: [], picked: null, version: "", seen: new Map(), primed: false, gone: new Set(), asked: "", askedAt: 0, note: "" });
}

/// Whether the tab shows in its dock, as the pane last drew it.
let tabShown = false;
let coveredPreview: string | null = null;

/// The pane drew the Artifacts tab: `on` when it is the dock's tab on
/// screen, `visible` when it can be seen. Drawn the first time for a
/// session, it reads the picked artifact.
export function artifactsTab(on: boolean, visible: boolean, covered: string | null) {
  syncSession();

  if (!A.made) {
    A.made = true;
    render();
    const a = picked();
    if (a) load(a);
  }

  tabShown = visible;
  coveredPreview = covered;
  liveFrames();
  if (on) checkArtifacts();
}

/// Keep the source page running while its export covers it, too.
const isLive = () => tabShown && paneShown() && !folded.has(A.key);
const keepFrame = () => paneShown() && !folded.has(A.key) &&
  (tabShown || (preview?.value.kind === "html" && preview.value.src === coveredPreview));

function liveFrames() {
  if (keepFrame() !== drawnLive) render();
}

onShownChange(liveFrames, true);

/// Takes the artifacts the log has now; `turnStart` says when a turn began.
/// The picked one is read again when the agent wrote it again.
export function setArtifacts(list: Artifact[], turnStart: (turn: number) => number | undefined) {
  syncSession();
  A.turnStart = turnStart;
  const now = Date.now();

  for (const a of list) {
    const v = `${a.path}\n${artifactVersion(a)}`;
    if (A.primed && !A.seen.has(v)) A.seen.set(v, now);
  }

  A.primed = true;
  A.list = list;
  if (!A.picked || !list.some(a => a.path === A.picked)) A.picked = list[0]?.path ?? null;
  if (!A.made) return;
  render();
  const a = picked();
  if (a && artifactVersion(a) !== A.version) load(a);
  else if (!a) clearShown();
}

/// How long a check of which artifacts are gone holds while the list stays.
const RECHECK_MS = 15_000;

/// The tab is on screen: asks the machine, in one request, which of the
/// listed files it still has. An offline machine says nothing, and nothing
/// shows as removed.
function checkArtifacts() {
  const s = paneSession();
  if (!s || !A.list.length) return;
  const paths = A.list.map(a => a.path), asked = paths.join("\n"), key = A.key;
  if (asked === A.asked && Date.now() - A.askedAt < RECHECK_MS) return;
  A.asked = asked;
  A.askedAt = Date.now();
  invoke<boolean[] | null>("agent_artifacts_present", { machineId: s.machine_id, paths }).then(present => {
    if (A.key !== key || A.asked !== asked) return;
    const was = A.gone;
    A.gone = goneArtifacts(paths, present);
    render();
    const a = picked();
    if (a && was.has(a.path) !== A.gone.has(a.path)) load(a);
  }, () => {});
}

/// How many artifacts the tab lists.
export function artifactCount() {
  return A.list.length;
}

/// Picks the artifact at `path`, when the tab lists it; false when not.
export function pickArtifact(path: string) {
  if (!A.list.some(a => a.path === path)) return false;
  pick(path);
  return true;
}

/// The picked artifact while the tab is drawn for the pane's session,
/// whether it can be seen and the URL its page shows at, for live reload
/// to follow it.
export function followedArtifact() {
  const s = paneSession(), a = picked();
  if (!s || !A.made || A.key !== `${s.machine_id}\n${s.cwd}` || !a || A.gone.has(a.path)) return null;
  return { artifact: a, shown: isLive(), src: preview?.value.kind === "html" ? preview.value.src : null };
}

/// Reads the picked artifact again after its file changed, keeping what shows until then.
export function reloadArtifact() {
  const a = picked();
  if (a) load(a);
}

function picked() {
  return A.list.find(a => a.path === A.picked) ?? null;
}

function pick(path: string) {
  A.picked = path;
  render();
  const a = picked();
  if (a) load(a);
  refollow();
}

/// When `a`'s newest version came: when this window saw it written, else
/// when its turn began, if known.
function when(a: Artifact) {
  return A.seen.get(`${a.path}\n${artifactVersion(a)}`) ?? A.turnStart(a.turn);
}

function render() {
  const s = paneSession(), a = picked();
  if (!A.made || !s || A.key !== `${s.machine_id}\n${s.cwd}`) return;
  const fold = folded.has(A.key), hideList = listFolded.has(A.key);
  const inside = !!a && relativeTo(s.cwd, a.path) !== null && !A.gone.has(a.path);
  drawnLive = keepFrame();
  artifactsModel.setState({
    folded: fold,
    listFolded: hideList,
    model: {
      artifacts: A.list, cwd: s.cwd, picked: A.picked, gone: A.gone, when,
      actions: { shown: !!a, folded: fold, listFolded: hideList, note: A.note, url: a?.url ?? null, inside },
      preview, live: drawnLive, pick, act: action, machineId: s.machine_id,
    },
  });
}

function note(text: string) {
  A.note = text;
  render();
}

function about(a: Artifact, size: number | null) {
  const s = paneSession();
  const rel = s ? relativeTo(s.cwd, a.path) ?? a.path : a.path;
  return [rel, KIND_NAMES[a.kind], size != null ? fileSize(size) : ""].filter(Boolean).join(" · ");
}

/// What an error from reading an artifact says to the user.
function readError(e: unknown) {
  const text = errorText(e);
  if (isMissing(text)) return `This file is not on ${paneSession()?.machine_name ?? "the machine"} any more, or it is offline.`;
  if (tooOld(text)) return "Update beep-node on that machine to show this.";
  return text;
}

export function readArtifact(machineId: string, cwd: string, path: string, alongside: string | null = null) {
  const place = readPlace(cwd, path);
  return invoke<Shown>("agent_artifact", { machineId, root: place.root, path: place.path, alongside });
}

/// Reads `a` from the machine and shows it, unless a newer read started.
async function load(a: Artifact) {
  const s = paneSession();
  if (!s) return;
  const version = artifactVersion(a), key = A.key;

  if (A.gone.has(a.path)) {
    A.version = `gone:${version}`;
    drawShown(a, { kind: "message", text: goneMessage(a.name, s.machine_name), error: false });
    note(about(a, null));
    return;
  }

  A.version = version;

  if (a.kind === "pdf" || a.kind === "sheet") {
    drawShown(a, { kind: a.kind, name: a.name });
    note(about(a, null));
    return;
  }

  // A page, document or picture on show stays until the new version is read.
  const keep = preview?.value.kind === "html" || preview?.value.kind === "md" || preview?.value.kind === "image";
  if (!keep) drawShown(a, { kind: "loading", name: a.name, machine: s.machine_name });
  note(about(a, null));

  try {
    const got = await readArtifact(s.machine_id, s.cwd, a.path);
    if (A.key !== key || A.picked !== a.path || A.version !== version) return;
    drawShown(a, got.kind === "html" ? { kind: "html", name: a.name, path: a.path, src: got.src } : got.kind === "md" ? { kind: "md", html: got.html } : { kind: "image", name: a.name, mime: got.mime, data: got.data });
    note(about(a, got.size));
  } catch (e) {
    if (A.key !== key || A.picked !== a.path || A.version !== version) return;
    drawShown(a, { kind: "message", text: readError(e), error: true });
  }
}

function drawShown(of: Artifact, value: ArtifactPreview) {
  preview = { key: ++previewRevision, value, of };
  render();
  const s = paneSession(), read = fullRead(value);
  if (s && read) refreshFullScreen(s.machine_id, of.path, read);
}

function clearShown() {
  preview = null;
  render();
}

/// What the full screen view shows for `value`, or null for one it cannot show.
function fullRead(value: ArtifactPreview): ViewerFile["read"] | null {
  switch (value.kind) {
    case "html": return { kind: "page", src: value.src };
    case "md": return { kind: "document", html: value.html };
    case "image": return { kind: "media", media: "image", url: `data:${value.mime};base64,${value.data}` };
    default: return null;
  }
}

function action(act: ArtifactAction) {
  if (act === "fold") {
    if (!folded.delete(A.key)) {
      folded.add(A.key);
      listFolded.delete(A.key);
    }
    render();
    return;
  }

  if (act === "fold-list") {
    if (!listFolded.delete(A.key)) {
      listFolded.add(A.key);
      folded.delete(A.key);
    }
    render();
    return;
  }

  const a = picked(), s = paneSession();
  if (!a || !s) return;
  const key = A.key, version = A.version;
  const stillPicked = () => A.key === key && A.picked === a.path && A.version === version;

  if (act === "full") {
    const read = preview && fullRead(preview.value);
    if (preview && read) openFullScreen({ machine: s.machine_id, session: s.id, path: preview.of.path, name: preview.of.name, read });
  } else if (act === "pdf" || act === "sheet") openPath(a.path);
  else if (act === "claude" && a.url) invoke("open_url", { url: a.url }).catch(e => { if (stillPicked()) note(readError(e)); });
  else if (act === "file") {
    const rel = relativeTo(s.cwd, a.path);
    if (rel != null) revealPath(rel);
  } else if (act === "copy") {
    writeClipboard(a.path).then(() => { if (stillPicked()) note(`Copied ${a.path}`); }, err => { if (stillPicked()) note(`Could not copy: ${err}`); });
  }
}
