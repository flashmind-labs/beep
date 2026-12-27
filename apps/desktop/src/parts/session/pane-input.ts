// What the user does to the pane's docks: ⇧esc to zoom one, ⌃tab between tabs,
// the dividers, and what a sandboxed preview sends to its pane. Above the
// commands in media.ts, which it calls.
import { commandKey } from "../../ui/platform.ts";
import { foldDock } from "./dock-actions.ts";
import { fileBase64 } from "../../stores/chat/pics.ts";
import { showFailure } from "../../ui/failbanner-view.tsx";
import { invoke } from "../../ui/tauri.ts";
import { openMachineUrl } from "./running.ts";
import { S, windowRequests } from "../../stores/bar/core.ts";
import { ARTS, type Dock, frameKey, onZoomKey, paneSize } from "../../stores/agentpane/media-state.ts";
import { dockHolding, dockOf, docked, drawPaneNow, foldNarrow, main, paneModel, paneOf, place, rightCol, setHidden, shell, shellSize, shownDocks } from "./media-layout.ts";
import { openPreviewExport, showTab } from "./media.ts";
import { leaveFullScreen } from "./media.tsx";
import { viewerShown } from "./viewer-overlay.tsx";
import { rememberPane, saveLayout } from "./pane-memory.ts";
import { P } from "../../stores/agentpane/pane-state.ts";

/// How far an arrow key moves a divider.
const ARROW_STEP = 24;

/// ⇧esc: the dock with focus, else the right one, else the bottom one, fills the session
/// over the conversation; again puts it back. Only classes change, so a model, a video
/// or a terminal keeps its state and fits the new size on its own.
function toggleZoom() {
  // Narrow, the open right pane already covers the conversation: it folds instead.
  if (foldNarrow() && !paneModel.getState().layout.folded.right) setHidden("right", true);
  else if (paneModel.getState().zoom) paneModel.setState({ zoom: null });
  else {
    const shown = shownDocks();
    paneModel.setState({ zoom: dockHolding(document.activeElement) ?? shown.find(d => d === "right") ?? shown[0] ?? null });
  }

  place();
  drawPaneNow();
  rememberPane();
  // From the input, the zoomed tab takes the keys: a terminal fills the view and is typed in.
  const { zoom, on } = paneModel.getState(), pane = zoom && paneOf(zoom);

  if (zoom && pane && !pane.contains(document.activeElement)) {
    const term = paneModel.getState().tabs.find(t => t.id === on[zoom])?.term;
    if (term) term.screen.focus(); else pane.focus({ preventScroll: true });
  }
}

// S.view can stay "agent" while the center shows another page or the viewer covers it.
const sessionVisible = () => S.view === "agent" && !viewerShown() && !!P.session && shellSize().width > 0;
onZoomKey(sessionVisible, toggleZoom);

let prefixUntil = 0;
function cancelPrefix() {
  prefixUntil = 0;
}

window.addEventListener("blur", cancelPrefix);
window.addEventListener("pointerdown", cancelPrefix, true);
window.addEventListener("keydown", e => {
  const pending = e.timeStamp < prefixUntil;
  cancelPrefix();
  if (e.isComposing || e.altKey || e.shiftKey) return;

  if (commandKey(e) && e.key.toLowerCase() === "j" && sessionVisible()) {
    prefixUntil = e.timeStamp + 1500;
  } else {
    if (!pending || e.repeat || !sessionVisible()) return;
    const dock = e.key === "ArrowRight" ? "right" : e.key === "ArrowDown" ? "bottom" : null;
    if (!dock) return;

    const split = docked(), tabs = dock === "right" ? [...split.right, ...split.rightBottom] : split.bottom;
    if (tabs.length) foldDock(dock, paneModel.getState().places[dock].shown);
  }

  e.preventDefault();
  e.stopImmediatePropagation();
}, true);

// Sandboxed previews send links, exports and shortcuts to their owning pane.
window.addEventListener("message", (event: MessageEvent<unknown>) => {
  const data = event.data;
  if (!data || typeof data !== "object" || !("beep" in data)) return;

  if (data.beep === "link" || data.beep === "export") {
    const frame = document.activeElement;
    if (!(frame instanceof HTMLIFrameElement) || !frame.matches(".agartframe") || frame.contentWindow !== event.source) return;
    if (event.origin !== "null" || !navigator.userActivation.isActive) return;
    if (data.beep === "export") {
      // A page shown full screen exports beside its artifact.
      const port = event.ports[0], dock = frame.closest("#viewer") ? dockOf(ARTS) : dockHolding(frame);
      if (port && dock) acceptPreviewExport(frame, port, dock);
    } else if ("url" in data && typeof data.url === "string" && /^beep:\/\/session\//i.test(data.url)) {
      leaveFullScreen();
      windowRequests.notify({ kind: "open-session-link", href: data.url });
    } else if ("url" in data && typeof data.url === "string" && /^https?:\/\//.test(data.url)) {
      void openMachineUrl(P.session?.machine_id, data.url);
    }
    return;
  }

  const key = frameKey(data);
  const frame = key && [...document.querySelectorAll<HTMLIFrameElement>("iframe.agartframe")].find(f => f.contentWindow === event.source);
  // In the pane, plain Esc stays the page's; full screen, it leaves.
  if (key?.key === "Escape" && !key.shiftKey && !frame?.closest("#viewer")) return;
  if (frame) frame.dispatchEvent(new KeyboardEvent("keydown", { ...key, bubbles: true, cancelable: true }));
});

