import { Button, EmptyPanel } from "../../ui/kit.tsx";
import { projectName } from "../../stores/project/projects-state.ts";
import { Fragment, memo, useEffect, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { useStore } from "zustand";
import { refreshTopicSubscriptions } from "../../ui/mesh-events.ts";
import { shownChanged } from "../../ui/active.ts";
// The window's views: their boxes, going to one, and the header it draws.
import { recordTiming } from "../../ui/tauri.ts";
import { perfOpened, perfView, perfViewOf } from "../../ui/perf.ts";
import type { PaneTarget } from "../bar/pane.ts";
import { keepWindowSession, mainTarget, route, type Alone, type CenterTarget, type WindowScope } from "../../stores/project/projectwindow.ts";
import { ensureSessions, sessions, sessionsRead } from "../../stores/agents/sessions.ts";
import { threadsByChat } from "../../stores/agents/threads-state.ts";
import { shortName } from "../../stores/project/agent.ts";
import { type Location, type ViewHead, type CenterView, type ViewName } from "../../stores/center/state.ts";
import { drawRail, drawSide } from "./sidebar.tsx";
import { openProjects } from "../../parts/project/addflow.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import { projectWindowProps } from "../../parts/project/projectops.ts";
import { instructionsView, openSettings, providersView } from "../settings/sheet.ts";
import { paneView, setTimelinePane } from "./pane.tsx";
import { homeView } from "../../screens/center/home.tsx";
import { TerminalsPage, terminalsView } from "../../screens/terminals/view.tsx";
import { TimelinePage, timelineView } from "../../screens/timeline/view.tsx";
import { PluginPage, pluginView } from "../../screens/plugins/view.tsx";
import { boxOf, drawTop, toMain, go, goTo, keepBox, nav, pages, setWindowAlone, shown, windowAlone, aloneProject, currentLocation, headWanted, wanted, PAGES, type Page } from "../../parts/center/nav.ts";
import { PageTiming, pageName } from "../../stores/center/page-timing.ts";
import { S } from "../../stores/bar/core.ts";
import { isStarting } from "../../stores/agents/starting-state.ts";
import { canGoBack, syncMobile } from "./mobile.tsx";
import { placeWindowParts } from "../../parts/center/window-root.tsx";
import "./screens.ts";
import { closeSideOver, shell } from "../../parts/center/window-shell.tsx";
import { EASE_OUT, movePlaying, swipePlaying, type Swipe } from "../../ui/motion.ts";

let loadedProjects: typeof import("../../screens/project/page.tsx") | null = null;
const projectsView: CenterView<"projects"> = {
  title: () => loadedProjects ? (typeof loadedProjects.projectsView.title === "function" ? loadedProjects.projectsView.title() : { title: loadedProjects.projectsView.title ?? "Projects" }) : { title: "Projects" },
  async mount(el, arg) {
    loadedProjects ??= await import("../../screens/project/page.tsx");
    nav.projectsLoaded = true;
    await loadedProjects.projectsView.mount(el, arg);
    if (nav.page?.view === "projects") drawTop();
  },
  unmount: () => loadedProjects?.projectsView.unmount?.(),
};

/// The view `name` is.
function viewOf(name: ViewName): CenterView {
  switch (name) {
    case "home": return homeView;
    case "pane": return paneView;
    case "projects": return projectsView;
    case "instructions": return instructionsView;
    case "providers": return providersView;
    case "terminals": return terminalsView;
    case "timeline": return timelineView;
    case "plugin": return pluginView;
  }
}

/// Every page's box, the one showing unhidden. Hidden pages stay drawn, so
/// coming back keeps their place.
function CenterPages() {
  const view = useStore(shell, s => s.view);
  const timelineHasSession = useStore(shell, s => s.timelineHasSession);
  const drawn = useStore(shown, s => s.drawn);
  return PAGES.map(name => (
    <PageBox
      key={name}
      name={name}
      hidden={view !== name || (name === "timeline" && timelineHasSession)}
      drawn={drawn[name]}
    />
  ));
}

const PageBox = memo(function PageBox({ name, hidden, drawn }: { name: Page; hidden: boolean; drawn: number }) {
  return <div className="cc-box" hidden={hidden} ref={keepBox[name]}>{drawn ? <PageContent name={name} drawn={drawn} /> : null}</div>;
});

/// What page `name` draws, again only when it draws. Settings borrows
/// Instructions and Coding agents, so those draw into whichever host mounted them.
const PageContent = memo(function PageContent({ name }: { name: Page; drawn: number }) {
  switch (name) {
    case "projects": return loadedProjects ? <loadedProjects.ProjectsPage /> : null;
    case "terminals": return <TerminalsPage />;
    case "timeline": return <TimelinePage />;
    case "plugin": return <PluginPage />;
    case "instructions": case "providers": return null;
  }
});

placeWindowParts({ pages: <CenterPages /> });

wanted.follow(target => { nav.opened = openPage(target); });
headWanted.follow(drawHead);

function show(name: ViewName) {
  if (shell.getState().view === name) return;
  flushSync(() => shell.setState({ view: name }));
}

/// A pane target that opens an agent view, which can go back.
function opensAgent(arg: PaneTarget): arg is Extract<PaneTarget, { agent: unknown } | { agentnew: unknown }> {
  return !!arg && typeof arg === "object" && ("agent" in arg || "agentnew" in arg);
}

export function openDetachedWindow(
  alone: Alone,
  saved: { machine_id: string; id: string } | null,
  pending: CenterTarget | null = null,
  openPending?: (target: CenterTarget) => void,
) {
  setWindowAlone(alone);
  document.body.classList.add("pw");

  const pendingAgent = pending && typeof pending === "object" && "agent" in pending ? pending.agent : null;
  if (pending && openPending) {
    const listed = pendingAgent ? sessions.find(row => row.machine_id === pendingAgent.machine_id && row.id === pendingAgent.id) : null;
    const place = listed?.place ?? pendingAgent?.place;
    const check = pendingAgent ? { ...(listed ?? pendingAgent), ...(place ? { place } : {}) } : null;
    if (!check || opensHere({ view: "pane", arg: { agent: check } })) {
      openPending(pending);
      if (currentLocation()) return;
    }
  }

  const preferred = pendingAgent ? { machine_id: pendingAgent.machine_id, id: pendingAgent.id } : saved;
  const savedThread = alone.kind === "chat" && preferred !== null
    && (preferred.id !== alone.session || preferred.machine_id !== alone.machine_id);

  const open = (chatOnly: boolean) => {
    const session = !chatOnly && preferred && sessions.find(row => row.machine_id === preferred.machine_id && row.id === preferred.id);
    if (session) {
      const page = { view: "pane" as const, arg: { agent: session } };
      if (opensHere(page)) return goTo(page);
    }
    if (savedThread && !chatOnly && !session) return false;
    if (alone.kind === "project") return go("projects", { project: alone.project });
    const chat = sessions.find(row => row.machine_id === alone.machine_id && row.id === alone.session);
    return !!chat && go("pane", { agent: chat });
  };

  if (!open(false)) placeWindowParts({ title: document.title, opening: <WaitingForChat open={open} savedThread={savedThread} /> });
}

/// The machine can reconnect before it has published its sessions.
function WaitingForChat({ open, savedThread }: { open(chatOnly: boolean): boolean; savedThread: boolean }) {
  const [chatOnly, setChatOnly] = useState(false);

  useEffect(() => {
    let waiting = true;
    const check = () => { if (waiting && !currentLocation()) open(chatOnly); };
    sessionsRead.add(check);
    ensureSessions().then(check, () => {});

    return () => {
      waiting = false;
      sessionsRead.delete(check);
    };
  }, [open, chatOnly]);

  return <EmptyPanel spin text={savedThread && !chatOnly
    ? <>Waiting for the machine to list this thread… <Button onClick={() => setChatOnly(true)}>Open parent chat</Button></>
    : "Waiting for the machine to list this chat…"} />;
}

/// What a project's or chat's window keeps for itself; null in the main window.
function windowScope(): WindowScope | null {
  const alone = windowAlone;
  if (!alone) return null;
  if (alone.kind === "chat") {
    const chat = sessions.find(row => row.machine_id === alone.machine_id && row.id === alone.session);
    const threads = chat ? threadsByChat(sessions).get(chat)?.map(thread => thread.row) ?? [] : [];
    return { kind: "chat", sessions: [{ machine_id: alone.machine_id, id: alone.session }, ...threads] };
  }

  const p = (projectRows() || []).find(r => r.name === alone.project);
  return { kind: "project", project: alone.project, folders: p?.machines ?? [] };
}

/// A session may have moved out of this project or chat since it was saved.
function opensHere(page: Location): boolean {
  return route(windowScope(), page) === "here";
}


const pageTiming = new PageTiming(() => performance.now(), callback => { requestAnimationFrame(callback); }, () => !document.hidden, (page, ms) => { recordTiming("page", page, ms); perfOpened(perfViewOf(page), ms); });

/// Shows `target`; what `goTo` runs.
function openPage(target: Location): boolean {
  closeSideOver();
  const page = withReturnTarget(target, currentLocation());
  const { view: name, arg } = page;

  if (!opensHere(page)) {
    toMain(mainTarget(page));
    return false;
  }

  // Settings open over whatever shows, which stays as it is.
  if (name === "pane" && arg === "settings") {
    if (!nav.page) go("home");
    openSettings();
    return true;
  }

  const view = viewOf(name), box = boxOf(name);
  if (!box) return false;
  const afterMount = pageTiming.start(pageName(name, arg));
  // Sending from a draft turns it into the session, and a start becomes the session its
  // machine names: Back skips the spent page.
  const spent = nav.page?.view === "pane" && !!nav.page.arg && typeof nav.page.arg === "object"
    && ("draft" in nav.page.arg || ("agent" in nav.page.arg && isStarting(nav.page.arg.agent.id)));
  const replaceSpent = spent && name === "pane" && !!arg && typeof arg === "object" && "agent" in arg && arg.adopt === true;
  const previous = currentLocation();
  const next: Location = page.view === "projects" ? { view: "projects", arg: { project: page.arg?.project ?? null, tile: page.arg?.tile ?? null } } : page;
  if (!nav.moving) { if (previous) pages.visit(previous, next, replaceSpent); else pages.start(next); }
  if (previous && previous.view !== name) {
    viewOf(previous.view).unmount?.();
    if (previous.view === "timeline" && name !== "pane") setTimelinePane(false);
  }
  nav.page = page;
  if (windowAlone) keepWindowSession(page);
  perfView(perfViewOf(pageName(name, arg)));
  const samePaneSession = previous?.view === "pane" && next.view === "pane" && opensAgent(previous.arg) && opensAgent(next.arg);
  if (name === "timeline") setTimelinePane(true);
  show(name);
  const mounted = view.mount(box, arg);
  refreshTopicSubscriptions();
  shownChanged();
  drawTop();
  if (samePaneSession && shell.getState().side.rail) drawRail(); else drawSide();
  if (previous && !(samePaneSession && !document.body.classList.contains("mobile")) && JSON.stringify(previous) !== JSON.stringify(next)) animateIn(box, nav.goingBack);
  if (mounted) void mounted.then(() => afterMount(name === "pane" ? pageName(name, S.view) : undefined)).catch(e => console.warn("mounting page:", e));
  else afterMount();
  return true;
}

type PageMotion = "fade" | "push" | "pop";

/// How a page comes in: the phone slides a page in over its tab and back out the other
/// way, and fades between tabs; the desktop fades.
function pageMotion(phone: boolean, back: boolean, hasBack: boolean): PageMotion {
  if (!phone) return "fade";
  if (back) return "pop";
  return hasBack ? "push" : "fade";
}

const MOTION: Record<PageMotion | Swipe, { frames: Keyframe[]; ms: number }> = {
  // Opacity only, so popovers measured while it plays land where they belong. It starts
  // half drawn and short, so the page reads as there at once.
  fade: { frames: [{ opacity: .5 }, { opacity: 1 }], ms: 100 },
  push: { frames: [{ opacity: .6, transform: "translateX(28%)" }, { opacity: 1, transform: "none" }], ms: 240 },
  pop: { frames: [{ opacity: .6, transform: "translateX(-22%)" }, { opacity: 1, transform: "none" }], ms: 220 },
  // A swiped page comes in from the side the last one left room on.
  back: { frames: [{ opacity: .3, transform: "translateX(-56px)" }, { opacity: 1, transform: "none" }], ms: 200 },
  forward: { frames: [{ opacity: .3, transform: "translateX(56px)" }, { opacity: 1, transform: "none" }], ms: 200 },
};
const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

/// Plays the page's way in on its box; the compositor runs it, so the page draws as usual.
function animateIn(box: HTMLElement, back: boolean) {
  const move = movePlaying();
  // The next conversation slides in as a captured page.
  if (reduceMotion.matches || document.hidden || move === "next") return;
  const phone = document.body.classList.contains("mobile");
  // A card growing into the head, or back, carries the eye: the page under it only fades.
  const { frames, ms } = MOTION[swipePlaying() ?? (move ? "fade" : pageMotion(phone, back, phone && canGoBack()))];
  for (const running of box.getAnimations()) running.cancel();
  box.animate(frames, { duration: ms, easing: EASE_OUT });
}

function withReturnTarget(page: Location, current: Location | null): Location {
  if (page.view !== "pane" || !opensAgent(page.arg) || page.arg.from || !current) return page;
  const target = page.arg;
  if (current.view !== "pane") return { view: "pane", arg: { ...target, from: current } };
  const previous = current.arg;

  if (previous && typeof previous === "object" && "draft" in previous) {
    return { view: "pane", arg: { ...target, from: { view: "projects", arg: { project: previous.draft.project } } } };
  }

  if (opensAgent(previous) && previous.from) return { view: "pane", arg: { ...target, from: previous.from } };
  return page;
}

let keptProjectBack: { key: string; node: ReactNode } | null = null;

/// Draws the head of the page showing; what `drawTop` runs.
function drawHead() {
  const view = nav.page ? viewOf(nav.page.view) : null;
  const head: ViewHead = typeof view?.title === "function" ? view.title() : { title: view?.title ?? "Beep" };
  const project = aloneProject(), alone = windowAlone;
  const row = projectRows()?.find(row => row.name === project);
  const label = row ? projectName(row) : project;
  if (project) document.title = label ?? project;
  if (alone?.kind === "chat") document.title = sessions.find(row => row.machine_id === alone.machine_id && row.id === alone.session)?.title || "Assistant";
  const page = JSON.stringify([nav.page, nav.page?.view === "pane" ? S.view : null]);
  let projectBack: ReactNode = null;
  if (project) {
    const backHidden = nav.page?.view === "projects";
    const backKey = `${project}\n${label ?? ""}\n${backHidden}`;
    if (keptProjectBack?.key !== backKey) {
      keptProjectBack = {
        key: backKey,
        node: <Button {...projectWindowProps(project).clicks} {...projectWindowProps(project).menu} small className="pw-back" id="pw-back" title={`Back to ${label} (esc)`} hidden={backHidden} onClick={() => void openProjects(project)}>{shortName(label ?? project)}</Button>,
      };
    }
    projectBack = keptProjectBack.node;
  }
  placeWindowParts({
    "project-back": projectBack,
    title: head.title || "Beep",
    date: head.sub || "",
    scope: head.reactScope ? <Fragment key={page}>{head.reactScope}</Fragment> : null,
    tools: head.reactTools ? <Fragment key={page}>{head.reactTools}</Fragment> : null,
  });
  syncMobile();
}
