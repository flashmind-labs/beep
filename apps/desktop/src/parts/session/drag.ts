// Dragging a session pane's tab to reorder within a strip, split the right
// column into top and bottom panes, or dock below the conversation / on the
// right. The ghost, drop zone and strip insertion bar are drawn by
// dock-view.tsx from the pane's model.
import { createRef } from "react";
import { type Box, type Dock, DOCKS, DROP_BAND, moveTab, paneSize, SIDE_BY_SIDE_MIN } from "../../stores/agentpane/media-state.ts";
import { saveLayout } from "./pane-memory.ts";
import { DRAG_START, P, redraw } from "../../stores/agentpane/pane-state.ts";
import { paneTabItem } from "./pane-tabs.ts";
import { type DragTarget, docked, dockOf, drawPaneNow, main, moveTabToDock, paneModel, paneOf, rightCol, setOn, setPaneModel, shell, stripRefs } from "./media-layout.ts";

/// Where a tab drag stands: the tab, where the pointer went down, whether it
/// moved far enough to drag, and the target it would land in.
interface TabDrag {
  id: string;
  tab: HTMLElement;
  pointer: number;
  x: number;
  y: number;
  ghost: boolean;
  target: DragTarget | null;
}

export let drag: TabDrag | null = null;

/// The dragged tab's ghost, while it shows.
export const ghostRef = createRef<HTMLButtonElement>();

/// The pointer went down on tab `id`, whose button is `tab`.
export function tabDown(e: PointerEvent, id: string, tab: HTMLElement) {
  if (e.button !== 0 || drag) return;
  drag = { id, tab, pointer: e.pointerId, x: e.clientX, y: e.clientY, ghost: false, target: null };
  tab.setPointerCapture(e.pointerId);
  tab.addEventListener("pointermove", tabMove);
  tab.addEventListener("pointerup", tabUp);
  tab.addEventListener("pointercancel", endDrag);
  tab.addEventListener("lostpointercapture", endDrag);
}

function tabMove(e: PointerEvent) {
  const d = drag, el = shell();
  if (!d || e.pointerId !== d.pointer || !el) return;

  if (!d.ghost) {
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < DRAG_START) return;
    d.ghost = true;
    setPaneModel({ drag: { item: paneTabItem(d.id), selected: paneModel.getState().on[dockOf(d.id)] === d.id, target: null } });
    drawPaneNow();
    document.addEventListener("keydown", dragKey, true);
  }

  ghostRef.current?.style.setProperty("--x", `${e.clientX + 8}px`);
  ghostRef.current?.style.setProperty("--y", `${e.clientY + 6}px`);
  d.target = resolveTarget(e.clientX, e.clientY, d.id);
  showDropTarget(d.target);
}

function relBox(shellBox: Box, r: Box): Box {
  return { left: r.left - shellBox.left, top: r.top - shellBox.top, width: r.width, height: r.height };
}

function previewBox(to: Dock, shellBox: Box, mainBox: Box): Box {
  const { places, layout } = paneModel.getState();
  const pane = paneOf(to);
  if (pane && places[to].shown) return relBox(shellBox, (pane.firstElementChild ?? pane).getBoundingClientRect());
  if (to === "right") {
    const w = paneSize("right", layout.right, shellBox.width);
    return { left: shellBox.width - w, top: 0, width: w, height: shellBox.height };
  }
  if (to === "rightBottom") {
    const col = rightCol()?.getBoundingClientRect();
    const w = col ? col.width : paneSize("right", layout.right, shellBox.width);
    const left = col ? col.left - shellBox.left : shellBox.width - w;
    const hgt = paneSize("rightBottom", layout.rightBottom, col ? col.height : shellBox.height);
    return { left, top: shellBox.height - hgt, width: w, height: hgt };
  }
  const hgt = paneSize("bottom", layout.bottom, mainBox.height);
  return { left: mainBox.left - shellBox.left, top: mainBox.top + mainBox.height - shellBox.top - hgt, width: mainBox.width, height: hgt };
}

