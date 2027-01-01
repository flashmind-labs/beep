// The command center window as one React tree: the sidebar, the header, Home,
// the pane and the pages. Modules draw into named places of it and reach its
// elements through `windowHost`.
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { createStore, useStore } from "zustand";
import { dragHandle } from "../../ui/drag.ts";
import { WINDOWS } from "../../ui/platform.ts";
import { SIDEBAR, WidthGrip } from "../../ui/width-grip.tsx";
import { conversationAppearance } from "../../ui/conversation-appearance.ts";
import { onStorageChange } from "../../ui/storage.ts";
import { readWindowPreference, windowPreferenceKey, writeWindowPreference } from "../../ui/window-layout.ts";
import { HazeArt } from "../../ui/painted-art.tsx";
import { cancelSlide, slideColumn } from "../../ui/motion.ts";
import type { ViewName } from "../../stores/center/state.ts";

/// The places of the window that modules fill.
export type ShellPart = "sidebar" | "mobile-back" | "project-back" | "chat-back" | "title" | "date" | "scope" | "tools" | "usage" | "notices"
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

/// What takes the sidebar's place beside a conversation and in a project's own window: the project's sessions.
export type Rail = { kind: "project"; project: string };

/// The left column: the sidebar folded to its icons, hidden altogether by the user, or a rail in its
/// place. With `chatHides`, set in Appearance, a conversation has the window to itself: while `inChat`,
/// the column hides unless the user brought it back, which `inChatShown` keeps until they leave the
/// conversations. Without it the column stays as it is on the other pages.
interface Side { collapsed: boolean; hidden: boolean; rail: Rail | null; inChat: boolean; inChatShown: boolean; chatHides: boolean }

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

export const shell = createStore<Shell>(() => ({ view: null, timelineHasSession: false, timelineSplit: "bottom", parts: { title: "Home" }, side: { collapsed: false, hidden: loadSideHidden(), rail: null, inChat: false, inChatShown: false, chatHides: conversationAppearance.getState().hideSidebar } }));

conversationAppearance.subscribe(({ hideSidebar }, was) => {
  if (hideSidebar !== was.hideSidebar) shell.setState(({ side }) => ({ side: { ...side, chatHides: hideSidebar, inChatShown: false } }));
});

onStorageChange(key => {
  if (key !== null && key !== windowPreferenceKey(SIDE_HIDDEN_KEY) && key !== SIDE_HIDDEN_KEY) return;
  const hidden = loadSideHidden();
  if (shell.getState().side.hidden !== hidden) {
    shell.setState(({ side }) => ({ side: { ...side, hidden } }));
  }
});

/// Whether the left column is hidden on the page showing.
export const sideHidden = ({ hidden, inChat, inChatShown, chatHides }: Side) => inChat && chatHides ? !inChatShown : hidden;

/// Whether the sidebar shows only its icons, as the user left it. Beside a conversation it shows whole or not at all.
export const sideCollapsed = ({ collapsed, rail, inChat }: Side) => !rail && !inChat && collapsed;

/// The sidebar's toggle: unhides the left column when hidden and hides it beside a conversation, else folds or unfolds the sidebar.
export function toggleSide() {
  const { side } = shell.getState();
  if (side.inChat || side.hidden) return toggleSideHidden();

  shell.setState({ side: { ...side, collapsed: !side.collapsed } });
}

/// Hides the left column altogether, or brings it back as it was (`⇧⌘E`). Beside a conversation that has the window to itself, that lasts until the user leaves the conversations.
export function toggleSideHidden() {
  const { side } = shell.getState(), focused = !!document.activeElement?.closest(".cc-side-toggle");
  const own = side.inChat && side.chatHides;
  const next = own ? { ...side, inChatShown: !side.inChatShown } : { ...side, hidden: !side.hidden };
  flushSync(() => shell.setState({ side: next }));
  if (!own) saveSideHidden(next.hidden);

  // The button pressed goes with its column, which may still be sliding out: focus goes on to the one that undoes it.
  if (focused) [...document.querySelectorAll<HTMLElement>(".cc-side-toggle")].find(button => !button.closest("[inert]") && button.checkVisibility())?.focus();
}

