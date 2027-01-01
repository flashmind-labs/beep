// One coding agent session in the bar: opening it, drawing its frame and
// reading it while it shows. Following it is in session-follow.ts, its head
// in session-head.ts and what a click in it does in session-click.ts.
import { isManagerChat } from "../../stores/agents/assistant-state.ts";
import { state } from "../../stores/center/state.ts";
import { clearTransientComposerUi, disposeQueue } from "./composer-ui.tsx";
import { paneModel } from "./media-layout.ts";
import { type NativePane, type NativeShortcut, SessionField, SessionHead } from "./session-frame.tsx";
import { agentMessage, sessionBody, showSessionFrame } from "../../stores/agents/session-frame-state.ts";
import { followsOnly, isOpen, keepLog, frameStale, keptLogs, openSession, resumeFollow, openState, sessionPicks, setNote, trimKeptLogs, turnRuns } from "./open-state.ts";
import { bindSessionStash } from "./stash.ts";
import { transcriptKey, transcripts } from "../../stores/agents/transcript-cache-state.ts";
import { agentDrop } from "./attach.tsx";
import { fileLinkMenu } from "./filelinks.ts";
import { agentKey, conversationHistory, conversationKey, retitle, sessionKey, type Retitled } from "../../stores/agents/conversation-state.ts";

import { $, type AgentReturn, bar, S, setView } from "../../stores/bar/core.ts";
import { sessionProject } from "../project/sessionproject.ts";
import { projectWindowProps } from "../project/projectops.ts";
import { showFailure } from "../../ui/failbanner-view.tsx";
import { START_SIZE, type TerminalRow } from "../../stores/terminals/terminal-state.ts";
import { openTerminal, rebindPane, restorePane, startPane } from "./media.ts";
import { openLinked } from "./pane-open.ts";
import { followsAfterScroll, gapOf, markPlace, pinWait, returnScroll } from "../../stores/agents/logscroll.ts";
import { loadOlder } from "./older.ts";
import { bindMentionMenu } from "./mentionmenu.ts";
import { MN, activateMentions, currentMentions, rememberMentionImages, setAttachError } from "../../stores/agents/mentions.ts";
import { agentBack } from "./agents-list.ts";
import { type AgentRow, type OpenAgent, AG, AGENT_ACTIVE, sessionUsage, canTakeOver, openOf, where } from "../../stores/agents/agents-state.ts";
import { stopPending } from "../../stores/agents/agentqueue.ts";
import { agentKind } from "../../stores/agents/agent-kind.ts";
import { agentAttachError, drawAgentAttached, removeLastAttachment } from "./attachments-view.tsx";
import { sessions, sessionsRead } from "../../stores/agents/sessions.ts";
import { closeSession, shownStatus } from "../../stores/agents/closing.ts";
import { sessionOffers } from "../../stores/agents/sessionmenu-state.ts";
import { closeAsking } from "./sessionmenu.ts";
import { drawAgentBody, syncJump, scrolledLog, trimLogView } from "./logview.tsx";
import { drawModelPill } from "./modelpill.tsx";


import { interruptAgent, readOutbox, sendAgentMessage, sendPrompt, steerMessage } from "./messages.ts";
import type { ChatBody } from "../../ui/turn.ts";
import { invoke, listen, nativeSessions } from "../../ui/tauri.ts";
import { perfFresh } from "../../ui/perf.ts";
import { onShownChange, paneShown } from "../../ui/active.ts";
import { onPhone } from "../../ui/platform.ts";
import { readError } from "../../stores/agentpane/read-file.ts";

