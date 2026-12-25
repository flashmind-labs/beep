// The command center window as one React tree: the sidebar, the header, Home,
// the pane and the pages. Modules draw into named places of it and reach its
// elements through `windowHost`.
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createStore, useStore } from "zustand";
import { dragHandle } from "../../ui/drag.ts";
import { WINDOWS, isMobile, onPhone } from "../../ui/platform.ts";
import { SIDEBAR, WidthGrip } from "../../ui/width-grip.tsx";
import { onStorageChange } from "../../ui/storage.ts";
import { readWindowPreference, windowPreferenceKey, writeWindowPreference } from "../../ui/window-layout.ts";
import { HazeArt } from "../../ui/painted-art.tsx";
import type { ViewName } from "../../stores/center/state.ts";

/// The places of the window that modules fill.
export type ShellPart = "sidebar" | "mobile-back" | "project-back" | "title" | "date" | "scope" | "tools" | "usage" | "notices"
  | "mobile-settings" | "home" | "home-composer" | "voice" | "pages" | "mobile-tabs" | "palette" | "rail" | "timeline";

interface Shell {
  /// The view showing; null before the first.
  view: ViewName | null;
  /// True when Timeline has a session open in the live pane beside/below it.
  timelineHasSession: boolean;
  /// Layout split between the horizontal Timeline card and the live session pane.
  timelineSplit: "bottom" | "right";
  parts: Partial<Record<ShellPart, ReactNode>>;
  side: Side;
}

/// What takes the sidebar's place: a project's sessions while one of them shows.
export type Rail = { kind: "project"; project: string };

/// The sidebar: folded to its icons or hidden altogether by the user, and the rail that takes its
/// place, unless the user unfolded the sidebar there; `over` lays the sidebar on top of the rail.
interface Side { collapsed: boolean; hidden: boolean; rail: Rail | null; railHidden: boolean; over: boolean }

const SIDE_HIDDEN_KEY = "beep.sideHidden";

function loadSideHidden(): boolean {
  try { return readWindowPreference(SIDE_HIDDEN_KEY) === "1"; } catch { return false; }
}

function saveSideHidden(hidden: boolean) {
  try { writeWindowPreference(SIDE_HIDDEN_KEY, hidden ? "1" : "0"); } catch { /* kept for this launch only */ }
}

const sameRail = (a: Rail | null, b: Rail | null) =>
  a ? b !== null && a.project === b.project : !b;

/// The project whose sessions the rail shows, if any.
export const railProject = (rail: Rail | null) => rail?.project ?? null;

export const shell = createStore<Shell>(() => ({ view: null, timelineHasSession: false, timelineSplit: "bottom", parts: { title: "Home" }, side: { collapsed: false, hidden: loadSideHidden(), rail: null, railHidden: false, over: false } }));

onStorageChange(key => {
  if (key !== null && key !== windowPreferenceKey(SIDE_HIDDEN_KEY) && key !== SIDE_HIDDEN_KEY) return;
  const hidden = loadSideHidden();
  if (shell.getState().side.hidden !== hidden) {
    shell.setState(({ side }) => ({ side: { ...side, hidden, over: false } }));
  }
});

/// Whether the sidebar shows only its icons, as the user left it. Beside a project's session the
/// sidebar and the project's sessions take turns in its full column, so the session stays put.
export const sideCollapsed = ({ collapsed, rail }: Side) => !rail && collapsed;

/// The sidebar's toggle: unhides the left column when hidden, beside a rail lays the sidebar over
/// it or takes it away, beside one standing aside shows the rail again, elsewhere folds the sidebar.
export function toggleSide() {
  if (shell.getState().side.hidden) {
    shell.setState(({ side }) => ({ side: { ...side, hidden: false, over: false } }));
    saveSideHidden(false);
    return;
  }

  shell.setState(({ side }) => ({
    side: !side.rail ? { ...side, collapsed: !side.collapsed }
      : side.railHidden ? { ...side, railHidden: false, over: false }
      : { ...side, over: !side.over },
  }));
}

/// Hides the left column altogether, or brings it back as it was (`⇧⌘E`).
export function toggleSideHidden() {
  const next = !shell.getState().side.hidden;
  shell.setState(({ side }) => ({ side: { ...side, hidden: next, over: false } }));
  saveSideHidden(next);
}