function resolveTarget(x: number, y: number, id: string): DragTarget | null {
  const el = shell(), box = main();
  if (!el || !box) return null;
  const s = el.getBoundingClientRect();
  if (x < s.left || x > s.right || y < s.top || y > s.bottom) return null;

  const sideBySide = el.clientWidth >= SIDE_BY_SIDE_MIN;
  const split = docked(), from = dockOf(id), fromTabs = split[from];
  const { places, layout } = paneModel.getState();
  const at = document.elementFromPoint(x, y);

  // 1. Over a dock's tab header: reorder within the strip or insert at pointer index.
  const head = at instanceof Element ? at.closest<HTMLElement>("[data-strip-dock]") : null;
  const stripDock = head?.dataset.stripDock as Dock | undefined;
  if (head && stripDock) {
    const strip = head.querySelector<HTMLElement>(".agtabs");
    const buttons = strip ? [...strip.querySelectorAll<HTMLElement>("[data-mtab]")] : [];
    const sr = (strip ?? head).getBoundingClientRect();
    let index = buttons.length;
    let markX = sr.left + 2;
    for (let i = 0; i < buttons.length; i++) {
      const br = buttons[i].getBoundingClientRect();
      if (x < br.left + br.width / 2) {
        index = i;
        markX = br.left - 1;
        break;
      }
      markX = br.right + 1;
    }
    if (stripDock === from) {
      const oldIdx = fromTabs.indexOf(id);
      if (oldIdx >= 0 && (index === oldIdx || index === oldIdx + 1)) return null;
    }
    const hr = head.getBoundingClientRect();
    return {
      key: `strip:${stripDock}:${index}`,
      to: stripDock,
      insertIndex: index,
      zone: null,
      stripDock: stripDock !== from ? stripDock : undefined,
      mark: { left: Math.round(markX - s.left), top: Math.round(hr.top - s.top + 4), height: Math.max(12, Math.round(hr.height - 8)) },
    };
  }

  // 2. Over a folded dock strip.
  const m = box.getBoundingClientRect();
  const overStrip = DOCKS.find(dock => !!at && !!stripRefs[dock].current?.contains(at));
  if (overStrip && (overStrip !== from || !places[overStrip].shown)) {
    return {
      key: `fold:${overStrip}`,
      to: overStrip,
      zone: previewBox(overStrip, s, m),
      icon: overStrip === "bottom" ? "bottom" : overStrip === "rightBottom" ? "split" : "right",
      label: overStrip === "bottom" ? "Dock below conversation" : overStrip === "rightBottom" ? "Dock at bottom right" : "Dock on the right",
    };
  }

  // 3. Over an open dock pane body.
  const overPane = DOCKS.find(dock => places[dock].shown && !!at && !!paneOf(dock)?.contains(at));
  if (overPane) {
    const pane = paneOf(overPane)!;
    const pr = (pane.firstElementChild ?? pane).getBoundingClientRect();
    const relY = (y - pr.top) / Math.max(1, pr.height);
    const rightSplit = places.right.shown && places.rightBottom.shown;
    const splitBottom: DragTarget = {
      key: "split:rightBottom",
      to: "rightBottom",
      zone: relBox(s, { left: pr.left, top: pr.top + pr.height / 2, width: pr.width, height: pr.height / 2 }),
      icon: "split",
      label: "Split at bottom right",
    };

    if (overPane === "right" && sideBySide) {
      if (!rightSplit) {
        if (from === "right" && fromTabs.length >= 2) {
          if (relY >= 0.45) {
            return splitBottom;
          }
          return {
            key: "split:keepTop",
            to: "right",
            mode: "keepTop",
            zone: relBox(s, { left: pr.left, top: pr.top, width: pr.width, height: pr.height / 2 }),
            icon: "right",
            label: "Keep on top, split rest down",
          };
        }
        if (from !== "right") {
          if (relY < 0.28) {
            return {
              key: "split:pushDown",
              to: "right",
              mode: "pushDown",
              zone: relBox(s, { left: pr.left, top: pr.top, width: pr.width, height: pr.height / 2 }),
              icon: "right",
              label: "Split at top right",
            };
          }
          if (relY > 0.72) {
            return splitBottom;
          }
          return { key: "zone:right", to: "right", zone: relBox(s, pr), icon: "right", label: "Dock on the right" };
        }
      } else if (from !== "right") {
        return { key: "zone:right", to: "right", zone: relBox(s, pr), icon: "right", label: "Dock at top right" };
      }
      return null;
    }

    if (overPane === "rightBottom" && from !== "rightBottom") {
      return { key: "zone:rightBottom", to: "rightBottom", zone: relBox(s, pr), icon: "split", label: "Dock at bottom right" };
    }
    if (overPane === "bottom" && from !== "bottom") {
      return { key: "zone:bottom", to: "bottom", zone: relBox(s, pr), icon: "bottom", label: "Dock below conversation" };
    }
    return null;
  }

  // 4. Right edge when no right pane is open, or lower area of conversation.
  const toRight = s.right - x, toBottom = s.bottom - y;
  const inRightEdge = !places.right.shown && sideBySide && toRight <= Math.max(DROP_BAND, s.width / 5);
  const inBottomEdge = toBottom <= Math.max(DROP_BAND, s.height / 5);
  if (inRightEdge && (!inBottomEdge || toRight / s.width < toBottom / s.height) && from !== "right") {
    const w = paneSize("right", layout.right, s.width);
    return { key: "zone:right", to: "right", zone: { left: s.width - w, top: 0, width: w, height: s.height }, icon: "right", label: "Dock on the right" };
  }

  const conv = document.getElementById("agconv")?.getBoundingClientRect() ?? m;
  if (x >= m.left && x <= m.right && (y >= conv.top + conv.height * 0.35 || inBottomEdge) && (from !== "bottom" || !places.bottom.shown)) {
    return { key: "zone:bottom", to: "bottom", zone: previewBox("bottom", s, m), icon: "bottom", label: "Dock below conversation" };
  }

  return null;
}