import { adoptKeptPage, openPage, openingPage, refreshUnfollowedPage, setFirstMessage, setPageSession } from "../../stores/agents/open-page.ts";
import { LINKED } from "../../stores/agents/reconnect-state.ts";
import { drawMove } from "./move.ts";
import { moveStore, refreshMoves } from "../../stores/agents/move-store.ts";
import { movedTo } from "../../stores/agents/move-state.ts";
import { sameSession } from "../../stores/agents/running-state.ts";
import { isNativeSession } from "../../stores/agents/native-session-state.ts";
import { became, type AgentStarted, isStarting } from "../../stores/agents/starting-state.ts";
import { dropFollow, feed, flushDraw, forgetUnfollowedExtras, keptTranscript, leaveStart, pollAgent, track, traceSession, watchRead } from "./session-follow.ts";
import { takeStartedSession } from "../../stores/center/homeedit.ts";
import { showChanges } from "./changes.ts";
import { closeMenu } from "../../ui/menu.tsx";
import { openHeadMenu } from "./head-menu.ts";
import { checkoutName, drawAgentHeading, headText, redrawAgentHints, agentHints } from "./session-head.tsx";
import { agentClick, openParent, openSessionLink, toolKey } from "./session-click.ts";
import { startLost } from "./session-follow.ts";
import { leaveOpened } from "../../stores/agents/opened-state.ts";
import { askContinueHere, keepContinuing } from "./continue-here.ts";

/// Opens session `s` (a session row) and follows it while it is on screen. With `adopt`,
/// the empty view that started it, or the start it was until its machine named it, becomes
/// the session in place: its pane, terminal tabs included, stays as it is.
function showSession(s: AgentRow, { why = "", back: from, adopt = false }: { why?: string; back?: AgentReturn; adopt?: boolean } = {}) {
  s = became.get(s.id) ?? s;
  conversationHistory.visit(s);
  traceSession("opening", openOf(s), { status: s.status, adopt });

  // Already open: keep its log, draft and queue.
  if (!why && sameSession(AG.open, s) && AG.page?.session.id === s.id) {
    const revived = AG.page.session.status === "ended" && s.status !== "ended";
    if (revived) {
      clearTimeout(AG.timer);
      dropFollow(AG.open!);
    }
    const stale = revived || !feed.live(AG.open!);
    if (stale) {
      refreshUnfollowedPage(s);
      AG.stopping = stopPending(AG.stopping, s.id, AGENT_ACTIVE.has(s.status), AG.page.turns);
      AG.sig = "";
    }
    if (AG.open) track.first = { open: AG.open, at: performance.now() };
    if (from !== undefined) AG.back = from;
    const shown = sessionBody();

    if (S.view === "agent" && shown) {
      if (stale) {
        drawAgentHeading();
        drawModelPill();
        redrawAgentHints();
        drawAgentBody();
      }
      restorePane();
      restoreAgentScroll(followLatest(shown));
      return pollFromKept(AG.open!);
    }

    if (from === undefined) AG.back = S.view === "agents" ? "agents" : "hide";
    setView("agent");
    Object.assign(AG, { sig: "", rest: "" });
    drawAgentFrame(false, followLatest(keptLogs.get(sessionKey(s))?.body ?? null));
    watchRead(AG.open!);
    return pollFromKept(AG.open!);
  }

  if (from === undefined) from = S.view === "agents" ? "agents" : "hide";
  // `s` is what the open start became: Auto's reason for its machine stays.
  const wasStart = !!AG.open && became.get(AG.open.session)?.id === s.id;
  if (wasStart) why ||= AG.why;
  const inPlace = adopt && (!!AG.draft || wasStart) && S.view === "agent" && !!$("#agshell");
  rememberMentionImages();
  leaveLog();
  setView("agent");
  AG.draft = null;
  const open: OpenAgent = openOf(s);
  transcripts.pin(transcriptKey(open));
  const cached = transcripts.get(transcriptKey(open))?.page ?? null;
  if (!cached && feed.live(open)) dropFollow(open);
  const log = inPlace ? null : keptLogs.get(sessionKey(s)) ?? null;
  const { held, live } = openingPage(s, log?.page ?? null, cached, feed.live(open));
  openPage(s, held);
  Object.assign(AG, {
    open,
    why, back: from, note: "", readError: "", link: LINKED, sig: live ? `pushed ${++AG.polls}` : "", rest: "", answering: null,
    opened: new Set(), steps: new Map(), all: new Set(),
    outbox: [], outboxRevision: 0, stopping: null, modelOpen: false,
    older: { stop: "", reading: null, all: false },
  });
  setAttachError("");
  track.first = { open, at: performance.now() };
  drawAgentFrame(inPlace, followLatest(held && log && held.earlier <= log.page.earlier ? log.body : null));
  watchRead(open);
  // A start has no outbox and no kept page.
  if (isStarting(s.id)) return void pollAgent(true);
  void readOutbox(open);
  pollFromKept(open);
}

