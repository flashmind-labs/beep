// Where the pane's docks sit and how big they are: the split of tabs
// between them, zoom, ctrl-tab between tabs, and the dividers. The dock
// components (dock-view.tsx) draw from the model kept here.
import { createRef, type RefObject } from "react";
import { flushSync } from "react-dom";
import { createStore } from "zustand";
import { refreshTopicSubscriptions } from "../../ui/mesh-events.ts";
import { onPhone } from "../../ui/platform.ts";
import { type Box, type Dock, DOCKS, DEFAULT_LAYOUT, FILES, CHANGES, ARTS, RUNNING, SUBS, DEVICE, moveTab, paneSize, type PaneLayout, reorderTabIds, SIDE_BY_SIDE_MIN, splitTabs, withFolded, withTabOrder } from "../../stores/agentpane/media-state.ts";
import type { PaneTabItem } from "./tabs-view.tsx";
import type { SubagentRow } from "./subagents-view.tsx";
import type { WorktreeMenuModel } from "./worktree-view.tsx";
import { P, type MediaTab } from "../../stores/agentpane/pane-state.ts";

// ----- The pane's place -----

/// The session's shell, the conversation with the bottom dock under it, the right column, and each dock.
export const shellRef = createRef<HTMLDivElement>();
export const mainRef = createRef<HTMLDivElement>();
export const rightRef = createRef<HTMLDivElement>();
export const paneRefs: Record<Dock, RefObject<HTMLElement | null>> = { right: createRef(), rightBottom: createRef(), bottom: createRef() };
/// The strip a folded dock leaves.
export const stripRefs: Record<Dock, RefObject<HTMLElement | null>> = { right: createRef(), rightBottom: createRef(), bottom: createRef() };

export const shell = () => shellRef.current?.isConnected ? shellRef.current : null;
export const main = () => mainRef.current?.isConnected ? mainRef.current : null;
export const rightCol = () => rightRef.current?.isConnected ? rightRef.current : null;
export const paneOf = (d: Dock) => paneRefs[d].current?.isConnected ? paneRefs[d].current : null;

/// The shell's width and height and the conversation column's height, as last read,
/// and the shell the pane's resize watcher follows.
let sized: { shell: HTMLElement; width: number; height: number; shellHeight: number } | null = null;
let watched: HTMLElement | null = null;

/// The pane's resize watcher follows `el` now, or nothing. The same shell
/// keeps its size through a session switch.
export function watchShell(el: HTMLElement | null) {
  if (watched !== el) sized = null;
  watched = el;
}

/// The watcher saw the shell resize: its size is read again.
export function shellResized() {
  sized = null;
}

/// The shell's width and height and the main column's height. Kept until the watcher sees the
/// shell resize, so renders and visibility checks force no layout; read each time
/// while no watcher follows the shell, or while it is hidden, as it can show before
/// the watcher hears of it. Zero without a shell.
export function shellSize(): { width: number; height: number; shellHeight: number } {
  const el = shell();
  if (!el) return { width: 0, height: 0, shellHeight: 0 };
  if (sized?.shell === el && watched === el) return sized;
  const shellHeight = el.clientHeight;
  const size = { shell: el, width: el.clientWidth, height: main()?.clientHeight ?? shellHeight, shellHeight };
  sized = size.width > 0 ? size : null;
  return size;
}

/// The dock holding `node`, if any.
export const dockHolding = (node: Node | null) => DOCKS.find(d => !!node && !!paneOf(d)?.contains(node)) ?? null;

/// Every tab's id, in the order the tab strips show them.
export function tabIds() {
  const { counts, subCount, tabs } = paneModel.getState();
  return [FILES, CHANGES, ...(counts.running ? [RUNNING] : []), ...(counts.artifacts ? [ARTS] : []), ...(subCount ? [SUBS] : []), ...(counts.device ? [DEVICE] : []), ...tabs.map(t => t.id)];
}

/// The width the docks lay out in. A phone never gets a right dock: the phone layout shows one
/// pane at a time, and an unfolded phone keeps the conversation full width with the dock under it.
export function dockWidth(): number {
  if (!shell()) return SIDE_BY_SIDE_MIN;
  return onPhone() || phoneLayout() ? 0 : shellSize().width;
}

const phoneLayout = () => !!shell() && document.body.classList.contains("mobile");

/// Whether the start page still keeps its docks away: the user opened none of them, nor a tab.
const untouched = ({ asked, tabs }: PaneModel) => P.session?.id === "" && !asked && !tabs.length;

/// Whether dock `d` is folded away. The phone layout picks its panes from its own tabs, so none is.
export function isFolded(model: PaneModel, d: Dock): boolean {
  const { layout } = model;
  if (phoneLayout()) return false;
  if (untouched(model)) return true;
  return layout.folded[d] || (d === "rightBottom" && layout.folded.right);
}

/// The tabs in each dock, as the shell's width lets them sit.
export function docked(): Record<Dock, string[]> {
  return splitTabs(paneModel.getState().layout, tabIds(), dockWidth(), P.moved, P.order);
}