export function SideIcon() {
  return <span><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M9 4v16" /></svg></span>;
}

/// Esc beside a rail: the sidebar laid over it goes. False when there is no such step left.
export function stepOutOfRail(): boolean {
  const { side } = shell.getState();
  if (!side.over) return false;
  shell.setState({ side: { ...side, over: false } });
  return true;
}

/// Takes the sidebar laid over a rail away, as going to another page or clicking beside it does.
export function closeSideOver() {
  if (shell.getState().side.over) shell.setState(({ side }) => ({ side: { ...side, over: false } }));
}

/// Shows `rail` in place of the sidebar, or the sidebar again. Opening a session from elsewhere
/// shows its rail again.
export function setRail(rail: Rail | null) {
  shell.setState(now => sameRail(now.side.rail, rail) ? now : {
    side: { ...now.side, rail, railHidden: !!rail && !!now.side.rail && now.side.railHidden, over: false },
  });
}

/// Shows the sidebar again in place of the rail, until one of its sessions opens.
export function hideRail() {
  shell.setState(({ side }) => ({ side: { ...side, railHidden: true } }));
}

/// The window's elements other modules work in.
type Host = "side" | "main" | "top" | "home-box" | "view" | "pane-box" | "usage" | "bell";
const hosts = new Map<Host, HTMLElement>();
const keep = (name: Host) => (el: HTMLElement | null) => { if (el) hosts.set(name, el); else hosts.delete(name); };
const refs = {
  side: keep("side"), main: keep("main"), top: keep("top"), homeBox: keep("home-box"), view: keep("view"),
  paneBox: (el: HTMLElement | null) => { keep("pane-box")(el); adoptBar(el); }, usage: keep("usage"), bell: keep("bell"),
};

/// Moves the page's static `#bar` into the pane box. The bar's modules hold it from
/// before the window renders, so it stays the same element.
function adoptBar(box: HTMLElement | null) {
  const bar = document.getElementById("bar");
  if (box && bar && bar.parentElement !== box) box.append(bar);
}

/// Element `name` of the window. The window renders before any module asks.
export function windowHost(name: Host): HTMLElement {
  const host = hosts.get(name);
  if (!host) throw new Error(`The window has no ${name}`);
  return host;
}

function SideEffects() {
  const side = useStore(shell, s => s.side);
  const view = useStore(shell, s => s.view);
  const timelineSplit = useStore(shell, s => s.timelineSplit);
  const collapsed = sideCollapsed(side), rail = !!side.rail && !side.railHidden, over = rail && side.over, hidden = side.hidden;

  useLayoutEffect(() => {
    const win = hosts.get("side")?.parentElement;
    win?.classList.toggle("side-hidden", hidden);
    win?.classList.toggle("side-collapsed", !hidden && collapsed);
    win?.classList.toggle("rail-on", rail);
    win?.classList.toggle("side-over", !hidden && over);
  }, [hidden, collapsed, rail, over]);

  useLayoutEffect(() => {
    const main = hosts.get("main");
    if (!main) return;
    if (view === "timeline") main.dataset.timeline = timelineSplit;
    else delete main.dataset.timeline;
  }, [view, timelineSplit]);

  // A click beside the sidebar laid over the rail takes it away. The session's bar is the page's
  // own element moved in (`adoptBar`), outside React's tree, so the listener is the DOM's.
  useEffect(() => {
    const main = hosts.get("main");
    if (!over || !main) return;

    main.addEventListener("pointerdown", closeSideOver);
    return () => main.removeEventListener("pointerdown", closeSideOver);
  }, [over]);

  return null;
}

function PartSlot({ name }: { name: ShellPart }) {
  return useStore(shell, s => s.parts[name] ?? null);
}

function HiddenPartSpan({ name, id, className, spanRef }: { name: ShellPart; id: string; className: string; spanRef: (el: HTMLElement | null) => void }) {
  const part = useStore(shell, s => s.parts[name]);
  return <span id={id} className={className} hidden={part == null} ref={spanRef}>{part}</span>;
}

function SideAside() {
  const sidebar = useStore(shell, s => s.parts.sidebar);
  const inert = useStore(shell, s => s.side.hidden || (!!s.side.rail && !s.side.railHidden && !s.side.over));
  return <aside className="cc-side" id="side" ref={refs.side} inert={inert}>{sidebar && <HazeArt />}{sidebar}</aside>;
}