/// Seeds `transcripts` from disk when missing so `agent_follow` resumes deltas from its cursor.
function pollFromKept(open: OpenAgent) {
  if (isStarting(open.session) || transcripts.peek(transcriptKey(open))) {
    void pollAgent(true);
    return;
  }
  track.kept = open;
  void keptTranscript(open).then(page => {
    if (track.kept === open) track.kept = null;
    if (AG.open !== open) return;
    // The session row it opened with is newer than the kept one, and the steers it held went long ago.
    if (page && !AG.sig && AG.page) {
      adoptKeptPage(page);
      if (isOpen(open)) {
        drawAgentHeading();
        drawAgentBody();
        track.fresh = { open, done: perfFresh("session") };
      }
    }

    void pollAgent(true);
  });
}

// The page shows the session `openState` names, each time it is set.
openState.subscribe(({ row, why, back, adopt }) => {
  if (!row) return;
  // A menu of the session that goes would act on it, or on this one.
  if (AG.page && !sameSession(AG.open, row)) closeMenu();
  showSession(row, { why, back, adopt });
});
startLost.subscribe(() => agentBack(true));
// What the read found changed the frame around the log: it is drawn again, the log kept.
frameStale.subscribe(({ inPlace }) => drawAgentFrame(inPlace, sessionBody()));