function showDropTarget(target: DragTarget | null) {
  const now = paneModel.getState().drag;
  if (!now) return;
  if ((now.target?.key ?? null) === (target?.key ?? null) && !target?.mark) return;
  paneModel.setState({ drag: { ...now, target } });
}

function tabUp(e: PointerEvent) {
  const d = drag;
  if (!d || e.pointerId !== d.pointer) return;
  const target = d.ghost ? d.target : null;
  endDrag();
  if (target) applyDrop(d.id, target);
}

function dragKey(e: KeyboardEvent) {
  if (e.key !== "Escape") return;
  e.preventDefault();
  e.stopPropagation();
  endDrag();
}

function endDrag() {
  const d = drag;
  if (!d) return;
  drag = null;
  d.tab.removeEventListener("pointermove", tabMove);
  d.tab.removeEventListener("pointerup", tabUp);
  d.tab.removeEventListener("pointercancel", endDrag);
  d.tab.removeEventListener("lostpointercapture", endDrag);
  if (d.tab.hasPointerCapture(d.pointer)) d.tab.releasePointerCapture(d.pointer);
  document.removeEventListener("keydown", dragKey, true);
  if (!d.ghost) return;
  paneModel.setState({ drag: null });
  // The click that ends a drag does not pick the tab.
  P.dragged = true;
  setTimeout(() => { P.dragged = false; }, 0);
  // What changed while it dragged.
  redraw();
}

function applyDrop(id: string, target: DragTarget) {
  const split = docked(), from = dockOf(id);

  if (target.mode === "keepTop" && from === "right" && split.right.length >= 2) {
    const others = split.right.filter(x => x !== id);
    paneModel.setState(s => {
      let layout = moveTab(s.layout, id, "right");
      for (const other of others) layout = moveTab(layout, other, "rightBottom");
      return { layout };
    });
    if (id.startsWith("data:")) P.moved.set(id, "right");
    for (const other of others) if (other.startsWith("data:")) P.moved.set(other, "rightBottom");
    setOn("right", id);
    setOn("rightBottom", others[0]);
    saveLayout();
    redraw();
    return;
  }

  if (target.mode === "pushDown" && from !== "right" && split.right.length > 0) {
    const pushed = [...split.right];
    const priorOn = paneModel.getState().on.right;
    paneModel.setState(s => {
      let layout = s.layout;
      for (const rId of pushed) layout = moveTab(layout, rId, "rightBottom");
      layout = moveTab(layout, id, "right");
      return { layout };
    });
    for (const rId of pushed) if (rId.startsWith("data:")) P.moved.set(rId, "rightBottom");
    if (id.startsWith("data:")) P.moved.set(id, "right");
    setOn("right", id);
    setOn("rightBottom", pushed.includes(priorOn) ? priorOn : pushed[0]);
    saveLayout();
    redraw();
    return;
  }

  const to = target.to;
  moveTabToDock(id, to, target.insertIndex);
  if (paneModel.getState().wideFolded !== null && (to === "right" || to === "rightBottom")) {
    paneModel.setState({ wideFolded: false });
  }
  saveLayout();
  setOn(to, id);
  redraw();
}