function RailAside() {
  const railKind = useStore(shell, s => s.side.rail?.kind ?? null);
  const inert = useStore(shell, s => s.side.hidden || !(!!s.side.rail && !s.side.railHidden) || s.side.over);
  const content = useStore(shell, s => s.parts.rail);
  return <aside className="cc-rail pj-list" id="rail" aria-label="Project sessions" hidden={!railKind} inert={inert}>{railKind && content}</aside>;
}

function SideShow({ place }: { place: "top" | "agent" }) {
  const hidden = useStore(shell, s => s.side.hidden);
  const rail = useStore(shell, s => !!s.side.rail && !s.side.railHidden);
  if (!hidden) return null;
  const label = rail ? "Show the project's sessions" : "Show sidebar";
  const key = WINDOWS ? "Ctrl+Shift+E" : "⇧⌘E";
  return <button type="button" className={`cc-side-toggle cc-side-show in-${place}`} title={`${label} (${key})`} aria-label={label} aria-expanded={false} onClick={toggleSideHidden}><SideIcon /></button>;
}

function HomeBox() {
  const hidden = useStore(shell, s => s.view !== null && s.view !== "home");
  // A desktop window does not open on Home, so Home stays out until it is asked for.
  const waiting = useStore(shell, s => s.view === null) && !onPhone() && !isMobile();
  const home = useStore(shell, s => s.parts.home);
  const composer = useStore(shell, s => s.parts["home-composer"]);
  return <div className="cc-box" id="home-box" hidden={hidden} ref={refs.homeBox}>
    <div className="cc-view" id="view" ref={refs.view}>{!waiting && home}</div>
    {!waiting && composer}
  </div>;
}

const TIMELINE_SPLIT_PREF = {
  bottom: { property: "--tline-pane-h", key: "beep.timelinePaneHeight", min: 20, max: 80, initial: 54 },
  right: { property: "--tline-pane-w", key: "beep.timelinePaneWidth", min: 24, max: 72, initial: 44 },
} as const;

function clampSplitPct(mode: "bottom" | "right", raw: number | string | null): number {
  const spec = TIMELINE_SPLIT_PREF[mode];
  const n = Number(raw);
  if (raw === null || raw === "" || !Number.isFinite(n)) return spec.initial;
  return Math.round(Math.min(spec.max, Math.max(spec.min, n)));
}

function loadSplitPct(mode: "bottom" | "right"): number {
  try { return clampSplitPct(mode, readWindowPreference(TIMELINE_SPLIT_PREF[mode].key)); } catch { return TIMELINE_SPLIT_PREF[mode].initial; }
}

function saveSplitPct(mode: "bottom" | "right", pct: number) {
  try { writeWindowPreference(TIMELINE_SPLIT_PREF[mode].key, String(pct)); } catch { /* kept for this launch only */ }
}