const pendingExports = new WeakSet<HTMLIFrameElement>();
const MAX_EXPORT_BYTES = 16 * 1024 * 1024;

function acceptPreviewExport(frame: HTMLIFrameElement, port: MessagePort, dock: Dock) {
  const session = P.session;
  if (!session || frame.closest("[hidden]") || pendingExports.has(frame)) {
    port.close();
    return;
  }

  // As the pane set it: the web's addresses are relative, and are compared as written.
  const source = { tab: paneModel.getState().on[dock], url: frame.getAttribute("src") ?? "" };
  pendingExports.add(frame);
  const fail = (reason: unknown) => showFailure(`Could not export file.\n\n${reason instanceof Error ? reason.message : String(reason)}`);
  const close = () => { clearTimeout(timeout); port.close(); };
  const timeout = setTimeout(() => {
    close();
    pendingExports.delete(frame);
    fail("The preview stopped sending the export.");
  }, 35_000);
  port.onmessageerror = () => {
    close();
    pendingExports.delete(frame);
    fail("Could not read the export.");
  };
  port.onmessage = (event: MessageEvent<unknown>) => {
    close();
    void savePreviewExport(event.data).then(({ path, blob }) => {
      if (P.session !== session || !shell()) return;
      leaveFullScreen();
      openPreviewExport(path, blob, source);
    }).catch(fail).finally(() => pendingExports.delete(frame));
  };
}

async function savePreviewExport(data: unknown) {
  if (!data || typeof data !== "object") throw new Error("Could not read the export.");
  if ("error" in data && data.error === "too-large") throw new Error("The export is larger than 16 MB.");
  if (!("name" in data) || typeof data.name !== "string" || !("blob" in data) || !(data.blob instanceof Blob)) {
    throw new Error("Could not read the export.");
  }
  if (data.blob.size > MAX_EXPORT_BYTES) throw new Error("The export is larger than 16 MB.");

  const mime = data.blob.type.split(";")[0];
  const kind = mime === "image/svg+xml" ? "svg" : mime === "application/pdf" ? "pdf" : /\.(svg|pdf)$/i.exec(data.name)?.[1].toLowerCase();
  if (kind !== "svg" && kind !== "pdf") throw new Error("Only SVG and PDF exports are supported.");

  const blob = new Blob([data.blob], { type: kind === "svg" ? "image/svg+xml" : "application/pdf" });
  const path = await invoke<string>("agent_preview_export", { name: data.name.slice(0, 1024), kind, data: await fileBase64(blob) });
  return { path, blob };
}

// ⌃tab with focus in a dock: its next tab, round to the first; ⌃⇧tab the one before.
window.addEventListener("keydown", e => {
  if (e.key !== "Tab" || !e.ctrlKey || e.metaKey || e.altKey) return;
  const d = dockHolding(e.target instanceof Node ? e.target : null);
  if (!d) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  const ids = docked()[d];
  const step = e.shiftKey ? ids.length - 1 : 1;
  showTab(d, ids[(ids.indexOf(paneModel.getState().on[d]) + step) % ids.length]);
}, true);

// ----- Dividers -----

/// Sets dock `dock`'s size, or the default for null, as the shell allows.
function resize(dock: Dock, size: number | null) {
  if (!shell() || !main()) return;
  const { width, height, shellHeight } = shellSize();
  const total = dock === "right" ? width : dock === "rightBottom" ? shellHeight : height;
  paneModel.setState(s => ({ layout: { ...s.layout, [dock]: size == null ? null : paneSize(dock, size, total) } }));
  place();
}

/// A drag of dock `dock`'s divider. While it moves only the dock's size, a
/// CSS variable on its element, changes; the layout takes it when the drag ends.
export function dividerDrag(dock: Dock) {
  const el = shell(), box = main(), col = rightCol();
  const target = dock === "right" ? col : paneOf(dock);
  const host = dock === "right" ? el : dock === "rightBottom" ? col : box;
  if (!el || !box || !target || !host) return;
  paneModel.setState({ resizing: dock });
  const right = dock === "right";
  const r = host.getBoundingClientRect();
  const total = right ? host.clientWidth : host.clientHeight;
  let size: number | null = null;
  return {
    move: (ev: PointerEvent) => {
      size = paneSize(dock, right ? r.right - ev.clientX : r.bottom - ev.clientY, total);
      target.style.setProperty("--drag-size", `${size}px`);
    },
    end: () => {
      paneModel.setState({ resizing: null });
      if (size !== null) resize(dock, size);
      target.style.removeProperty("--drag-size");
      saveLayout();
    },
  };
}

/// Double-click on a divider: the dock's default size.
export function resetDivider(dock: Dock) {
  resize(dock, null);
  saveLayout();
}

/// Arrow keys on a divider grow or shrink its dock; false for other keys.
export function dividerKey(dock: Dock, key: string) {
  const target = dock === "right" ? rightCol() : paneOf(dock);
  const grow: Record<string, number> = dock === "right" ? { ArrowLeft: 1, ArrowRight: -1 } : { ArrowUp: 1, ArrowDown: -1 };
  const by = grow[key];
  if (!by || !target) return false;
  const now = dock === "right" ? target.offsetWidth : target.offsetHeight;
  resize(dock, now + by * ARROW_STEP);
  saveLayout();
  return true;
}
