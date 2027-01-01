import { notice, overlays, viewer } from "./viewer-overlay.tsx";
import { FileViewer, Viewer } from "./viewer-view.tsx";
import { baseName } from "../../stores/agentpane/media-state.ts";
import { openMachineUrl } from "./running.ts";
import { bar } from "../../stores/bar/core.ts";
import { invoke, useBuildCapabilities } from "../../ui/tauri.ts";
import { savedIn } from "../../ui/platform.ts";

/// A picture the viewer shows; one it `saves` can be saved and copied.
export interface ViewerPic { url: string; saves?: boolean; caption?: string; name?: string }

/// A file on a machine that the viewer shows over the whole window, and what was read of it.
export interface ViewerFile { machine: string; session: string; path: string; name: string; read: FileRead }
type FileRead = { kind: "image"; url: string } | { kind: "page"; src: string } | { kind: "document"; html: string };

export function fileSize(n: number) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/// What Rust says for a picture that is no longer there.
export const GONE = "No longer available";

/// The pictures the viewer goes through, and the one it shows, or the file it shows instead.
const V: { pics: ViewerPic[]; at: number; file: ViewerFile | null } = { pics: [], at: 0, file: null };
let viewerFocus: HTMLElement | null = null;

function disposeViewer() {
  viewer.open = false;
  V.file = null;
  V.pics = [];
  V.at = 0;
  overlays.remove(["viewer"]);
}

export function openViewer(pics: ViewerPic[], at: number, host = bar) {
  takeOver(host);
  Object.assign(V, { pics, at });
  drawViewer();
}

/// Replaces what the viewer shows, keeping where the focus goes back to.
function takeOver(host: HTMLElement) {
  viewerFocus = document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null;
  disposeViewer();
  viewer.host = host;
}

function closeViewer() {
  disposeViewer();
  if (viewerFocus?.isConnected) viewerFocus.focus();
  viewerFocus = null;
}

export type ViewerAct = "prev" | "next" | "close" | "save" | "copy" | "open";

/// Shows an artifact that is already read over the whole window.
export function openFullScreen(file: ViewerFile) {
  takeOver(document.body);
  V.file = file;
  drawViewer();
}

/// Shows the new version of the artifact that is full screen, when it is the one at `path`.
export function refreshFullScreen(machine: string, path: string, read: FileRead) {
  if (!V.file || V.file.machine !== machine || V.file.path !== path) return;
  V.file.read = read;
  drawViewer();
}

/// Closes full screen to show what opens under it. The focus goes back to the
/// pane unless `refocus` is false, for when the pane itself changes.
export function leaveFullScreen(refocus = true) {
  if (!V.file) return;
  if (!refocus) viewerFocus = null;
  closeViewer();
}

/// Opens a web link of the document the viewer shows, which the bar's own handler does not see.
function openFileLink(file: ViewerFile, url: string) {
  void openMachineUrl(file.machine, url, message => notice(message, { bad: true }));
}

/// The open picture over the whole bar, with arrows when there are more.
function drawViewer() {
  viewer.open = true;
  const content = V.file ? <FileViewer key={V.file.path} file={{ ...V.file }} act={viewerAct} openLink={openFileLink} /> : <Viewer pictures={V.pics} at={V.at} act={viewerAct} onKey={viewerKeys} />;
  overlays.set([{ slot: "viewer", host: viewer.host, content }]);
}

function viewerAct(a: ViewerAct) {
  if (V.file) return void (a === "close" && closeViewer());
  const p = V.pics[V.at];

  if (a === "prev" || a === "next") {
    const at = V.at + (a === "next" ? 1 : -1);
    if (at >= 0 && at < V.pics.length) { V.at = at; drawViewer(); }
  } else if (a === "close") closeViewer();
  else if (a === "save" && p.saves) saveUrl(p.url, p.name || "image");
  else if (a === "copy" && p.saves && useBuildCapabilities.getState().image_clipboard) copyUrl(p.url);
  else if (a === "open") invoke("open_url", { url: p.url }).catch(() => {});
}

export function viewerKeys(e: KeyboardEvent, cmd: boolean) {
  const key = e.key.toLowerCase();
  const act = e.key === "Escape" ? "close" : e.key === "ArrowLeft" ? "prev" : e.key === "ArrowRight" ? "next"
    : cmd && key === "s" ? "save" : cmd && key === "c" && useBuildCapabilities.getState().image_clipboard ? "copy" : null;

  if (act) { e.preventDefault(); viewerAct(act); }
  else if (cmd && key === "q" && useBuildCapabilities.getState().app_window) invoke("quit");
}

/// Saves a picture held as a data URL to the save folder and says where it went.
export async function saveUrl(url: string, name: string) {
  try {
    const path = await invoke<string>("save_picture", { name, url });
    notice(`Saved ${baseName(path)} to ${savedIn(path)}`, { path });
  } catch (e) {
    notice(`Could not save it. ${e}`, { bad: true });
  }
}

/// Copies the picture at `url` as PNG.
async function copyUrl(url: string) {
  const png = (async () => {
    const img = new Image();
    img.src = url;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    canvas.getContext("2d")!.drawImage(img, 0, 0);
    return new Promise<Blob>(done => canvas.toBlob(done as BlobCallback, "image/png"));
  })();

  try {
    // Handing over the promise keeps the click's permission to write.
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
    notice("Copied the picture");
  } catch {
    notice("Could not copy the picture", { bad: true });
  }
}