/// The parts that stay while the session updates: the head, the body and the field.
/// With `inPlace` only the head and the conversation are replaced, so the pane
/// beside them, its terminals running, is not drawn again. `kept`, the log
/// already drawn, goes back in as it is, where it was scrolled.
export function drawAgentFrame(inPlace = false, kept: ChatBody | null = null) {
  const page = AG.page!, s = page.session, k = agentKind(s.agent);
  const project = sessionProject(s);
  // Out of the page a box reads 0: it keeps where the reader left it.
  const keptTop = kept ? (kept.isConnected ? kept.scrollTop : kept.top ?? 0) : 0;
  const b = kept ?? document.createElement("div") as ChatBody;
  if (!kept) { b.className = "dbody"; b.id = "agbody"; }
  const starting = isStarting(s.id);
  const mode = starting ? "starting" : isNativeSession(s.id) ? "native" : followsOnly(s) ? "readonly" : "writable";
  const takeover = canTakeOver(s.agent) && !isNativeSession(s.id);
  const banner = starting ? s.doing ?? "It did not start." : takeover ? "Running outside Beep. Beep follows it here." : "Started outside Beep. Beep follows it here.";
  const continueHere = takeover ? { target: agentKey(s), start: () => askContinueHere(s) } : null;
  keepContinuing(s);
  // The saved title shows at once; `agent-title-changed` brings it to the lists.
  const saveTitle = async (title: string) => {
    await invoke("agent_title_save", { ...where(openOf(s)), title });
    await retitleOpen({ ...openOf(s), title: title || null });
  };
  const usage = page.usage ? sessionUsage(page.usage) : null, placed = mode === "writable" || mode === "native";
  const head = <SessionHead agent={s.agent} {...headText(s)} openProject={project?.open ?? null} windowProps={project ? projectWindowProps(project.name) : null} cwd={s.cwd} machine={s.machine_name} machineId={s.machine_id} session={s.id} usage={usage} placed={placed} moveKey={agentKey(s)} saveTitle={starting ? null : saveTitle}
    showChanges={() => showChanges(false)} menu={event => openHeadMenu(event.nativeEvent, AG.page?.session ?? s)} />;
  const nativeAgent = nativeSessions() && s.external && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(s.id) && mode !== "native" && !starting
    && (s.agent === "codex" || s.agent === "claude" || s.agent === "agy") ? s.agent : null;
  const nativeSent = () => {
    const owner = AG.open;
    if (!owner || !sameSession(owner, s) || !isOpen(owner)) return;
    // Rejoin from the held cursor after a native write, even when the
    // original owner rotated its log while this pane stayed mounted.
    dropFollow(owner);
    void pollAgent(true);
  };
  const attachNative = async (pane: NativePane | null, shortcut: NativeShortcut | null) => {
    const owner = AG.open;
    if (!sameSession(owner, s)) return;
    if (!nativeAgent || (!pane && nativeAgent === "codex") || !/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(s.id)) {
      throw new Error("Invalid native conversation");
    }
    const path = 'export PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"';
    let command: string;
    if (pane?.kind === "herdr") {
      command = `${path} && exec hc attach t${pane.terminal}`;
    } else if (pane) {
      const tmux = `tmux -L '${pane.socket}'`;
      const target = `%${pane.pane}`;
      // The pane may have returned to its shell between the request and the PTY opening.
      command = `${path} && tty=$(/bin/ps -p ${pane.pid} -o tty= | tr -d ' ') && test -n "$tty" && test "$(${tmux} display-message -p -t ${target} '#{pane_tty} #{pane_current_command} #{pane_id}')" = "/dev/$tty ${nativeAgent} ${target}" && exec ${tmux} attach-session -f ignore-size -t ${target}`;
    } else {
      const args = nativeAgent === "claude" ? `claude attach ${s.id.slice(0, 8)}` : `agy --server --conversation ${s.id}`;
      command = `exec env PATH="$HOME/.local/bin:$PATH" ${args}`;
    }
    const terminals = await invoke<TerminalRow[] | null>("terminals_for_session", { sessionId: s.id });
    if (!isOpen(owner)) return;
    const existing = terminals?.find(t => t.machine_id === s.machine_id && t.command === command && t.state === "running");
    if (shortcut) {
      const view = paneModel.getState();
      const term = existing && view.tabs.find(tab => tab.term?.row.id === existing.id && Object.values(view.on).includes(tab.id))?.term;
      if (!term || term.link.kind !== "attached" || term.watching || !term.screen.el.isConnected) {
        throw new Error("Open the original terminal and wait for it to connect.");
      }
      // Never submit or clear a draft in a shared terminal.
      const data = typeof shortcut === "string" ? shortcut : shortcut.files;
      if (!data || /[\x00-\x1f\x7f]/.test(data)) throw new Error("Use a file name without control characters.");
      term.screen.focus();
      await invoke("terminal_input", { id: term.row.id, view: term.view, data });
      return;
    }
    const row = existing ?? await invoke<TerminalRow | null>("terminal_open", { terminal: {
      project: project?.name ?? "", machineId: s.machine_id, name: k.name, command, cwd: s.cwd, sessionId: s.id, ...START_SIZE,
    } });
    if (!row) throw new Error("Could not open the native terminal.");
    if (isOpen(owner)) openTerminal(row);
  };
  const field = <SessionField cwd={s.cwd} revision={s.last_activity ?? 0} nativeAgent={nativeAgent} nativeSent={nativeSent} attachNative={attachNative} mode={mode} name={isManagerChat(s, state.home?.projects ?? []) ? "the manager" : k.name} banner={banner} moveKey={agentKey(s)} machine={s.machine_id} session={s.id} continueHere={continueHere} attach={agentDrop} draft={conversationKey(s)} removeLast={removeLastAttachment} send={submitAgentMessage} stop={() => void interruptAgent()} openParent={openParent} retry={starting && s.status !== "starting" ? () => void retryStart() : null} cancel={() => void closeOpenSession()} />;
  keepLog(sessionKey(s), b, page);
  showSessionFrame({ head, field, place: placed ? { moveKey: agentKey(s), machine: s.machine_name, branch: checkoutName(s), usage } : null, body: b, hints: agentHints() }, inPlace, disposeQueue);
  clearTransientComposerUi();
  activateMentions(s);
  drawAgentHeading();
  MN.redraw = drawAgentAttached;
  MN.error = agentAttachError;
  // What went wrong while another session showed is said once, for as long as any such note.
  const mentions = currentMentions();
  if (mentions.error) { const { error } = mentions; mentions.error = ""; agentAttachError(error); }
  const place = { ...s, project: project?.name, sendReview: sendPrompt };
  if (inPlace) rebindPane(place); else startPane(place, false);
  drawMove();
  void refreshMoves().then(drawMove);
  const msg = agentMessage.current;

  if (msg) {
    bindMentionMenu(msg);
    bindSessionStash(msg);
  }

  drawAgentAttached();

  // A kept log at its end goes there as `drawAgentBody` fills it, with no layout read here.
  if (kept) {
    if (kept.stuck === false) kept.scrollTop = keptTop;
  } else {
    b.stuck = true;
    markPlace(b);
    // Release the end immediately; redraw visible turns once per frame.
    // Wheel and touch gestures hold off pins to the end (`pinEnd`).
    let frame = 0, height = b.clientHeight, total = b.scrollHeight;
    b.onscroll = () => {
      if (!b.isConnected || !paneShown()) return;
      const layoutChanged = height !== b.clientHeight || total !== b.scrollHeight;
      const readerScrolling = b.touching || pinWait(performance.now(), b.wheel) > 0;
      // Ignore the scroll event fired by our own `fillLog` / `pinEnd` write.
      if (!readerScrolling && b.scrollTop === b.top && gapOf(b) === b.gap) {
        height = b.clientHeight;
        total = b.scrollHeight;
        return;
      }
      b.stuck = followsAfterScroll(b.stuck !== false, b.gap ?? 0, b, layoutChanged && !readerScrolling);
      height = b.clientHeight;
      total = b.scrollHeight;
      markPlace(b);
      frame ||= requestAnimationFrame(() => {
        frame = 0;
        if (!b.isConnected || !paneShown()) return;
        scrolledLog(b);
        markPlace(b);
        void loadOlder();
        height = b.clientHeight;
        total = b.scrollHeight;
        syncJump(b);
      });
    };
    b.addEventListener("touchstart", () => { b.touching = true; b.wheel = performance.now(); }, { passive: true });
    b.addEventListener("touchmove", () => {
      b.wheel = performance.now();
      b.stuck = false;
    }, { passive: true });
    const touchEnd = () => { b.touching = false; b.wheel = performance.now(); };
    b.addEventListener("touchend", touchEnd, { passive: true });
    b.addEventListener("touchcancel", touchEnd, { passive: true });
    b.addEventListener("wheel", () => { b.wheel = performance.now(); }, { passive: true });
    b.addEventListener("keydown", toolKey);
  }

  b.oncontextmenu = e => fileLinkMenu(e, { machineId: s.machine_id, root: s.cwd }, s.id, openLinked, (ref, beside) => { void openSessionLink(ref, beside); });
  drawAgentBody();
  // The native composer and the virtual log finish layout after attachment.
  // Only follow the initial opening, never a reader who has started scrolling.
  if (!inPlace && b.stuck !== false) requestAnimationFrame(() => {
    if (b === sessionBody() && b.stuck !== false && !b.touching && b.wheel == null && !b.hasAttribute("data-reading")) {
      restoreAgentScroll(b);
    }
  });
  // On a touch layout a focused composer raises the keyboard and lays the page out for it;
  // switching conversations puts the previous conversation's keyboard away.
  if (document.body.classList.contains("mobile")) {
    if (!inPlace && document.activeElement instanceof HTMLElement && document.activeElement.matches("textarea, input")) document.activeElement.blur();
  } else if (agentMessage.current && document.activeElement !== agentMessage.current) {
    agentMessage.current.focus({ preventScroll: true });
  }
  bar.onclick = agentClick;
}