export function SideIcon() {
  return <span><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M9 4v16" /></svg></span>;
}

/// Shows `rail` in place of the sidebar, or the sidebar again; `inChat` says a conversation shows beside the sidebar.
export function setRail(rail: Rail | null, inChat: boolean) {
  shell.setState(now => sameRail(now.side.rail, rail) && now.side.inChat === inChat ? now : { side: { ...now.side, rail, inChat, inChatShown: inChat && now.side.inChatShown } });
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
  const collapsed = sideCollapsed(side), rail = !!side.rail, hidden = sideHidden(side);
  const wasInChat = useRef(side.inChat);

  useLayoutEffect(() => {
    const inChatChanged = wasInChat.current !== side.inChat;
    wasInChat.current = side.inChat;
    const sideEl = hosts.get("side"), win = sideEl?.parentElement;
    if (!sideEl || !win) return;
    const draw = () => {
      win.classList.toggle("side-hidden", hidden);
      win.classList.toggle("side-collapsed", !hidden && collapsed);
      win.classList.toggle("rail-on", rail);
    };

    // Entering or leaving a conversation switches layout at once. Only toggling the sidebar slides it.
    if (inChatChanged) {
      cancelSlide();
      return draw();
    }
    if (win.classList.contains("side-hidden") === hidden) return draw();
    // Out goes the column that showed, in comes the one that will.
    const railSlides = hidden ? win.classList.contains("rail-on") : rail;
    slideColumn(railSlides ? win.querySelector<HTMLElement>("#rail") : sideEl, hosts.get("main") ?? null, draw);
  }, [side.inChat, hidden, collapsed, rail]);

  useLayoutEffect(() => {
    const main = hosts.get("main");
    if (!main) return;
    if (view === "timeline") main.dataset.timeline = timelineSplit;
    else delete main.dataset.timeline;
  }, [view, timelineSplit]);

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
  const inert = useStore(shell, s => sideHidden(s.side) || !!s.side.rail);
  return <aside className="cc-side" id="side" ref={refs.side} inert={inert}>{sidebar && <HazeArt />}{sidebar}</aside>;
}

function RailAside() {
  const railKind = useStore(shell, s => s.side.rail?.kind ?? null);
  const inert = useStore(shell, s => sideHidden(s.side) || !s.side.rail);
  const content = useStore(shell, s => s.parts.rail);
  return <aside className="cc-rail pj-list" id="rail" aria-label="Project sessions" hidden={!railKind} inert={inert}>{railKind && content}</aside>;
}

function SideShow() {
  const hidden = useStore(shell, s => sideHidden(s.side));
  if (!hidden) return null;
  const label = "Show sidebar";
  const key = WINDOWS ? "Ctrl+Shift+E" : "⇧⌘E";
  return <button type="button" className="cc-side-toggle cc-side-show" title={`${label} (${key})`} aria-label={label} aria-expanded={false} onClick={toggleSideHidden}><SideIcon /></button>;
}

function HomeBox() {
  const hidden = useStore(shell, s => s.view !== null && s.view !== "home");
  const home = useStore(shell, s => s.parts.home);
  const composer = useStore(shell, s => s.parts["home-composer"]);
  return <div className="cc-box" id="home-box" hidden={hidden} ref={refs.homeBox}>
    <div className="cc-view" id="view" ref={refs.view}>{home}</div>
    {composer}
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
      <span className="cc-chat-nav"><SideShow /><PartSlot name="chat-back" /></span>
      <PartSlot name="project-back" />
      <div className="cc-top" data-tauri-drag-region="" ref={refs.top}>
        <SideShow />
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