/// The dock tab `id` shows in now.
export function dockOf(id: string): Dock {
  const split = docked();
  if (split.bottom.includes(id)) return "bottom";
  if (split.rightBottom.includes(id)) return "rightBottom";
  return "right";
}

// ----- The model the docks draw -----

/// One view in a dock: a fixed tab's, or an opened tab's at its revision.
export type DockView =
  | { kind: "files" | "changes" | "artifacts" | "running" | "subagents" | "device"; hidden: boolean }
  | { kind: "tab"; tab: MediaTab; rev: number; hidden: boolean };

/// What the fixed tabs count: processes and artifacts, and
/// whether a device is there to show. Their owners give them to each draw.
export interface PaneCounts { running: number; artifacts: number; device: boolean }

/// What a dock holds, worked out from the model: its tab strip, the views of
/// its tabs, and the worktree menu in its head while it shows Files or Changes.
export interface DockModel {
  tabs: PaneTabItem[];
  worktrees: WorktreeMenuModel | null;
  views: DockView[];
}

/// Where a dock sits as last laid out.
interface DockPlace {
  /// The pane shows, or only its strip.
  shown: boolean;
  strip: boolean;
  /// Its size along the shell, once it was laid out.
  size: number | null;
}

export type DropIconKind = "right" | "bottom" | "split";

export interface DragTarget {
  key: string;
  to: Dock;
  mode?: "keepTop" | "pushDown";
  insertIndex?: number;
  zone: Box | null;
  icon?: DropIconKind;
  label?: string;
  stripDock?: Dock;
  mark?: { left: number; top: number; height: number };
}

/// A tab being dragged: its strip item, whether its dock shows it, and the
/// target dock or strip slot it would land in.
interface DragModel { item: PaneTabItem; selected: boolean; target: DragTarget | null }

export interface PaneModel {
  /// The tab on screen in each dock: a tab's id, `FILES`, `ARTS` or `SUBS`.
  on: Record<Dock, string>;
  layout: PaneLayout;
  /// The dock zoomed over the whole session by ⇧esc, remembered per session.
  zoom: Dock | null;
  /// The user opened a dock here. The start page shows its docks only then.
  asked: boolean;
  /// The wide layout's fold of the right pane while a narrow window keeps it folded.
  wideFolded: boolean | null;
  /// The session drew on a phone, which shows the conversation first.
  phoneShown: boolean;
  /// The tabs the user opened, in the order they were opened. Replaced, never changed in place.
  tabs: MediaTab[];
  /// The subagents' rows and how many, as the log last drew them.
  subs: SubagentRow[];
  subCount: number;
  /// The tab ids in each dock as last laid out; null until the first layout.
  split: Record<Dock, string[]> | null;
  /// What the fixed tabs count, and whether Changes was made, as the last draw left them.
  counts: PaneCounts;
  changes: boolean;
  /// The working folder has something to show, as Files last read it.
  entries: boolean;
  /// The worktree menu of Files and Changes, as the last draw left it.
  worktrees: WorktreeMenuModel | null;
  places: Record<Dock, DockPlace>;
  narrow: boolean;
  /// The dock (or whole split right column) filling the session now.
  zoomed: Dock | "rightColumn" | null;
  /// The divider being dragged.
  resizing: Dock | null;
  drag: DragModel | null;
  /// On a phone: its tabs, and whether the conversation is the one shown.
  phone: { tabs: { id: string; name: string }[]; selected: string } | null;
  log: boolean;
}

const HIDDEN: DockPlace = { shown: false, strip: false, size: null };

export const paneModel = createStore<PaneModel>(() => ({
  on: { right: FILES, rightBottom: FILES, bottom: FILES }, layout: { ...DEFAULT_LAYOUT }, zoom: null, asked: false, wideFolded: null, phoneShown: false,
  tabs: [], subs: [], subCount: 0, split: null, counts: { running: 0, artifacts: 0, device: false }, changes: false, entries: false, worktrees: null, places: { right: HIDDEN, rightBottom: HIDDEN, bottom: HIDDEN }, narrow: false, zoomed: null, resizing: null, drag: null, phone: null, log: false,
}));

/// Sets part of the model; React draws it with the rest of the event.
export function setPaneModel(change: Partial<PaneModel>) {
  paneModel.setState(change);
}

/// Draws what the model changed now, for a caller that measures or focuses what it draws next.
export function drawPaneNow() {
  flushSync(() => {});
}

/// The tabs the user opened. They live in the pane's model, which draws them.
export const openTabs = () => paneModel.getState().tabs;

/// Shows tab `id` in dock `d` at the next draw.
export function setOn(d: Dock, id: string) {
  paneModel.setState(s => ({ on: { ...s.on, [d]: id } }));
}

/// Folds dock `d` to its strip, or shows it, at the next draw.
export function setHidden(d: Dock, folded: boolean) {
  paneModel.setState(s => ({ layout: withFolded(s.layout, d, folded) }));
}