// The open session moved and its new machine lists it: the page follows it there.
sessionsRead.add(() => {
  if (S.view !== "agent" || !AG.open) return;
  const there = movedTo(AG.open, moveStore.getState().records, sessions);
  if (there) openSession(there, { back: AG.back });
});

/// The open session's kept log takes its page as the reader leaves it.
export function leaveLog() {
  const log = AG.open && keptLogs.get(sessionKey({ machine_id: AG.open.machine_id, id: AG.open.session }));
  if (log && AG.page) log.page = AG.page;
  leaveOpened();
  forgetUnfollowedExtras(AG.open);
}

// A conversation opened again starts at its latest message. Gestures on
// its previous visit no longer control the scroll.
function followLatest(body: ChatBody | null) {
  if (body) {
    body.stuck = true;
    delete body.wheel;
    delete body.touching;
  }

  return body;
}

// Put a shown log back before a read or a scroll event can mistake a
// hidden view's reset for the reader scrolling up.
function restoreAgentScroll(b = sessionBody()) {
  if (!b) return;
  b.scrollTop = returnScroll(b, b.top ?? 0);
  scrolledLog(b);
  syncJump(b);
}

// A pane shown again resumes its subscription.
window.addEventListener("agent-pane-shown", () => {
  if (S.view === "agent") resumeFollow();
});

