// What a click or a menu does to the pane's tabs and docks: the menu of a tab,
// picking a tab, splitting or merging the right column, moving tabs between
// docks and folding one. Above the commands in media.ts, which it calls, and
// used by dock-view.tsx.
import { openSession } from "./open-state.ts";
import { hasPreview } from "../../stores/agentpane/html-preview-state.ts";
import { type Dock, moveTab } from "../../stores/agentpane/media-state.ts";
import { draw } from "./media-draw.ts";
import { dockOf, docked, moveTabToDock, paneModel, setOn } from "./media-layout.ts";
import { showTab } from "./media.ts";
import { focusTab, previewTab, setFolded } from "./pane-open.ts";
import { saveLayout } from "./pane-memory.ts";
import { P } from "../../stores/agentpane/pane-state.ts";
import { closeTab, noteTab, paneTabItem } from "./pane-tabs.ts";
import { paneRoot } from "../../stores/agentpane/worktree.ts";
import { saveFile, saveWorkFile } from "../../stores/agentpane/read-file.ts";
import { togglePreview } from "./read.ts";
import { openMenu, type MenuItem } from "../../ui/menu.tsx";
import { writeClipboard } from "../../ui/clipboard.ts";
import { onPhone } from "../../ui/platform.ts";
import { defaultPaneDock } from "../../ui/skin.ts";

/// Moves single tab `id` to dock `to`, promoting `rightBottom` into `right`
/// if `right` lost its last visible tab.
export function sendTabToDock(id: string, to: Dock) {
  moveTabToDock(id, to);
  setFolded(to, false);
  setOn(to, id);
  saveLayout();
  draw();
}

/// Splits the active tab of the right dock into `rightBottom`.
export function splitActiveDown() {
  const split = docked();
  if (split.right.length < 2) return;
  const active = paneModel.getState().on.right;
  const target = split.right.includes(active) ? active : split.right.at(-1)!;
  sendTabToDock(target, "rightBottom");
}

/// Merges `rightBottom`'s tabs back into `right`.
export function mergeRightDocks() {
  const split = docked();
  if (!split.rightBottom.length) return;
  const active = paneModel.getState().on.rightBottom;
  const pick = split.rightBottom.includes(active) ? active : split.rightBottom[0];

  paneModel.setState(s => {
    let layout = s.layout;
    for (const id of split.rightBottom) layout = moveTab(layout, id, "right");
    return { layout };
  });

  for (const id of split.rightBottom) if (id.startsWith("data:")) P.moved.set(id, "right");
  setFolded("right", false);
  setOn("right", pick);
  saveLayout();
  draw();
}

/// The menu of any tab (fixed or opened): split/dock actions on desktop, plus
/// file and close actions for opened tabs.
export function tabMenu(e: MouseEvent, id: string) {
  const t = paneModel.getState().tabs.find(x => x.id === id);
  const items: MenuItem[] = [];
  const d = dockOf(id), split = docked();
  const wide = !paneModel.getState().narrow && !onPhone();

  if (wide) {
    if (d !== "right") {
      items.push({ label: split.rightBottom.length ? "Dock at top right" : "Dock on the right", on: () => sendTabToDock(id, "right") });
    }
    if (d === "right" && split.right.length >= 2 && split.rightBottom.length === 0) {
      items.push({ label: "Split down", on: () => sendTabToDock(id, "rightBottom") });
    } else if (d !== "rightBottom" && split.right.length > 0 && !(d === "right" && split.right.length < 2)) {
      items.push({ label: "Dock at bottom right", on: () => sendTabToDock(id, "rightBottom") });
    }
    if (d !== "bottom") {
      items.push({ label: "Dock below conversation", on: () => sendTabToDock(id, "bottom") });
    }
    if ((d === "right" || d === "rightBottom") && split.rightBottom.length > 0) {
      items.push({ label: "Merge right panes", on: mergeRightDocks });
    }
  }

  if (t) {
    const note = (text: string) => noteTab(t, text);
    if (t.kind === "session" && t.splitSession) {
      const splitSess = t.splitSession;
      items.push({ label: "Open in main pane", on: () => {
        closeTab(t.id);
        openSession({
          ...splitSess, doing: null, started_at: 0, last_activity: 0, question: null, assistant: false, persona: null,
        });
      } });
    }
    const path = t.kind === "text" ? t.rel : t.path;
    if (t.kind === "text" && t.rel && hasPreview(t.rel) && !t.text?.binary) items.push({ label: t.preview?.active ? "Source" : "Preview", on: () => { focusTab(t.id); if (t.preview?.active) void togglePreview(t); else previewTab(t); } });
    if (path) items.push({ label: "Copy path", on: () => void writeClipboard(path) });

    if (t.kind === "text" && t.rel) {
      const rel = t.rel;
      items.push({ label: "Save", on: () => saveWorkFile(rel, note, t.root ?? paneRoot()) });
    } else if (t.path && P.session) {
      const { machine_id, id: session } = P.session, file = t.path;
      items.push({ label: "Save", on: () => saveFile("agent_file_save", { machineId: machine_id, path: file, session }, note) });
    }

    items.push({ label: "Close", on: () => closeTab(t.id) });
  }

  if (!items.length) return;
  e.preventDefault();
  openMenu(e, t?.name ?? paneTabItem(id).name, items);
}

/// A click on tab `id` in dock `d`: shows it, unless it ends a drag.
export function pickTab(d: Dock, id: string) {
  if (P.dragged) return;
  showTab(d, id);
}

/// Moves a dock's tabs to the opposite area (`right` <-> `bottom`, or `rightBottom` -> `bottom`).
export function moveDock(d: Dock) {
  if (d === "rightBottom") {
    const split = docked(), on = paneModel.getState().on.rightBottom;
    if (!split.rightBottom.length) return;
    paneModel.setState(s => {
      let layout = s.layout;
      for (const id of split.rightBottom) layout = moveTab(layout, id, "bottom");
      return { layout };
    });
    for (const id of split.rightBottom) if (id.startsWith("data:")) P.moved.set(id, "bottom");
    setFolded("bottom", false);
    setOn("bottom", split.rightBottom.includes(on) ? on : split.rightBottom[0]);
    saveLayout();
    draw();
    return;
  }

  const to: Dock = d === "right" ? "bottom" : "right", on = paneModel.getState().on[d];
  const customDock = to !== defaultPaneDock();
  // Moving the whole pane also places tabs that only appear in other sessions.
  paneModel.setState(s => {
    if (to === "bottom") return { layout: { ...s.layout, dock: "bottom", customDock, tabs: {} } };
    const keptRightBottom = Object.fromEntries(Object.entries(s.layout.tabs).filter(([, dock]) => dock === "rightBottom"));
    return { layout: { ...s.layout, dock: "right", customDock, tabs: keptRightBottom } };
  });
  if (to === "bottom") P.moved.clear();
  else for (const [id, dock] of P.moved) if (dock === "bottom") P.moved.delete(id);
  setFolded(to, false);
  setOn(to, on);
  saveLayout();
  draw();
}

/// Folds dock `d` to its strip, or unfolds it.
export function foldDock(d: Dock, folded: boolean) {
  setFolded(d, folded);
  saveLayout();
  draw();
}