export function moveTabToDock(id: string, to: Dock, insertIndex?: number) {
  const split = docked(), from = dockOf(id);
  const promote = from === "right" && to !== "right" && split.right.filter(x => x !== id).length === 0 && split.rightBottom.length > 0;
  const promotedOn = paneModel.getState().on.rightBottom;
  const ordered = insertIndex !== undefined ? reorderTabIds(split[to], id, insertIndex) : null;

  paneModel.setState(s => {
    let layout = moveTab(s.layout, id, to);
    if (promote) for (const rbId of split.rightBottom) layout = moveTab(layout, rbId, "right");
    if (ordered) layout = withTabOrder(layout, ordered);
    return { layout };
  });

  if (id.startsWith("data:")) P.moved.set(id, to);
  if (promote) {
    for (const rbId of split.rightBottom) if (rbId.startsWith("data:")) P.moved.set(rbId, "right");
    setOn("right", split.rightBottom.includes(promotedOn) ? promotedOn : split.rightBottom[0] ?? FILES);
  }
  if (ordered) {
    const set = new Set(ordered);
    P.order = [...P.order.filter(x => !set.has(x)), ...ordered];
  }
}

/// Lays the docks out for the shell's size: which show, their size,
/// folded or not. A dock with no tabs goes, and a folded one leaves its strip, except on a start page not touched yet.
let paneWasShown = false;

export function place(extra: Partial<PaneModel> = {}) {
  const el = shell(), box = main();
  if (!extra.split && !paneModel.getState().split) return;
  const split = extra.split ?? docked();
  if (!el || !box) { setPaneModel({ ...extra, split }); return; }
  const { width, height, shellHeight } = shellSize();
  const narrow = dockWidth() < SIDE_BY_SIDE_MIN;
  const over = foldNarrow();
  const model = paneModel.getState(), { layout, zoom: zoomedDock } = model;
  const strips = !untouched(model);
  const priorPlaces = paneModel.getState().places;
  const places = { ...priorPlaces };
  const rightTabs = [...split.right, ...split.rightBottom];
  let placesChanged = false;

  for (const d of DOCKS) {
    let has = false, shown = false, strip = false, total = height;
    if (d === "right") {
      has = !!P.session && rightTabs.length > 0;
      shown = has && !isFolded(model, d);
      strip = has && !shown && strips;
      total = width;
    } else if (d === "rightBottom") {
      const colShown = !!P.session && rightTabs.length > 0 && !isFolded(model, "right");
      has = colShown && split.rightBottom.length > 0;
      shown = has && !isFolded(model, d);
      strip = has && !shown;
      total = shellHeight;
    } else {
      has = !!P.session && split.bottom.length > 0;
      shown = has && !isFolded(model, d);
      strip = has && !shown && strips;
      total = height;
    }
    const size = shown ? paneSize(d, layout[d], total) : priorPlaces[d].size;
    const prev = priorPlaces[d];
    if (prev.shown !== shown || prev.strip !== strip || prev.size !== size) {
      places[d] = { shown, strip, size };
      placesChanged = true;
    }
  }

  const shown = DOCKS.some(d => places[d].shown);
  // A zoomed dock that folded, emptied or moved away ends the zoom.
  const zoom = zoomedDock && places[zoomedDock].shown ? zoomedDock : null;
  // On a narrow window the right pane, when open, covers the conversation.
  const narrowOver = over && places.right.shown;
  const zoomed: Dock | "rightColumn" | null = narrowOver && !zoom ? (places.rightBottom.shown ? "rightColumn" : "right") : zoom;
  const priorSplit = paneModel.getState().split;
  const sameSplit = priorSplit && DOCKS.every(d => priorSplit[d].length === split[d].length && priorSplit[d].every((id, i) => id === split[d][i]));
  setPaneModel({ ...extra, split: sameSplit ? priorSplit : split, places: placesChanged ? places : priorPlaces, zoom, narrow, zoomed });
  if (shown && !paneWasShown) queueMicrotask(() => window.dispatchEvent(new Event("agent-pane-shown")));
  paneWasShown = shown;
  refreshTopicSubscriptions();
}

/// A window too narrow for the conversation beside the right pane folds that pane to its
/// strip, keeping the wide layout's choice to put back once it is wide again. True while
/// the window is that narrow; a phone, which has no right pane, never is.
export function foldNarrow(): boolean {
  const width = dockWidth(), over = width > 0 && width < SIDE_BY_SIDE_MIN;
  const { layout, wideFolded } = paneModel.getState();
  if (over && wideFolded === null) paneModel.setState({ wideFolded: layout.folded.right, layout: withFolded(layout, "right", true) });
  else if (!over && wideFolded !== null) paneModel.setState({ layout: withFolded(layout, "right", wideFolded), wideFolded: null });

  return over;
}

/// The docks on screen now, as last laid out.
export function shownDocks(): Dock[] {
  const { split, places } = paneModel.getState();
  return split ? DOCKS.filter(d => places[d].shown && !!paneOf(d)) : [];
}