void window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("center-reopened", () => {
  if (S.view === "agent" && AG.open) restoreAgentScroll(followLatest(sessionBody()));
});

onShownChange(shown => {
  if (AG.open && S.view === "agent") traceSession("visibility-changed", AG.open, { shown });

  if (!shown) {
    clearTimeout(AG.timer);
    feed.leave();
    const keep = S.view === "agent" ? AG.open : null;
    if (!keep) transcripts.pin(null);
    trimKeptLogs(keep ? sessionKey({ machine_id: keep.machine_id, id: keep.session }) : null);
    trimLogView(keep?.session ?? null);
    transcripts.trimToPinned();
  } else if (S.view === "agent") {
    flushDraw();
    restoreAgentScroll();
    pollAgent();
  }
}, true);

// A phone app back from the background may have been suspended, and its
// links with it: each followed session reads on once from where it was,
// and the open one falls back to a read if its stream does not answer.
onShownChange(shown => {
  if (!shown || !onPhone()) return;
  feed.resync();
  if (S.view === "agent") void pollAgent();
});

/// Shows the title saved for the open session in its head, and in the switcher, which lists it.
/// A followed session pushes only when it works, so the change brings the title.
function retitleOpen(change: Retitled) {
  const shown = AG.page && retitle(AG.page.session, change);
  if (!shown || !AG.page) return;
  setPageSession(shown);
  drawAgentHeading();
}

listen<Retitled>("agent-title-changed", e => retitleOpen(e.payload));

// A notice about a session that asks may mean it was answered elsewhere, and a start says so
// when it waits, starts or fails.
listen("sessions-changed", () => {
  if (S.view === "agent" && (AG.page?.session.status === "asking" || (AG.open && isStarting(AG.open.session)))) pollAgent();
});

// A start's machine named its session: what was kept for the start goes to the session, which
// takes over the view that shows the start.
listen<AgentStarted>("agent-started", ({ payload: { start, session, first_message } }) => {
  setFirstMessage(session, first_message);
  became.set(start, session);
  takeStartedSession(start, session);
  const pick = sessionPicks.get(start);

  if (pick) {
    sessionPicks.delete(start);
    sessionPicks.set(session.id, pick);
  }

  if (S.view === "agent" && AG.open?.session === start) leaveStart(start);
});

/// Sends what the field holds: while the turn runs it steers it after its current tool call.
export function submitAgentMessage(input: HTMLTextAreaElement) {
  if (turnRuns()) steerMessage(input);
  else void sendAgentMessage();
}

/// Closes the open session, preserving its conversation for later.
export async function closeOpenSession() {
  const s = AG.page?.session;
  if (!AG.draft && s && AG.open) await closeAgentSession(s);
}

/// Closes a session from its view or the Running list.
export async function closeAgentSession(s: AgentRow) {
  const status = shownStatus(s);
  if (status === "closing" || !sessionOffers({ ...s, status }).close) return;

  await closeAsking(s, () => closeNow(s));
}

async function closeNow(s: AgentRow) {
  const open = S.view === "agent" && !AG.draft && sameSession(AG.open, s) ? AG.open : null;
  const closing = closeSession(s);
  // Leave before the machine acknowledges the close.
  if (open) agentBack(true);

  try {
    await closing;
  } catch (e) {
    if (open && isOpen(open) && paneShown()) {
      setNote(readError(e));
      drawAgentBody();
    } else {
      showFailure(`Could not close session: ${readError(e)}`);
    }
  }
}

/// Retry on the open start, which failed: it waits for its machine again.
async function retryStart() {
  const o = AG.open;
  if (!o) return;

  try {
    await invoke("agent_begin_retry", { session: o.session });
  } catch (e) {
    if (isOpen(o)) setNote(readError(e));
  }

  if (isOpen(o)) void pollAgent(true);
}