function TimelineDivider() {
  const on = useStore(shell, s => s.view === "timeline");
  const split = useStore(shell, s => s.timelineSplit);
  const divRef = useRef<HTMLDivElement>(null);
  const [bottomPct, setBottomPct] = useState(() => loadSplitPct("bottom"));
  const [rightPct, setRightPct] = useState(() => loadSplitPct("right"));
  const pct = split === "bottom" ? bottomPct : rightPct;
  const current = useRef(pct);
  current.current = pct;
  const splitRef = useRef(split);
  splitRef.current = split;
  const spec = TIMELINE_SPLIT_PREF[split];

  useLayoutEffect(() => {
    const parent = divRef.current?.parentElement;
    if (!parent || !on) return;
    parent.style.setProperty(TIMELINE_SPLIT_PREF.bottom.property, `${bottomPct}%`);
    parent.style.setProperty(TIMELINE_SPLIT_PREF.right.property, `${rightPct}%`);
  }, [on, bottomPct, rightPct]);

  useEffect(() => {
    const el = divRef.current, parent = el?.parentElement;
    if (!on || !el || !parent) return;
    dragHandle(el, e => {
      const mode = splitRef.current;
      const vertical = mode === "bottom";
      const from = vertical ? e.clientY : e.clientX;
      const topH = vertical ? (parent.querySelector<HTMLElement>(".cc-top")?.offsetHeight ?? 0) : 0;
      const total = Math.max(1, (vertical ? parent.clientHeight - topH : parent.clientWidth) - (vertical ? el.offsetHeight : el.offsetWidth));
      const startPx = (current.current / 100) * total;
      let last = current.current;
      el.classList.add("active");
      parent.classList.add("resizing");
      return {
        move: ev => {
          const delta = from - (vertical ? ev.clientY : ev.clientX);
          last = clampSplitPct(mode, ((startPx + delta) / total) * 100);
          current.current = last;
          parent.style.setProperty(TIMELINE_SPLIT_PREF[mode].property, `${last}%`);
          el.setAttribute("aria-valuenow", String(last));
        },
        end: () => {
          el.classList.remove("active");
          parent.classList.remove("resizing");
          if (vertical) setBottomPct(last); else setRightPct(last);
          saveSplitPct(mode, last);
        },
      };
    });
  }, [on]);

  if (!on) return null;
  const commit = (next: number) => {
    const clamped = clampSplitPct(split, next);
    if (split === "bottom") setBottomPct(clamped); else setRightPct(clamped);
    saveSplitPct(split, clamped);
  };
  return (
    <div
      ref={divRef}
      className="tline-div"
      id="timeline-divider"
      role="separator"
      aria-orientation={split === "bottom" ? "horizontal" : "vertical"}
      aria-label="Resize conversation panel"
      title="Drag to resize, double-click to reset"
      tabIndex={0}
      aria-valuenow={pct}
      aria-valuemin={spec.min}
      aria-valuemax={spec.max}
      onDoubleClick={() => commit(spec.initial)}
      onKeyDown={e => {
        const step = split === "bottom"
          ? (e.key === "ArrowUp" ? 3 : e.key === "ArrowDown" ? -3 : 0)
          : (e.key === "ArrowLeft" ? 3 : e.key === "ArrowRight" ? -3 : 0);
        if (!step) return;
        e.preventDefault();
        e.stopPropagation();
        commit(pct + step);
      }}
    />
  );
}

function TimelineHost() {
  const on = useStore(shell, s => s.view === "timeline");
  const split = useStore(shell, s => s.timelineSplit);
  const hasSession = useStore(shell, s => s.timelineHasSession);
  const content = useStore(shell, s => s.parts.timeline);
  if (!on) return null;
  return (
    <section
      className={`tline-host split-${split}${hasSession ? " with-pane" : ""}`}
      id="timeline"
      aria-label="Timeline"
    >
      {content}
    </section>
  );
}

function PaneBox() {
  const hidden = useStore(shell, s => s.view !== "pane" && !(s.view === "timeline" && s.timelineHasSession));
  return <div className="cc-box" id="pane-box" hidden={hidden} ref={refs.paneBox} />;
}

export function CenterWindow() {
  return <>
    <SideEffects />
    <SideAside />
    <WidthGrip column={SIDEBAR} id="side-grip" />
    <RailAside />
    <div className="cc-main" id="main" ref={refs.main}>
      <SideShow place="agent" />
      <PartSlot name="project-back" />
      <div className="cc-top" data-tauri-drag-region="" ref={refs.top}>
        <SideShow place="top" />
        <PartSlot name="mobile-back" />
        <h2 data-tauri-drag-region="" id="title"><PartSlot name="title" /></h2>
        <span id="scope"><PartSlot name="scope" /></span>
        <small id="date" data-tauri-drag-region=""><PartSlot name="date" /></small>
        <span className="tools" id="tools"><PartSlot name="tools" /></span>
        <PartSlot name="voice" />
        <HiddenPartSpan name="usage" id="usage" className="us" spanRef={refs.usage} />
        <HiddenPartSpan name="notices" id="bell" className="nt" spanRef={refs.bell} />
        <PartSlot name="mobile-settings" />
      </div>
      <TimelineHost />
      <TimelineDivider />
      <HomeBox />
      <PaneBox />
      <PartSlot name="pages" />
    </div>
    <nav className="mb-tabs" id="mb-tabs" aria-label="Sections"><PartSlot name="mobile-tabs" /></nav>
    <PartSlot name="palette" />
  </>;
}
