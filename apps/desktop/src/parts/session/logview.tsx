import { Fragment } from "react";
import { attachmentPictures, isPicture, promptAttachments } from "../../stores/agents/promptparts-state.ts";
// A coding agent session's log as the bar draws it: turns, tool steps,
// thoughts, subagents and questions, and where it scrolls.
import { answeredQuestions, exitCode, imageLines, linkCodeFiles, linkCodeSessions, linkImagePaths, markWarnings, mediaPaths, parseTool, sentFiles, subagent, tailLines } from "../../stores/agents/agentlog.ts";
import { toolDetails } from "./tool-details.ts";
import { duration, esc, linkified, money, plural, tokenCount } from "../../ui/format.ts";
import { askedAnswers, askedShown, isStep, turnEnd, beepCall, beepLine, commandOf, diffBlocks, entryTimes, foldTurn, keptSteps, liveThought, onlyNotes, rowParts, runLabel, span, splitTurns, stepLabel, stepOpen, progressSummary, stepsLine, toolKind, toolRuns, turnCounts, turnMark, turnSections, workingTurn, type Turn, type TurnState } from "./agentturns.ts";
import { cachedCommandHtml } from "../../stores/agents/command-state.ts";
import { sessionProject } from "../project/sessionproject.ts";
import { drawPane } from "./media-draw.ts";
import { SubagentsView, type SubagentRow } from "./subagents-view.tsx";
import type { ActivityRow, ToolActivity, ToolBody } from "./activity-view.tsx";
import { followAgent } from "../../stores/agentpane/worktree.ts";
import { followDeviceCalls } from "./device.ts";
import { collectArtifacts, madeFiles, toolArtifacts } from "../../stores/agentpane/artifacts-state.ts";
import { atBottom, keptScrollTop, logScroll, markPlace } from "../../stores/agents/logscroll.ts";
import { attachLive, trackLive } from "../../stores/agents/thoughtlive.ts";
import { groupThoughts, mergedThought } from "../../stores/agents/thoughts-state.ts";
import { showLogShell } from "./log-shell.tsx";
import type { LogShell } from "./log-shell-view.tsx";
import { stepAt } from "../../stores/agents/plan-state.ts";
import { Icon } from "../../ui/icons.tsx";
import { Spinner } from "../../ui/kit.tsx";
import { getItem, onStorageChange, setItem } from "../../ui/storage.ts";
import { connectingNote } from "../../stores/agents/reconnect-state.ts";
import type { Loading } from "../../stores/agents/opened-state.ts";
import { fillLog, pinEnd, type Unit, type TranscriptRow } from "./logwindow.tsx";
import { answerHtml, blockedReply, cleanTurnError } from "./turnrows.ts";
import { stepMark, tickClocks, turnHeading } from "./turn-heading-view.tsx";
import { type AgentEntry, type AgentPage, AG, openModes, openTasks, openOf, agentPics, agentThumbs, AGENT_ACTIVE, AGENT_MAX_IMAGES } from "../../stores/agents/agents-state.ts";
import { sessionRuns } from "../../stores/agents/running-state.ts";
import { agentKind, folderName } from "../../stores/agents/agent-kind.ts";
import { continuedFrom, continuedIn, continuedLine } from "../../stores/agents/continue-state.ts";
import { logStale, stoppingNow } from "./open-state.ts";
import { redrawAgentHints } from "./session-head.tsx";
import { promptParts } from "../../stores/agents/promptparts-state.ts";
import { childRow, machineName, startedBy } from "../../stores/agents/nesting-state.ts";
import { familyMembers, familyRead, familyRows } from "../../stores/agents/family.ts";
import type { FamilyMember } from "../../stores/agents/family-state.ts";
import { nativeSessionBrief, parentSession, sessions, sessionsRead } from "../../stores/agents/sessions.ts";
import { isNativeSession } from "../../stores/agents/native-session-state.ts";
import { fillAgentPics } from "./images.tsx";
import { prepareInlineImages } from "./inline-images.ts";
import { picTile } from "./pic-state.ts";
import { canContinueWith, canSwitchModel, drawModelPill } from "./modelpill.tsx";
import { modelLabel } from "../../stores/agents/agentpick.ts";
import { knownModels, modelsOn } from "../../stores/agents/model-store.ts";
import { drawModes } from "./modepill.tsx";
import { backgroundedEntry, drawTasks } from "./tasks.tsx";
import { runs, transcriptKey, transcripts } from "../../stores/agents/transcript-cache-state.ts";
import { COMPACTING, waitLine, type BackgroundWork } from "../../stores/agents/waiting-state.ts";
import { drawQueue, sendPrompt } from "./messages.ts";
import { questionKey } from "./open-state.ts";
import { olderBefore, olderNote } from "../../stores/agents/older-state.ts";
import type { ChatBody } from "../../ui/turn.ts";
import { batchComposerUi, showAgentControl, showAgentControlFor, showAgentStop } from "./composer-ui.tsx";
import { AgentStatus } from "./mode-view.tsx";
import type { BlockedRow, ContextRow, PromptRow, ReplyRow } from "./reply-view.tsx";
import { sessionBody } from "../../stores/agents/session-frame-state.ts";
import { glide } from "../../ui/motion.ts";
import { baseName } from "../../stores/agentpane/media-state.ts";
import { sessionLog, turnStats, type ActivityLog, type Step } from "../../stores/agents/activity-log-state.ts";
import { isManagerChat } from "../../stores/agents/assistant-state.ts";
import { followsOpen, movedPlaces, OFFLINE, openAt, opening, openedChanged, watchRunning } from "../../stores/agents/opened-state.ts";
import { argText, beepToolCall, commandText, isCommandCall, runsInBackground } from "../../stores/agents/tool-details-state.ts";
import { state } from "../../stores/center/state.ts";
import { projectOf } from "../../stores/agents/running-state.ts";
import { forgeLinks } from "../../stores/project/projects-state.ts";
import { isMobile, onPhone } from "../../ui/platform.ts";

logStale.follow(() => drawAgentBody());
// Reads that end together draw once a frame.
let openedFrame = 0;
openedChanged.follow(key => {
  if (openedFrame || !AG.open || transcriptKey(AG.open) !== key) return;
  openedFrame = requestAnimationFrame(() => {
    openedFrame = 0;
    // A reader at the bottom stays there; any other keeps the row in view.
    drawAgentBody(sessionBody()?.stuck === false ? rowInView() : undefined);
  });
});
sessionsRead.add(() => { if (AG.page) drawPane(paneSubs(AG.page)); });
familyRead.add(() => { if (AG.page) drawPane(paneSubs(AG.page)); });

/// Draws the log again. `keep` finds the row the reader just opened or
/// folded, which stays where it is on screen. With `older` it is the row in
/// view while older entries come in above, kept only when the reader is not
/// at the end; `page` is one of several in a row, which leaves the pane and
/// the controls for the last one. With `news` only the page's entries
/// changed since the last draw: the turns whose entries stayed keep their rows.
export function drawAgentBody(keep?: string, polled = false, older: boolean | "page" = false, news = false) {
  const b = sessionBody(), p = AG.page;
  if (!b || !p) return;
  const s = p.session, q = s.question;
  const stopping = stoppingNow();
  if (older !== "page" && p.entries.some(subCall)) {
    modelsOn(s.machine_id, s.agent, () => {
      if (AG.page?.session.id === s.id && AG.page.session.machine_id === s.machine_id) drawAgentBody(undefined, true);
    });
  }

  // Read where the reader is before the log is drawn again: only a reader
  // at the bottom follows new entries; anyone else stays where they are,
  // and so does a row the reader opens or folds.
  const redraw = older ? "older" : keep != null ? "toggle" : "news";
  const scroll = logScroll(b.stuck !== false, redraw);
  const anchor = scroll === "keep" ? scrollAnchor(b, keep) : null;
  // A plan waiting for approval shows above the field instead.
  const question = q && openModes()?.plan == null ? q : null;
  const why = AG.why ? `Auto picked ${s.machine_name}. ${AG.why}` : null;
  const olderText = olderNote(p, AG.older.stop, AG.older.reading !== null);
  const parent = parentSession(p.session);
  const crumbModel = isNativeSession(s.id) && s.model ? modelLabel(knownModels(s.machine_id, s.agent), s.model) : null;
  const crumb: ActivityRow | null = parent ? { kind: "crumb", id: "up", parent: parent.title || "Session", title: s.title || "Session", model: crumbModel } : null;
  const briefText = isNativeSession(s.id) && p.earlier === 0 && !p.entries.some(en => en.kind === "user") ? nativeSessionBrief(s) : null;
  const brief: ActivityRow | null = briefText ? { kind: "brief", id: "brief", text: briefText } : null;
  // Kept while earlier entries remain, empty when idle, so its coming and going moves nothing.
  const olderRow: ActivityRow | null = p.earlier > 0 && AG.older.stop !== "start" ? { kind: "older", id: "older", text: olderText } : null;
  // The log goes in by turns, and only those near the view are drawn.
  const before = continuedFrom(s, sessions), after = continuedIn(s, sessions);
  const from: ActivityRow | null = s.continues ? { kind: "continued", id: "continued-from", way: "from", text: continuedLine("from", before, harnessName), open: !!before } : null;
  const into: ActivityRow | null = after ? { kind: "continued", id: "continued-in", way: "in", text: continuedLine("in", after, harnessName), open: true } : null;
  const turns = p.entries.length ? turnUnits(p, news) : [], last = turns.at(-1);
  // The line at the bottom rides with the last turn: a unit of its own after it stalls the window.
  if (into && last) turns[turns.length - 1] = { ...last, rows: () => [...last.rows(), into] };
  const units = p.entries.length
    ? [fixed("up", crumb), ...(brief ? [fixed("brief", brief)] : []), fixed("older", olderRow), ...(from ? [fixed("continued-from", from)] : []), ...turns] : null;
  const note: LogShell["note"] = AG.note === "gone" ? { text: "This session is no longer on the machine, or the machine went offline.", tone: "muted" }
    : AG.note && AG.note === AG.readError && AG.link.lost ? { text: AG.note, tone: "muted" }
    : AG.note ? { text: AG.note, tone: "error" }
    : !AG.sig && p.entries.length ? { text: connectingNote(s.machine_name || "the machine"), tone: "connecting" } : null;
  const retry = !!(AG.readError && AG.note === AG.readError && !AG.link.lost && AG.note !== "gone");
  const turnError = p.error ? cleanTurnError(p.error) : null;
  const shell = { why, starting: s.status === "starting", log: !!units, partial: !!units && olderBefore(p, AG.older.stop) !== null,
    question: question ? { ...question, options: question.options.map(option => ({ ...option })) } : null,
    questionKey: question ? questionKey(question, openOf(s)) : null,
    answering: !!question && question.id === AG.answering,
    error: turnError, external: s.external, switchModel: !!turnError && (canSwitchModel(s) || canContinueWith(s)), note, retry,
    onAction: !s.external && AG.note !== "gone" ? sendPrompt : null };
  const shown = showLog(b, shell, units, polled, scroll === "bottom");
  if (older !== "page") {
    // The pane follows the open conversation into its worktree.
    followAgent(p.entries, p.earlier, null, s.external);
    // The Device tab follows the agent's device calls.
    followDeviceCalls(p.entries, p.earlier);
    const arts = { list: collectArtifacts(p.entries, p.earlier, s.cwd), turnStart: (k: number) => turnStarts.get(k) };
    drawPane(paneSubs(p), arts);
    batchComposerUi(() => {
      drawModelPill();
      drawModes();
      drawPlan(p);
      drawTasks();
      drawQueue();
      showAgentControl("state", <AgentStatus status={s.status} subagents={liveSubagents(p)} stopping={stopping} />);
      // Only a turn that runs can be stopped; stopped, it says so at once,
      // while the agent winds the turn down.
      showAgentStop({ shown: AGENT_ACTIVE.has(s.status), stopping });
    });
    tickClocks();
    redrawAgentHints();
  }
  if (!shown) { AG.rest = ""; return; }

  // A log goes to its end as `fillLog` draws it, with one layout.
  if (scroll === "bottom" && !units) pinEnd(b);
  else if (anchor) restoreScroll(b, anchor);
  // A row opened at the bottom stays where it is, also while its body is on the way: the log
  // follows new entries again once that body is there, or later, with the reader at the end.
  if (redraw === "toggle" || b.awaiting) {
    const waits = !!b.querySelector(".call-pending[data-loading]");
    if (redraw === "toggle" || !waits && b.stuck === false) b.stuck = atBottom(b) && !waits;
    b.awaiting = waits;
  }
  fillLog(b, scroll === "bottom");
  drawnRows(b);
  syncJump(b);
}

function isEditable(el: Element) {
  return el instanceof HTMLElement && (el.isContentEditable || el.matches("input, textarea, select"));
}

/// A row of the log and its buttons keep their element, and so focus, as their content changes.
/// A field, what rendered Markdown holds and the answers to a question do not.
const keepsFocus = (el: Element) => !isEditable(el) && el.matches(".dcoderlog [data-row], .dcoderlog button:not([data-copy])");

/// Puts the log's html in the page, replacing only the rows that changed.
/// A poll leaves a row the reader is selecting, pressing or typing in, or one whose link or copy
/// button has focus, in place until released: false then, with that row as it was.
function showLog(b: HTMLElement, shell: Parameters<typeof showLogShell>[1], units: Unit[] | null, polled: boolean, deferPublish = false) {
  const sel = getSelection(), held: Node[] = [];
  const focused = document.activeElement;
  if (polled && focused && b.contains(focused) && (isEditable(focused) || !windowBlurred && !keepsFocus(focused))) held.push(focused);
  if (polled && pressed !== null && b.contains(pressed)) held.push(pressed);
  if (polled && sel && (!sel.isCollapsed || (pressed !== null && b.contains(pressed)))) {
    if (sel.anchorNode) held.push(sel.anchorNode);
    if (sel.focusNode) held.push(sel.focusNode);
  }
  const prepared = units?.map(unit => ({ ...unit, rows: () => preparedRows(unit.rows()) })) ?? null;
  const shown = showLogShell(b, shell, prepared, held, deferPublish);
  deferredDraw = !shown;
  if (shown && retryFrame) { cancelAnimationFrame(retryFrame); retryFrame = 0; }
  return shown;
}

/// A turn's rows as drawn, worked out once for rows a turn kept (`turnUnits`).
const prepared = new WeakMap<readonly TranscriptRow[], readonly TranscriptRow[]>();
function preparedRows(rows: readonly TranscriptRow[]) {
  let done = prepared.get(rows);
  if (!done) prepared.set(rows, done = rows.map(withInlineImages));
  return done;
}

/// A row with its Markdown images that are files on the session's machine
/// waiting to be read (`fillInlineImages`) rather than loaded by the webview.
function withInlineImages<Row extends TranscriptRow>(row: Row): Row;
function withInlineImages(row: TranscriptRow): TranscriptRow {
  switch (row.kind) {
    case "reply": return { ...row, html: prepareInlineImages(row.html) };
    case "prompt": return { ...row, html: prepareInlineImages(row.html), pictures: prepareInlineImages(row.pictures) };
    case "context": return row.type === "child" ? { ...row, body: prepareInlineImages(row.body) } : row;
    case "thought": return { ...row, content: row.content === null ? null : prepareInlineImages(row.content) };
    case "tool": case "pictures": return { ...row, pictures: prepareInlineImages(row.pictures) };
    case "run": return { ...row, tools: row.tools.map(withInlineImages) };
    default: return row;
  }
}

/// Scrolls the log to its newest entry, which it follows again from there.
export function jumpToLatest() {
  const b = sessionBody();
  if (!b) return;
  b.stuck = true;
  // A glide to the end follows the end as turns measured on the way grow the log.
  glide(b, "end", "glide", { landed: null, done: null });
  syncJump(b);
}

/// The row in view at the top of the log, to pass to `drawAgentBody` as the
/// row that stays where it is when a key opens or folds many rows at once.
export function rowInView() {
  const b = sessionBody();
  return (b && scrollAnchor(b).sel) || "[data-row]";
}

const harnessName = (agent: string) => agentKind(agent).name;

/// A part of the log that is not a turn, as one; an empty one is hidden.
const fixed = (key: string, row: TranscriptRow | null): Unit => ({ key, rows: () => row ? [row] : [], prompt: null });

/// What rows just drawn need: their pictures and their live thoughts.
function drawnRows(b: HTMLElement) {
  fillAgentPics(b);
  attachLive(b);
}

/// The log scrolled: the turns it reaches are drawn. At the bottom it stays there.
export function scrolledLog(b: ChatBody) {
  if (fillLog(b, b.stuck !== false)) drawnRows(b);
}

/// Shows "Scroll to bottom" while the log is scrolled up from the bottom.
export function syncJump(b: ChatBody) {
  const jump = b.querySelector<HTMLElement>("#agjump");
  const hidden = b.stuck !== false || atBottom(b);
  if (jump && jump.hidden !== hidden) jump.hidden = hidden;
}

/// Where a pointer is held down. Matching `:active` on every delta would force
/// a style recalculation of the whole page.
let pressed: Node | null = null;
let windowBlurred = false;
let deferredDraw = false;
let retryFrame = 0;

function scheduleDeferredDraw() {
  if (!deferredDraw || retryFrame) return;
  retryFrame = requestAnimationFrame(() => {
    retryFrame = 0;
    if (!deferredDraw || pressed !== null) return;
    drawAgentBody(undefined, true);
  });
}

function releasePress() {
  if (pressed === null) return;
  pressed = null;
  scheduleDeferredDraw();
}

function releaseWindow() {
  windowBlurred = true;
  pressed = null;
  scheduleDeferredDraw();
}

if (typeof document !== "undefined") {
  document.addEventListener("pointerdown", e => { windowBlurred = false; pressed = e.target instanceof Node ? e.target : null; }, true);
  for (const type of ["pointerup", "pointercancel", "dragend"]) document.addEventListener(type, releasePress, true);
  document.addEventListener("focusout", scheduleDeferredDraw, true);
  document.addEventListener("selectionchange", scheduleDeferredDraw);
  window.addEventListener("focus", () => { windowBlurred = false; });
  window.addEventListener("blur", releaseWindow);
}

/// Where the calls that can still run start, as the last draw worked it out.
let runsFrom = 0;

const UNFINISHED = new Set(["pending", "in_progress"]);

/// Whether the call at `at` runs in the agent's turn. An adapter may leave a
/// running call "pending", so both states count.
const callRuns = (status: string, at: number) => UNFINISHED.has(status) && at >= runsFrom && AGENT_ACTIVE.has(AG.page?.session.status);

// When this window first saw a call run, for nodes that do not date entries.
const toolStarts = new Map<string, number>();

/// A command in the background runs on after its turn ended.
const callLive = (status: string, at: number) => status === "in_progress" && backgroundedEntry(at) || callRuns(status, at);

/// Whether the follow of the open session carries the call at `at`: it takes none from before
/// where its window starts.
const inWindow = (at: number) => at >= (AG.open ? transcripts.peek(transcriptKey(AG.open))?.cursor.start ?? 0 : 0);

/// The call at `at` shows open or not. Open and cut, its body is read; while it runs, the follow
/// carries it instead, and a polled session or one past the follow's window reads what there is.
/// One that failed waits for Retry.
function showsBody(en: AgentEntry, at: number, open: boolean, live: boolean) {
  if (!open || !live) watchRunning(at, false);
  if (!open || !en.tool?.omitted) return;
  if (live && inWindow(at)) {
    watchRunning(at, true);
    // The set is sent again once a lost link is back.
    if (AG.link.lost || followsOpen()) return;
  }
  if (!opening.get(at)) void openAt(at);
}

/// What a cut body says meanwhile, and how to ask again. A running call's comes back with the link.
function pendingBody(at: number, live: boolean): { state: Loading | null; retry: (() => void) | null } {
  if (live && AG.link.lost) return { state: { kind: "failed", text: OFFLINE }, retry: null };
  return { state: opening.get(at), retry: () => readAgain(at) };
}

/// Reads the body at `at` once more. The row the reader pressed stays where it is, as when
/// it opened.
function readAgain(at: number) {
  const b = sessionBody();
  if (b) { b.stuck = false; b.awaiting = true; }
  void openAt(at);
}

/// Reads the body of the call at `at`, opened by a key rather than drawn.
export function loadStep(at: number) {
  const p = AG.page, en = p?.entries[at - p.earlier];
  if (en) showsBody(en, at, true, callLive(parseTool(imageLines(en.text).text).status, at));
}

/// A tool entry as one line: its mark and a short label ("Ran cargo test").
function toolData(en: AgentEntry, at: number, pictures: string): ToolActivity | null {
  const parsed = parseTool(imageLines(en.text).text), { title, status } = parsed;
  if (subagent(parsed.output)) return null;
  // A running file send names the bytes it has sent first.
  const { sent, output } = sentFiles(parsed.output);
  const failed = status === "failed", open = stepOpen(failed, at === newestStep, AG.steps.get(at));
  const backgrounded = status === "in_progress" && backgroundedEntry(at);
  const live = callLive(status, at);
  showsBody(en, at, open, live);
  // While the agent asks, the call it holds waits on the answer, not running.
  const waiting = live && !backgrounded && AG.page?.session.status === "asking";
  const label = stepLabel(en.text, live, open);
  const exit = failed ? exitCode(output) : null;
  const beep = beepCall(title);
  const long = title.includes("\n") || label.length > 80;
  const parts = rowParts(en.text, live, open, AG.page?.session.cwd);
  const inspected = !beep && isCommandCall(en.tool) && (!!en.tool?.name || parts.kind === "command");
  const key = `${AG.open?.machine_id ?? ""}\n${AG.open?.session ?? ""}\n${at}`;
  if (live && !toolStarts.has(key)) {
    if (toolStarts.size >= 200) {
      const oldest = toolStarts.keys().next().value;
      if (oldest !== undefined) toolStarts.delete(oldest);
    }
    toolStarts.set(key, Date.now());
  }
  const since = !live || waiting ? null : en.sent_at != null ? en.sent_at * 1000 : toolStarts.get(key) ?? null;
  if (!live) toolStarts.delete(key);
  // A call whose body was cut, or was read on opening it here, stays a row that opens.
  const cut = !!en.tool?.omitted, slim = cut || !!en.tool?.call && AG.steps.has(at);
  // A command may be cut at any width, so it always opens.
  const opens = slim || inspected || !!output || long || (beep ? !!beep.detail : parts.kind === "command");
  const published = AG.page ? toolArtifacts(en.text, AG.page.session.cwd).files.find(f => f.published) : undefined;
  const state = failed ? (exit != null ? `exit ${exit}` : "Failed") : status === "completed" ? "Done" : waiting ? "Waiting for you" : live ? "Running" : "";
  const keyboard = opens && (slim || inspected || parts.kind === "command");
  // A file the call names opens in the media pane, at most three of them.
  const media = mediaPaths(title).slice(0, 3);
  const common = { sentAt: en.sent_at ?? null, kind: "tool" as const, id: String(at), at, failed, open, artifact: published?.path ?? null, toggle: opens, keyboard, mark: waiting ? "waiting" : stepMark(status, live), media, pictures };

  if (beep) {
    // A Beep call's row shows the first line of its command or prompt; opened, all of it.
    const tail = tailLines(output), whole = AG.all.has(at);
    const more = !tail.cut ? null : whole ? "Show less" : `Show all ${tail.total === 1 ? "of it" : `${tail.total} lines`}`;
    const body: ToolBody | null = !open ? null
      : cut ? { kind: "pending", command: beep.detail ? { kind: "text", text: beep.detail } : null, ...pendingBody(at, live) }
      : { kind: "beep", detail: beep.detail || null, output: output ? { text: whole ? output : tail.shown, whole } : null, more };
    const head = { tip: beepLine(title) ?? title, label: live ? beep.doing : beep.done, machine: beep.machine, line: beep.detail && !open ? beep.detail.split("\n")[0] : null, status: [beep.files, live ? sent : null, state].filter(Boolean).join(" · "), since };
    return { ...common, body, layout: { kind: "beep", head } };
  }

  const wrapped = open && (parts.kind === "command" || long);
  const command = !wrapped ? null : parts.kind === "command" ? { kind: "shell" as const, html: cachedCommandHtml(parts.target) } : { kind: "text" as const, text: parts.target };
  const body: ToolBody | null = !open ? null
    : cut ? { kind: "pending", command: inspected ? null : command, ...pendingBody(at, live) }
    : inspected ? { kind: "details", details: toolDetails(en.tool, status, live, output) } : { kind: "row", command, output };
  const shown = { ...parts, target: inspected ? parts.target : wrapped ? "" : parts.target };
  return { ...common, body, layout: { kind: "standard", parts: shown, tip: commandOf(title), since } };
}

/// A tool entry's rows: its line, or a subagent's card with the pictures
/// its call showed.
export function toolRows(en: AgentEntry, at: number): ActivityRow[] {
  const { text, names } = imageLines(en.text);
  const pictures = names.map(n => entryPic(n)).join("");
  const tool = toolData({ ...en, text }, at, pictures);
  if (tool) return [tool];
  return [subActivity([at]), ...(pictures ? [{ kind: "pictures" as const, id: `sub:${at}`, at: null, folded: false, pictures }] : [])];
}

/// A subagent's call by session and place, as the window's maps key it.
const subKey = (at: number) => `${AG.open?.session}\n${at}`;

/// What the window saw of each subagent: when it started and ended, by
/// session and the call's place. Calls carry no times.
const subTimes = new Map<string, { start: number; live: boolean; end?: number }>();

/// A subagent's call as its parts: name, how it stands, its steps.
function subOf(at: number) {
  const p = AG.page!, en = p.entries[at - p.earlier];
  const { title, status, output } = parseTool(imageLines(en.text).text);
  const sub = subagent(output) ?? { count: 0, steps: [], result: output, model: null };
  // A linked subagent can keep working after its parent's turn ends.
  const working = sub.child ? sub.child.state === "working" : (status === "in_progress" || status === "pending") && (!!sub.session || AGENT_ACTIVE.has(p.session.status));
  // Timed from when this window saw it working, if it did.
  const key = subKey(at), now = Date.now();
  let seen = subTimes.get(key);
  if (!seen) {
    if (subTimes.size >= 200) {
      const oldest = subTimes.keys().next().value;
      if (oldest !== undefined) subTimes.delete(oldest);
    }
    subTimes.set(key, seen = { start: now, live: working });
  }
  if (!working && seen.live && seen.end == null) seen.end = now;
  const ms = !seen.live ? null : working ? now - seen.start : (seen.end ?? now) - seen.start;
  const [name, ...prompt] = title.split("\n");
  return { title: name, prompt: sub.child ? prompt.join("\n") : "", agent: sub.agent ?? "", status, working, failed: status === "failed", sub, html: en.html ?? null, ms, start: seen.start };
}

/// Subagents closed in the pane, by session and the call's place. The log keeps them.
const CLOSED_SUBS_KEY = "closed-subagents";
const CLOSED_SUBS_KEPT = 500;
const closedSubs = new Set<string>();
function loadClosedSubs() {
  closedSubs.clear();
  try { for (const key of JSON.parse(getItem(CLOSED_SUBS_KEY) ?? "[]")) if (typeof key === "string") closedSubs.add(key); } catch { /* none kept */ }
}
loadClosedSubs();
onStorageChange(key => { if (key === null || key === CLOSED_SUBS_KEY) loadClosedSubs(); });

/// The pane's list: the subagents shown in the log, less those closed.
function subData(at: number, inPane: boolean): SubagentRow {
    const x = subOf(at), kid = x.sub.child;
    const st = kid ? kidState(kid.state) : x.working ? "working" : x.failed ? "failed" : "done";
    const spent = kid?.tokens ? [`${tokenCount(kid.tokens)} tokens`, kid.cost != null ? money(kid.cost) : ""] : [];
    const s = AG.page?.session;
    const model = x.sub.model && s ? modelLabel(knownModels(s.machine_id, s.agent), x.sub.model) : null;
    const meta = [model, st, x.ms != null ? duration(x.ms) : "", kid ? "" : plural(x.sub.count, "step", "steps"), ...spent].filter(Boolean).join(" · ");
    const expanded = !kid && !x.sub.session && !!AG.steps.get(at);
    const p = AG.page, entry = p?.entries[at - p.earlier];
    if (entry) showsBody(entry, at, expanded, x.working);
    const result = !expanded ? null
      : entry?.tool?.omitted ? { kind: "pending" as const, ...pendingBody(at, x.working) }
      : x.html ? { kind: "html" as const, html: prepareInlineImages(answerHtml(linkedReply(x.html))) }
      : { kind: "text" as const, text: x.sub.result || "The agent has not provided a readable conversation yet." };
    const kidRow = kid ? childRow(sessions, kid.id, kid.key) : undefined;
    return { at, title: x.title, agent: x.agent, meta, mark: stepMark(x.working ? "in_progress" : x.status, x.working),
      background: !!kidRow?.background,
      target: kid ? { kind: "child", id: kid.id, key: kid.key } : x.sub.session ? { kind: "native" } : { kind: "summary" },
      dismiss: inPane && st !== "working" && st !== "needs you", stoppable: !!kid && (st === "working" || st === "needs you"),
      result,
      prompt: !inPane && x.prompt ? { text: x.prompt, open: AG.steps.get(at) ?? false } : null };
}

/// The sessions whose plan is opened to its steps.
const openPlans = new Set<string>();

/// The open session's plan above the message field.
function drawPlan(p: AgentPage) {
  const session = AG.open?.session ?? "", plan = planRows(p);
  if (!plan.length) return showAgentControl("steps", null);

  const open = openPlans.has(session), asking = p.session.status === "asking";
  const togglePlan = () => { if (!openPlans.delete(session)) openPlans.add(session); drawAgentBody(); };
  showAgentControlFor("steps", JSON.stringify([session, plan, open, asking]), () => <PlanTray plan={plan} open={open} asking={asking} toggle={togglePlan} toggleStep={toggleStep} />);
}

/// The plan's steps opened to their subagents, by session and the step's text.
const openSteps = new Set<string>();
const stepKey = (content: string) => `${AG.open?.session}\n${content}`;

/// Opens or folds the step at `index` of the open session's plan.
function toggleStep(index: number) {
  const step = AG.page?.plan[index];
  if (!step) return;

  const key = stepKey(step.content);
  if (!openSteps.delete(key)) openSteps.add(key);
  drawAgentBody();
}

/// The plan with the subagents of the entries shown under the step that
/// ran when each started.
function planRows(p: AgentPage): PlanRow[] {
  const under = new Map<number, number[]>();

  for (const at of subagentsShown(p)) {
    const sent = p.entries[at - p.earlier].sent_at;
    const step = sent == null ? null : stepAt(p.plan, sent);
    if (step != null) under.set(step, [...(under.get(step) ?? []), at]);
  }

  return p.plan.map((item, index) => {
    const ats = under.get(index) ?? [];
    const open = ats.length > 0 && openSteps.has(stepKey(item.content));
    return { status: item.status, content: item.content, count: ats.length, subs: open ? ats.map(at => ({ ...subData(at, true), dismiss: false })) : null };
  });
}

/// Child sessions of `p` with no card in the entries loaded in `p`: background
/// ones, and any started by a call the log does not show as one, such as from
/// the agent's shell.
function unshownChildren(p: AgentPage) {
  const seen = new Set<string>();

  for (const at of subagentsShown(p)) {
    const kid = subOf(at).sub.child;
    if (!kid) continue;
    seen.add(kid.id);
    if (kid.key) seen.add(kid.key);
    const matched = childRow(sessions, kid.id, kid.key);
    if (matched) seen.add(`${matched.machine_id}\0${matched.id}`);
  }

  familyMembers(p);
  const rows = familyRows();
  return rows
    .filter(row => {
      // A harness's own subagent always has its card in the log.
      if (row.reviewer || isNativeSession(row.id)) return false;
      const parent = startedBy(rows, row);
      if (!parent || parent.machine_id !== p.session.machine_id || parent.id !== p.session.id) return false;
      const full = row.machine_name ? `${row.id}@${machineName(row.machine_name)}` : row.id;
      return !seen.has(row.id) && !seen.has(full) && !seen.has(`${row.machine_id}\0${row.id}`);
    })
    .sort((a, b) => a.started_at - b.started_at);
}

function unshownChildRow(row: typeof sessions[number], index: number, kept: readonly FamilyMember[]): SubagentRow {
  const working = sessionRuns(row), asking = row.status === "asking";
  const st = asking ? "needs you" : working ? "working" : "done";
  const model = row.model ? modelLabel(knownModels(row.machine_id, row.agent), row.model) : null;
  const tokens = st === "done" ? kept.find(member => member.machine_id === row.machine_id && member.id === row.id)?.tokens : 0;
  const meta = [model, st, tokens ? `${tokenCount(tokens)} tok` : null].filter(Boolean).join(" · ");
  const id = row.machine_name ? `${row.id}@${machineName(row.machine_name)}` : row.id;
  return {
    at: -(index + 1),
    title: row.title || agentKind(row.agent).name,
    agent: row.machine_name ? `${row.agent} on ${row.machine_name}` : row.agent,
    meta,
    mark: asking ? "waiting" : working ? "running" : "done",
    background: !!row.background,
    target: { kind: "child", id, key: row.id },
    dismiss: false,
    stoppable: working || asking,
    result: null,
    prompt: null,
  };
}

function paneSubs(p: AgentPage) {
  const open = subagentsShown(p).filter(at => !closedSubs.has(subKey(at)));
  const kept = familyMembers(p);
  const rows = [...open.map(at => subData(at, true)), ...unshownChildren(p).map((row, index) => unshownChildRow(row, index, kept))].map(withProject);
  return { rows, count: rows.length };
}

/// `row` tagged with its project, when it works in another one than its parent.
function withProject(row: SubagentRow): SubagentRow {
  if (row.target.kind !== "child") return row;
  const kid = childRow(familyRows(), row.target.id, row.target.key);
  const project = kid?.parent?.independent ? sessionProject(kid)?.label : undefined;
  return project ? { ...row, project } : row;
}

/// Takes a finished subagent's row out of the pane.
export function closeSub(at: number) {
  closedSubs.add(subKey(at));
  setItem(CLOSED_SUBS_KEY, JSON.stringify([...closedSubs].slice(-CLOSED_SUBS_KEPT)));
  if (AG.page) drawPane(paneSubs(AG.page));
}

/// How an agent another agent started stands, as its card says.
function kidState(state: string) {
  return state === "working" ? "working" : state === "waiting_on_user" ? "needs you" : state === "ended" ? "ended" : "done";
}

/// Subagents started together as one card: "3 subagents · 2 working · 1 done".
function subActivity(ats: number[]): ActivityRow {
  const all = ats.map(subOf), working = all.filter(x => x.working).length, failed = all.filter(x => x.failed).length;
  const done = all.length - working - failed;
  const counts = [working && `${working} working`, done && `${done} done`, failed && `${failed} failed`].filter(Boolean).join(" · ");
  const heading = ats.length > 1 ? `${ats.length} ${all.every(x => x.sub.child) ? "agents started" : "subagents"}` : null;
  return { kind: "subagents", id: String(ats[0]), at: ats[0], heading, counts, rows: ats.map(at => subData(at, false)) };
}

/// How many subagents of the open session's log still work, not counting agents it started.
export function workingSubagents() {
  const p = AG.page;
  return p ? subagentsShown(p).filter(at => { const x = subOf(at); return x.working && !x.sub.child; }).length : 0;
}

/// Whether a subagent entry counts toward the session's running subagents:
/// non-assistant sessions include child sessions started with `start_agent`.
const countsAsSubagent = (p: AgentPage, x: ReturnType<typeof subOf>) =>
  (x.working || x.sub.child?.state === "waiting_on_user") && (!x.sub.child || !p.session.assistant);

/// How many subagents run for `p`, from its session state or its visible log.
function liveSubagents(p: AgentPage) {
  const shown = subagentsShown(p).filter(at => countsAsSubagent(p, subOf(at))).length
    + unshownChildren(p).filter(row => (row.background || !p.session.assistant) && (sessionRuns(row) || row.status === "asking")).length;
  return Math.max(p.session.subagents ?? 0, shown);
}

/// When this window first saw each background command running, by session and task.
const taskStarts = new Map<string, number>();

/// What the open session runs in the background: its working subagents and its
/// commands that are not a subagent's.
export function backgroundWork(p: AgentPage): BackgroundWork[] {
  const subs = subagentsShown(p), now = Date.now();
  const work: BackgroundWork[] = subs.flatMap(at => {
    const x = subOf(at);
    return countsAsSubagent(p, x) ? [{ target: { kind: "subagent" as const, at }, title: x.title, start: x.start }] : [];
  });

  for (const task of openTasks()) {
    const key = `${AG.open?.session}\n${task.id}`;
    if (!runs(task)) { taskStarts.delete(key); continue; }
    if (task.entry != null && subs.includes(task.entry)) continue;

    let start = taskStarts.get(key);
    if (start == null) taskStarts.set(key, start = now);
    work.push({ target: { kind: "command" }, title: task.name || task.description, start });
  }

  return work;
}

/// The places of the subagents' calls among the entries shown.
function subagentsShown(p: AgentPage) {
  const out: number[] = [];
  for (let i = 0; i < p.entries.length; i++) if (subCall(p.entries[i])) out.push(p.earlier + i);
  return out;
}

/// An image a user entry carried: the one sent from here, the one read
/// from the session's machine by its key (an empty tile while it loads),
/// or its name when neither can be.
function entryPic(n: string, original: string | null = null) {
  const key = /^image-([0-9a-f]{16})$/.exec(n)?.[1];
  const sent = (AG.open && agentPics.get(`${AG.open.session}\n${n}`)) || undefined;
  return picTile(n, sent, key ? agentThumbs.get(key) : undefined, original);
}

/// A picture a prompt names by its path on the session's machine, read from
/// there (`fillInlineImages`). The path is encoded so `:` and `#` stay in it.
function pathPic(path: string) {
  const name = esc(baseName(path));
  return `<img class="pic" src="${esc(path.split("/").map(encodeURIComponent).join("/"))}" alt="${name}" title="${name}">`;
}

/// The thought still arriving, by its place, which shows "Thinking"; set
/// by each draw of the turns.
let liveAt: number | null = null;
/// The running turn thinks: a thought streams or is about to.
let thinking = false;

/// Thoughts start folded because the progress line already shows what
/// the agent thinks. The reader's choice stays as the group grows or ends.
function thoughtRow(en: AgentEntry, at: number, live: boolean): ActivityRow {
  const key = `${AG.open?.session ?? ""}:${at}`;
  const open = !!AG.open && turnsOf(AG.open.session).thoughts.has(at);
  if (live) trackLive(key);
  return { kind: "thought", id: String(at), key, at, text: en.text, content: en.html ?? null, ms: en.ms ?? null, live, open };
}

/// An entry's rows, by its kind.
function entryRows(en: AgentEntry, at: number): TranscriptRow[] {
  // Folded places draw nothing until a fold has a row of its own.
  if (en.kind === "folded") return [];
  if (en.kind === "thought") return [thoughtRow(en, at, at === liveAt)];
  // Codex echoes answered questions as a message: show them as answered.
  const answers = en.kind === "user" ? answeredQuestions(en.text) : null;
  if (answers) return [{ kind: "note", id: `answers:${at}`, at, value: { kind: "answers", items: answers } }];
  if (en.kind === "user") return userRows(en, at);
  if (en.kind === "agent") return agentReply(en, at);
  if (en.kind === "tool") {
    // A call that asked shows the question and the answer, unless the session's own entry does.
    const p = AG.page, asked = p && !askedShown(p.entries, at, p.earlier) ? askedAnswers(en) : null;
    return asked ? [{ kind: "note", id: `answers:${at}`, at, value: { kind: "answers", items: asked } }] : toolRows(en, at);
  }
  const marker = "[conversation compacted]";
  if (en.kind === "other" && (en.text.trim() === marker || en.text.startsWith(marker + "\n"))) {
    return [{ kind: "note", id: `compacted:${at}`, at, value: { kind: "compacted", summary: en.text.slice(marker.length).trim() || null } }];
  }
  // The files a turn's commands made: one file as "Made x.md", several as a
  // folded "Made 11 files" that opens to their names by kind.
  const files = AG.page ? madeFiles(en.text, AG.page.session.cwd) : null;
  if (files) return [{ kind: "note", id: `made:${at}`, at, value: { kind: "made", files, open: !!AG.open && turnsOf(AG.open.session).made.has(at) } }];
  return [{ kind: "note", id: `other:${at}`, at, value: { kind: "other", text: en.text } }];
}

function userRows(en: AgentEntry, at: number): (PromptRow | ContextRow)[] {
  // Beep's context, what another session sent and what a child came to
  // get rows of their own, never the user's box.
  const parts = promptParts(en.text);
  let child = 0;
  const others = parts.flatMap((p, index): ContextRow[] => p.kind === "context"
    ? [{ kind: "context", id: `${at}:${index}`, type: "context", text: p.text }]
    : p.kind === "session"
      ? [{ kind: "context", id: `${at}:${index}`, type: "session", ...messageSource(p.id, p.name), html: linkified(p.text) }]
      : p.kind === "child"
        ? [((): ContextRow => {
          const row = childRow(sessions, p.id);
          const body = en.child_html?.[child++];
          return { kind: "context", id: `${at}:${index}`, type: "child", part: p, body: body != null ? answerHtml(body) : `<p>${linkified(p.text).replace(/\n/g, "<br>")}</p>`, agent: row?.agent ?? null, ...messageSource(p.id, p.name) };
        })()]
        : []);
  const own = parts.filter(p => p.kind === "user").map(p => p.text).join("\n");
  if (!own && others.length) return others;
  const { names, text: words } = imageLines(own);
  // The user's words come as Markdown HTML, its pasted blocks folded;
  // the ones the reader opened stay open.
  // A message just sent has no HTML until the next read: its text shows meanwhile.
  const fallbackParagraph = (part: string) =>
    esc(part)
      .replace(/\[((?:\\.|[^[\]])+)\]\((beep:\/\/(?:model|session)\/[^)\s&]+)(?: &quot;(?:\\.|[^&])*&quot;)?\)/g,
        (_, rawLabel: string, href: string) => `<a href="${href}">${rawLabel.replace(/\\([\\[\]])/g, "$1")}</a>`)
      .replace(/\n/g, "<br>");
  const html = en.html ?? (words ? words.split(/\n\s*\n/).map(part => `<p>${fallbackParagraph(part)}</p>`).join("") : "");
  const said = html.replace(/data-paste="(\d+)"/g, (m, i) => AG.opened.has(`${at}:${i}`) ? `${m} open` : m);
  const attachments = promptAttachments(said);
  const originals = attachmentPictures(attachments.files, names.length);
  // A prompt read back from the agent's own file names its pictures by path
  // only. As many as a message carries show; a larger batch stays a list.
  const named = names.length ? [] : attachments.files.filter(isPicture);
  const byPath = named.length <= AGENT_MAX_IMAGES ? named : [];
  const files = attachments.files.filter(path => !originals.includes(path) && !byPath.includes(path));
  const pictures = names.map((name, i) => entryPic(name, originals[i] ?? null)).join("") + byPath.map(pathPic).join("");
  const prompt: PromptRow = { sentAt: en.sent_at ?? null, kind: "prompt", row: String(at), html: attachments.html, files, pictures };
  return [...others, prompt];
}

function messageSource(id: string, name: string): { name: string; project: string | null } {
  const source = childRow(sessions, id);
  return {
    name: source?.title || name,
    project: source ? sessionProject(source)?.label || folderName(source.cwd) || null : null,
  };
}

/// What this window knows of a session's turns: the ones it has seen, when it
/// saw a turn start or end (entries carry no times), the turn running at the
/// last draw, and the tool sections opened to their steps.
interface TurnMemory {
  /// The turns seen, by their place, with the message each starts with.
  known: Map<number, string | null>;
  starts: Map<number, number>;
  ends: Map<number, number>;
  running: number | null;
  /// Tool sections opened, by their first entry, and turns opened: a manager's
  /// by its key, a finished one's by `turnMark`.
  opened: Set<number>;
  /// Running tool sections the reader folded, by their first entry.
  closed: Set<number>;
  /// The turns drawn open at the last draw because they worked, by their keys.
  live: Set<number>;
  /// The thoughts opened to their text.
  thoughts: Set<number>;
  /// The runs of calls opened, by their first call.
  runs: Set<number>;
  /// The notes of made files opened, by their place in the session.
  made: Set<number>;
  /// How many turns the node had ended, and where the calls of the one after them start.
  work: { ended: number; from: number } | null;
}

const turnMemory = new Map<string, TurnMemory>();
const KEPT_TURN_MEMORY = 16;

export function turnsOf(session: string) {
  let m = turnMemory.get(session);
  if (m) {
    turnMemory.delete(session);
    turnMemory.set(session, m);
    return m;
  }
  m = { known: new Map(), starts: new Map(), ends: new Map(), running: null, live: new Set(), opened: new Set(), closed: new Set(), thoughts: new Set(), runs: new Set(), made: new Set(), work: null };
  turnMemory.set(session, m);
  while (turnMemory.size > KEPT_TURN_MEMORY) {
    const oldest = turnMemory.keys().next().value;
    if (oldest === undefined) break;
    turnMemory.delete(oldest);
  }
  return m;
}

/// Notes the turns that started or ended since the last draw. The turns
/// there at the first draw started before this window looked. A log the node
/// wrote again from the start, as when it resumes a session after a restart,
/// holds other turns at the same places: what was noted of the old one goes.
function noteTurns(session: string, turns: Turn[], prompt: (t: Turn) => string | null, running: number | null): TurnMemory {
  const held = turnsOf(session);
  if (turns.some(t => held.known.has(t.key) && held.known.get(t.key) !== prompt(t))) turnMemory.delete(session);

  const m = turnsOf(session), now = Date.now(), first = !m.known.size;
  // A turn older than the ones known was read from further back, not seen starting.
  const newest = Math.max(-1, ...m.known.keys());

  for (const t of turns) {
    if (!m.known.has(t.key) && !first && t.key > newest) m.starts.set(t.key, now);
    m.known.set(t.key, prompt(t));
  }

  if (m.running != null && m.running !== running && !m.ends.has(m.running)) m.ends.set(m.running, now);
  m.running = running;

  return m;
}

/// A turn the reader opened that went on, without a user message, keeps its
/// mark at its new end.
function carryMarks(m: TurnMemory, entries: AgentEntry[], offset: number, turns: Turn[]) {
  for (const t of turns) {
    const first = t.user ?? t.key, mark = turnMark(entries, t, offset), end = turnEnd(entries, t, offset);

    for (const old of m.opened) {
      if (old >= 0 || old === mark || -1 - old < first || -1 - old > end) continue;
      m.opened.delete(old);
      m.opened.add(mark);
    }
  }
}

/// A turn that worked at the last draw and no longer does folds, unless the
/// reader opened something in it or has scrolled up into it: then it stays open.
function noteLive(m: TurnMemory, entries: AgentEntry[], offset: number, turns: Turn[], live: Set<number>) {
  for (const t of turns) {
    if (!m.live.has(t.key) || live.has(t.key)) continue;
    const first = t.user ?? t.key, last = t.answer.at(-1) ?? t.steps.at(-1) ?? first;
    const within = (at: number) => at >= first && at <= last;
    const opened = [m.opened, m.thoughts, m.runs, openedSteps()].some(set => [...set].some(within));
    if (opened || readerIn(t.key)) m.opened.add(turnMark(entries, t, offset));
  }

  m.live = live;
}

/// Whether the reader is in the turn `key`: focus, a selection or a pressed
/// pointer in it, which also holds its redraw back, or away from the end with
/// it in view.
function readerIn(key: number) {
  const b = sessionBody();
  const el = b?.querySelector<HTMLElement>(`.agturn[data-find-key="t${key}"]`);
  if (!b || !el) return false;

  const sel = getSelection();
  const held = [document.activeElement, pressed, ...(sel && !sel.isCollapsed ? [sel.anchorNode, sel.focusNode] : [])];
  if (held.some(node => node && el.contains(node))) return true;
  if (b.stuck !== false) return false;

  const view = b.getBoundingClientRect(), turn = el.getBoundingClientRect();
  return turn.bottom > view.top && turn.top < view.bottom;
}

/// Reads what the folds of `ats` stand for, at most 4 at a time, and draws.
/// Throws when one could not be read.
export async function loadFolds(ats: number[]) {
  const session = AG.open;
  await Promise.all(ats.map(at => openAt(at)));
  if (AG.open !== session || !ats.length) return;
  drawAgentBody(rowInView());
  if (ats.some(at => opening.get(at)?.kind === "failed")) throw new Error("folds not read");
}

/// The turns Find opened, by their log units' keys, to fold when it closes.
const foundTurns = new Map<string, { opened: Set<number>; mark: number }>();

/// Opens the finished turn `key`, which holds a match its folded rows do not.
export function openFoundTurn(key: string) {
  const p = AG.page, o = AG.open;
  if (!p || !o) return;
  const t = splitTurns(p.entries, p.earlier).find(t => `t${t.key}` === key), m = turnsOf(o.session);
  // A turn that works is open already.
  if (!t || m.live.has(t.key)) return;

  const { hidden } = foldTurn(p.entries, t, p.earlier, openedSteps(), () => false);
  const mark = turnMark(p.entries, t, p.earlier);
  if (!hidden.length || m.opened.has(mark)) return;

  const keep = rowInView();
  m.opened.add(mark);
  foundTurns.set(key, { opened: m.opened, mark });
  drawAgentBody(keep);
}

/// Find closed: the turns it opened fold again, but the one of its current match.
export function closeFoundTurns(current: string | null) {
  let folded = false;

  for (const [key, { opened, mark }] of foundTurns) {
    if (key !== current) folded = opened.delete(mark) || folded;
  }

  foundTurns.clear();
  if (folded) drawAgentBody(rowInView());
}

/// Where the calls that can still run start. A message sent while the agent
/// works joins the node's turn. Once that turn ends, what it left unfinished
/// was stopped. The node says when: its count of ended turns grows. Without an
/// earlier count, or for a session it does not run, the entries tell.
function noteWork(m: TurnMemory, p: AgentPage, turns: Turn[]) {
  const { status, external } = p.session, end = p.earlier + p.entries.length;
  const works = AGENT_ACTIVE.has(status) && status !== "starting";
  const newest = external || !m.work ? workingTurn(p.entries, turns, p.earlier) : turns.at(-1);

  if (external || status === "starting" || m.work?.ended !== p.turns) m.work = { ended: p.turns, from: works ? newest?.key ?? end : end };

  return m.work.from;
}

/// Notes what is open on `old`, the open session's page, which is read anew as its rows moved.
/// The returned function opens the same on the page that came.
export function keepOpen(old: AgentPage) {
  const o = AG.open;

  return (next: AgentPage) => {
    if (!o || AG.open !== o) return;
    const place = movedPlaces(old, next), m = turnsOf(o.session);
    const hash = (en: AgentEntry | undefined) => en?.fold?.first || (en?.kind === "tool" ? en.tool?.call : 0) || 0;
    // The call at `at` is gone, and another entry is where it would have moved: nothing opens there.
    const gone = (at: number) => {
      const was = hash(old.entries[at - old.earlier]), now = next.entries[place(at) - next.earlier];
      return !!was && !!now && !now.fold && now.kind !== "folded" && hash(now) !== was;
    };
    // A finished turn is kept by `turnMark`, which is below zero.
    const moved = (key: number) => key < 0 ? -1 - place(-1 - key) : place(key);
    const steps = [...AG.steps];
    AG.steps.clear();
    for (const [at, open] of steps) if (!gone(at)) AG.steps.set(place(at), open);

    // A section or run is kept by its first call, which may not be the one that was first before.
    const first = (at: number) => {
      const step = (i: number) => ["tool", "thought", "folded"].includes(next.entries[i - next.earlier]?.kind ?? "");
      while (step(at) && step(at - 1)) at--;
      return at;
    };

    for (const set of [AG.all, m.opened, m.closed, m.runs, m.thoughts, m.made, m.live]) {
      const held = [...set].filter(key => key < 0 || !gone(key)).map(moved);
      set.clear();
      for (const key of held) set.add(key);
      if (set === m.opened || set === m.closed || set === m.runs) for (const key of held) if (key >= 0) set.add(first(key));
    }
  };
}

/// The places of the tool rows the reader opened.
const openedSteps = () => new Set([...AG.steps].filter(([, open]) => open).map(([at]) => at));

/// The newest step of the running turn, which starts open when it failed.
export let newestStep: number | null = null;

/// When each turn shown started, by its message's place, as the last draw
/// worked it out; for the Artifacts tab.
const turnStarts = new Map<number, number>();

/// The row in place of what the fold at `at` stands for, which it reads: a
/// spinner, then what went wrong and a retry that leaves focus on the heading
/// `head`.
function foldRow(at: number, head: number): ActivityRow {
  if (!opening.get(at)) void openAt(at);
  return { kind: "steps", id: `fold:${at}`, at, state: opening.get(at), retry: () => {
    readAgain(at);
    sessionBody()?.querySelector<HTMLElement>(`.hd[data-turn="${head}"]`)?.focus({ preventScroll: true });
  } };
}

/// Rows for `ats` in order: subagents started one after another as one
/// card, and finished calls of one kind in a row as one line that opens
/// to them ("Read 6 files"). Adjacent thoughts share one expandable row.
/// A fold among them is read, under the heading `head`; with none it draws nothing.
function rowsOf(p: AgentPage, ats: number[], head: number | null = null) {
  const out: TranscriptRow[] = [];
  let run: number[] = [];
  const isSub = (at: number) => subCall(p.entries[at - p.earlier]);
  const flush = () => { if (run.length) out.push(subActivity(run)); run = []; };
  const groups = toolRuns(p.entries, ats, p.earlier, openedSteps());

  for (const group of groupThoughts(p.entries, groups, p.earlier)) {
    const at = group[0];

    if (p.entries[at - p.earlier].kind === "thought") {
      flush();
      out.push(thoughtRow(mergedThought(p.entries, group, p.earlier), at, liveAt != null && group.includes(liveAt)));
      continue;
    }

    if (p.entries[at - p.earlier].fold) {
      flush();
      if (head !== null) out.push(foldRow(at, head));
      continue;
    }

    if (group.length > 1) { flush(); out.push(runRow(p, group)); continue; }
    if (isSub(at)) { run.push(at); continue; }
    flush();
    const en = p.entries[at - p.earlier];
    out.push(...entryRows(en, at));
  }

  flush();
  return out;
}

function linkedReply(html: string) {
  return markWarnings(linkCodeSessions(linkCodeFiles(linkImagePaths(html).html), sessions, AG.page?.session));
}

function agentReply(en: AgentEntry, at: number): (ReplyRow | BlockedRow)[] {
  const { text, names } = imageLines(en.text);
  const pics = names.length ? `<span class="pics">${names.map(n => entryPic(n)).join("")}</span>` : "";
  const html = en.html ?? esc(text);
  const block = blockedReply(text, html);
  const body = block?.html ?? html;
  const replies: (ReplyRow | BlockedRow)[] = body || pics ? [{ kind: "reply", sentAt: en.sent_at ?? null, row: String(at), markdown: !!en.html, html: (en.html ? answerHtml(linkedReply(body)) : linkedReply(body)) + pics, text: (block ? text.slice(0, text.lastIndexOf(block.error)) : text).trim(), copy: false }] : [];
  if (block) replies.push({ kind: "blocked", id: `${at}:blocked`, message: block.error });
  return replies;
}

/// Calls of one kind in a row as one line, the first few targets beside
/// it; it opens in place, and stays open across redraws.
function runRow(p: AgentPage, ats: number[]): ActivityRow {
  const en = (at: number) => p.entries[at - p.earlier];
  const kind = toolKind(en(ats[0]).text);
  const names = ats.map(at => baseName(rowParts(en(at).text).target)).filter(Boolean);
  const shown = names.slice(0, 3).join(", ") + (names.length > 3 ? ` and ${names.length - 3} more` : "");
  const open = !!AG.open && turnsOf(AG.open.session).runs.has(ats[0]);
  const tools = ats.flatMap(at => toolRows(en(at), at));
  return { kind: "run", id: String(ats[0]), at: ats[0], toolKind: kind, label: runLabel(kind, ats.length), summary: shown, open, tools } satisfies ActivityRow;
}

/// The rows of the finished turns last drawn, per session, and what they were
/// drawn with; anything else changed and they are worked out again.
type KeptTurns = Map<number, { entries: AgentEntry[]; texts: string[]; rows: readonly TranscriptRow[] }>;

interface KeptRows {
  scope: { session: string; status: string; subagents: number; earlier: number; sessions: typeof sessions; toggles: string; opened: number; manager: boolean; base: string | null; log: ActivityLog | null };
  turns: KeptTurns;
  /// The same turns as Find searches them.
  finds: KeptTurns;
}
const KEPT_ROWS = 2;
const keptRowsBySession = new Map<string, KeptRows>();

/// Drops cached transcript rows for sessions other than `keepSession` when a window hides.
export function trimLogView(keepSession: string | null) {
  for (const key of [...keptRowsBySession.keys()]) {
    if (key !== keepSession) keptRowsBySession.delete(key);
  }
  if (openPlans.size > 64) {
    for (const key of [...openPlans]) {
      if (key !== keepSession) openPlans.delete(key);
    }
  }
  if (openSteps.size > 128) {
    const prefix = keepSession ? `${keepSession}\n` : null;
    for (const key of [...openSteps]) {
      if (!prefix || !key.startsWith(prefix)) openSteps.delete(key);
    }
  }
}

function toggleSignature(m: TurnMemory) {
  if (!m.opened.size && !m.closed.size && !m.thoughts.size && !m.runs.size && !m.made.size && !AG.steps.size && !AG.opened.size && !AG.all.size) return "";
  return JSON.stringify([[...m.opened], [...m.closed], [...m.thoughts], [...m.runs], [...m.made], [...AG.steps], [...AG.opened], [...AG.all]]);
}

/// A tool entry's parts, read once per entry and text; null for other entries.
const toolPartsRead = new WeakMap<AgentEntry, { text: string; parts: ReturnType<typeof parseTool>; sub: boolean }>();
function toolRead(en: AgentEntry) {
  if (en.kind !== "tool") return null;
  let read = toolPartsRead.get(en);

  if (read?.text !== en.text) {
    const parts = parseTool(en.text);
    read = { text: en.text, parts, sub: !!subagent(parts.output) };
    toolPartsRead.set(en, read);
  }

  return read;
}
/// A manager's session: an assistant chat in a project's own folder. The phone keeps tool rows.
const managerSession = (s: AgentPage["session"]) => !onPhone() && isManagerChat(s, state.home?.projects ?? []);

/// A subagent or child session: shows grouped live tool progress expanded by default.
export const subagentSession = (s: AgentPage["session"]) => isNativeSession(s.id) || !!s.parent || !!parentSession(s);

const BARE = { target: "", status: "", output: "", description: null, diffs: [], child: null, background: false, review: false, beep: null } as const;
const REVIEW_TOOL = /^(?:mcp__beep__)?review$/i;

/// What a step was read from: an entry is read again only when its text or turn change, or what
/// it names (a child's title, a command now in the background) does. `kid` is the child a call
/// started, found when it was read, so a read that holds needs no parse.
interface StepRead { text: string; turn: number; name: string; background: boolean; kid: { id: string; key: string; first: string } | null; step: Step | null }
const stepsRead = new WeakMap<AgentEntry, StepRead>();

/// An entry as the activity log's step. Thoughts are no step.
function managerStep(p: AgentPage, at: number, turn: number): Step | null {
  const en = p.entries[at - p.earlier], time = en.sent_at ?? null;
  const held = stepsRead.get(en);
  const fresh = !!held && held.text === en.text && held.turn === turn;
  if (en.kind === "tool") return toolStep(en, at, turn, fresh ? held : undefined);
  if (fresh && held.step) return held.step;
  const step: Step | null = en.kind === "agent" ? { ...BARE, at, turn, kind: "say", text: en.text, time }
    : en.kind === "other" ? { ...BARE, at, turn, kind: "note", text: en.text, time } : null;
  stepsRead.set(en, { text: en.text, turn, name: "", background: false, kid: null, step });
  return step;
}

function toolStep(en: AgentEntry, at: number, turn: number, held: StepRead | undefined): Step {
  const name = held?.kid ? childRow(sessions, held.kid.id, held.kid.key)?.title || held.kid.first : "";
  const background = backgroundedEntry(at);
  if (held?.step && held.name === name && held.background === background) return held.step;

  const { title, status, output } = parseTool(imageLines(en.text).text), sub = subagent(output);
  const [first, ...prompt] = title.split("\n");
  const kidName = sub?.child ? childRow(sessions, sub.child.id, sub.child.key)?.title || first : "";
  const kind = toolKind(en.text);
  const target = kind === "command" ? commandText(en.tool) ?? rowParts(en.text).target : rowParts(en.text).target;
  const kid = sub?.child ? { id: sub.child.id, key: sub.child.key, name: kidName, state: sub.child.state, prompt: prompt.join("\n") } : null;
  const call = sub?.child ? null : beepToolCall(en.tool);
  const fallback = call?.id ? `agent ${call.id.split("@")[0].slice(0, 4)}` : "";
  const agentName = call?.id ? childRow(sessions, call.id)?.title || fallback : "";
  const beep: Step["beep"] = call ? { tool: call.tool, agent: call.id ? { id: call.id, key: "", name: agentName } : null, machine: call.machine } : null;
  const step: Step = {
    at, turn, kind, text: stepLabel(en.text), target, status, output: sub ? "" : output, description: argText(en.tool, "description"),
    diffs: diffBlocks(output).map(d => ({ path: d.path, added: d.added, removed: d.removed })), child: kid,
    background: background || runsInBackground(en.tool), review: REVIEW_TOOL.test(en.tool?.name ?? "") || /^Beep: Review(?: |$)/.test(title), beep, time: en.sent_at ?? null,
  };
  const named = sub?.child ? { id: sub.child.id, key: sub.child.key, first } : call?.id ? { id: call.id, key: "", first: fallback } : null;
  stepsRead.set(en, { text: en.text, turn, name: kidName || agentName, background, kid: named, step });
  return step;
}

/// The steps of a prompt's child notes, read again only when the message or a child's title changes: the
/// sessions given to the manager first, then the reports of the rest.
const reportsRead = new WeakMap<AgentEntry, { text: string; turn: number; names: string; steps: Step[] }>();

function reportSteps(p: AgentPage, t: Turn): Step[] {
  const en = t.user == null ? null : p.entries[t.user - p.earlier];
  if (!en || en.kind !== "user" || t.user == null || !en.text.includes("<beep-child")) return [];
  const kids = promptParts(en.text).flatMap(part => part.kind === "child" ? [part] : []);
  const names = kids.map(kid => childRow(sessions, kid.id)?.title || kid.name).join(", ");
  const held = reportsRead.get(en);
  if (held && held.text === en.text && held.turn === t.key && held.names === names) return held.steps;
  const at = t.user;
  const stepOf = (kind: "adopt" | "report", own: typeof kids): Step[] => !own.length ? [] : [{ ...BARE, at, turn: t.key, kind, text: own.map(kid => childRow(sessions, kid.id)?.title || kid.name).join(", "), target: own.map(kid => kid.id).join(" "), child: { id: own[0].id, key: "", name: childRow(sessions, own[0].id)?.title || own[0].name, state: own[0].state, prompt: "" }, time: en.sent_at ?? null }];
  const steps = [...stepOf("adopt", kids.filter(kid => kid.state === "adopted")), ...stepOf("report", kids.filter(kid => kid.state !== "adopted"))];
  reportsRead.set(en, { text: en.text, turn: t.key, names, steps });
  return steps;
}

function managerLog(p: AgentPage, turns: Turn[], session: string) {
  return sessionLog(session, turns.flatMap(t => [...reportSteps(p, t), ...t.steps.map(at => managerStep(p, at, t.key))].filter((step): step is Step => !!step)));
}

/// The lines last drawn for a session, so a line is new only when a later draw adds it.
let drawnLines: { session: string; ids: Set<string> } | null = null;

function newLines(log: ActivityLog, session: string) {
  const ids = new Set(log.items.flatMap(item => item.kind === "line" ? [item.id] : []));
  const known = drawnLines?.session === session ? drawnLines.ids : null;
  drawnLines = { session, ids };
  return known ? new Set([...ids].filter(id => !known.has(id))) : new Set<string>();
}

interface ManagerView { log: ActivityLog; base: string | null; fresh: ReadonlySet<string>; runs: ReadonlySet<number> }

/// A manager's turn as activity rows: its lines when open, then what it answered. Null for a turn
/// with no calls and no report, which keeps its usual rows.
function managerRows(p: AgentPage, t: Turn, open: boolean, view: ManagerView) {
  const mine = view.log.items.filter(item => item.turn === t.key);
  const worked = t.steps.some(at => p.entries[at - p.earlier].kind === "tool");
  if (!worked && !mine.some(item => item.kind === "line" && /^(?:report|adopt):/.test(item.id))) return null;
  const lines: TranscriptRow[] = !worked || open ? mine.flatMap((item): TranscriptRow[] => {
    if (item.kind === "phase") return [{ kind: "phase", id: `phase:${item.at}`, text: item.text }];
    if (item.kind === "note") return rowsOf(p, [item.at]);
    const on = item.ats.length > 0 && view.runs.has(item.at), en = p.entries[item.at - p.earlier];
    const html = item.say && en?.kind === "agent" ? answerHtml(linkedReply(en.html ?? `<p>${esc(en.text)}</p>`)) : null;
    return [{ kind: "outcome", id: item.id, line: item, open: on, fresh: view.fresh.has(item.id), html, commitBase: view.base, tools: on ? item.ats.flatMap(at => toolRows(p.entries[at - p.earlier], at)) : [] }];
  }) : [];
  const stats = turnStats(view.log, t.key);
  const text = [plural(stats.steps, "step", "steps"), stats.agents ? plural(stats.agents, "agent", "agents") : "", stats.added || stats.removed ? `+${stats.added} -${stats.removed}` : ""].filter(Boolean).join(" · ");
  return { rows: [...lines, ...rowsOf(p, t.answer)], stats: text, foldable: worked };
}

const toolParts = (en: AgentEntry) => toolRead(en)?.parts ?? null;
/// Whether a tool entry started a subagent.
const subCall = (en: AgentEntry) => toolRead(en)?.sub ?? false;

/// The log in turns: each message, then a heading with how long the agent
/// worked, then its work and its answer. A turn's rows are worked out only
/// when it is drawn (logwindow.ts). With `news` a finished turn before the
/// last whose entries stayed keeps the rows it had.
function turnUnits(p: AgentPage, news: boolean): Unit[] {
  const s = p.session, subagents = liveSubagents(p);
  const turnError = p.error ? cleanTurnError(p.error) : null;
  const active = AGENT_ACTIVE.has(s.status) || (!turnError && sessionRuns({ status: s.status, subagents }));
  const sessionId = AG.open?.session ?? s.id;
  newestStep = null;
  thinking = false;
  turnStarts.clear();
  const turns = splitTurns(p.entries, p.earlier), lastTurn = turns.at(-1);
  const manager = managerSession(s), subSession = subagentSession(s);
  const base = manager ? forgeLinks(projectOf(s, state.home?.projects ?? [])?.url, null)[0]?.url ?? null : null;
  const mlog = manager ? managerLog(p, turns, sessionId) : null;
  const rows = (at: number) => entryRows(p.entries[at - p.earlier], at);
  const entry = (at: number) => p.entries[at - p.earlier];
  if (turnError && lastTurn?.answer.length) {
    const echoed = lastTurn.answer.at(-1);
    if (echoed !== undefined && entry(echoed).kind === "agent" && entry(echoed).text.trim() === turnError) {
      lastTurn.answer = lastTurn.answer.slice(0, -1);
    }
  }
  const said = (at: number) => { const en = entry(at); return en.kind === "user" && en.text.trim() ? en.text.trim() : null; };
  const prompt = (t: Turn) => t.user == null ? null : said(t.user);
  // By its place: a message sent again leaves its turn, and what the reader opened stays.
  const m = noteTurns(sessionId, turns, t => said(t.key), active && lastTurn ? lastTurn.key : null);
  runsFrom = noteWork(m, p, turns);
  // The calls that still run stay in view, also under a message sent meanwhile.
  const unfinished = turns.filter(t => t.key >= runsFrom).flatMap(t => t.steps.filter(at => {
    const read = toolRead(entry(at));
    return !!read && !read.sub && callRuns(read.parts.status, at) && !backgroundedEntry(at);
  }));
  /// A turn that works is open: the running one, and one whose calls still run.
  const works = (t: Turn) => (active && t === lastTurn) || t.steps.some(at => unfinished.includes(at));
  carryMarks(m, p.entries, p.earlier, turns.filter(t => !works(t)));
  noteLive(m, p.entries, p.earlier, turns, new Set(turns.filter(works).map(t => t.key)));
  // A reader away from the end of a running manager turn stays in it: it does not fold when it ends.
  if (mlog && lastTurn && active && sessionBody()?.stuck === false) m.opened.add(lastTurn.key);
  const view: ManagerView | null = mlog ? { log: mlog, base, fresh: newLines(mlog, sessionId), runs: turnsOf(sessionId).runs } : null;
  const scope = { session: sessionId, status: s.status, subagents, earlier: p.earlier, sessions, toggles: toggleSignature(m), opened: opening.revision(), manager, base, log: mlog };
  const heldRows = keptRowsBySession.get(sessionId);
  const same = !!heldRows && (news || !scope.toggles || heldRows.scope.toggles === scope.toggles)
    && (Object.keys(scope) as (keyof typeof scope)[]).every(k => heldRows.scope[k] === scope[k]);
  let kept: KeptRows;
  if (same) {
    kept = heldRows;
    keptRowsBySession.delete(sessionId);
    keptRowsBySession.set(sessionId, kept);
  } else {
    kept = { scope, turns: new Map(), finds: new Map() };
    keptRowsBySession.delete(sessionId);
    keptRowsBySession.set(sessionId, kept);
    for (const old of keptRowsBySession.keys()) {
      if (keptRowsBySession.size <= KEPT_ROWS) break;
      keptRowsBySession.delete(old);
    }
  }
  liveAt = lastTurn ? liveThought(p.entries, lastTurn, active, p.earlier) : null;
  return turns.map(t => ({ key: `t${t.key}`, rows: t === lastTurn ? turnRows(t) : keptTurn(t, turnRows(t)), find: t === lastTurn ? () => turnRows(t, true)() : keptTurn(t, () => turnRows(t, true)(), kept.finds), prompt: prompt(t) }));

  /// The rows of a turn before the last: those it had while its entries stay, once none runs.
  function keptTurn(t: Turn, rows: () => TranscriptRow[], drawn = kept.turns): () => readonly TranscriptRow[] {
    return () => {
      const entries = [...(t.user == null ? [] : [t.user]), ...t.steps, ...t.answer].map(entry);
      const held = drawn.get(t.key);
      if (held && held.entries.length === entries.length && held.entries.every((en, i) => en === entries[i] && held.texts[i] === en.text)) return held.rows;
      const made = rows();
      // A call that runs, or a subagent, shows a clock or its state from outside its entry.
      const settled = entries.every(en => { const read = toolRead(en); return !read || (!read.sub && read.parts.status !== "in_progress" && read.parts.status !== "pending"); });
      if (settled) drawn.set(t.key, { entries, texts: entries.map(en => en.text), rows: made });
      return made;
    };
  }

  /// With `find` the turn is drawn as if open, and reads nothing.
  function turnRows(t: Turn, find = false): () => TranscriptRow[] {
    // Notes before the first message are not a turn of work.
    if (onlyNotes(p.entries, t, p.earlier)) return () => t.steps.flatMap(rows);
    const last = t === lastTurn, running = active && last;
    const user = (): TranscriptRow[] => {
      if (t.user == null) return [];
      const item = entry(t.user);
      return item.kind === "user" && !answeredQuestions(item.text) ? userRows(item, t.user) : rows(t.user);
    };
    if (!running && !t.steps.length && !t.answer.length) return user;
    const { start, end } = span({
      first: p.earlier === 0 && t.key === 0, last, running,
      seenStart: m.starts.get(t.key), seenEnd: m.ends.get(t.key),
      sessionStart: s.started_at, lastActivity: s.last_activity,
    });
    if (start != null) turnStarts.set(t.key, start);
    const state: TurnState = !running ? "done" : s.status === "asking" ? "waiting" : "working";
    const ms = start == null ? null : running ? Date.now() - start : end == null ? null : end - start;
    const open = works(t);
    // Active subagents stay at the bottom of a running turn until they finish or the agent replies.
    const liveSubs = !view && running && !t.answer.length
      ? t.steps.filter(at => {
        if (!subCall(entry(at))) return false;
        const x = subOf(at);
        return x.working || x.sub.child?.state === "waiting_on_user";
      })
      : [];
    const liveSubSet = liveSubs.length ? new Set(liveSubs) : null;
    // The last tool may need to open on failure inside its progress group.
    const lastStep = t.steps.at(-1);
    const latestTool = t.steps.findLast(at => entry(at).kind === "tool" && !liveSubSet?.has(at));
    const newest = running && lastStep != null && entry(lastStep).kind === "tool" ? lastStep : undefined;
    if (newest != null) newestStep = newest;
    // What the agent thinks or does now, on one dim line, unless the
    // newest step says it already.
    // Use the last thought only while it is still arriving.
    const thought = running ? liveAt : null;
    const status = s.doing?.split("\n")[0].trim() ?? "";
    const stopping = status === "Stopping" || status === "Taking your message";
    const doing = (!stopping && thought != null ? thoughtLine(entry(thought).text) : "") || status;
    if (running) thinking = liveAt != null || status === "Thinking";
    // A finished turn folds, but a manager's, which has its own lines.
    if (!view && !open) return () => [...user(), ...finishedRows(t, find, start, ms)];
    return () => {
      const log = view ? managerRows(p, t, open || m.opened.has(t.key), { ...view, fresh: running ? view.fresh : new Set() }) : null;
      const sections = turnSections(p.entries, t, p.earlier).flatMap(section => {
        const ats = liveSubSet ? section.ats.filter(at => !liveSubSet.has(at)) : section.ats;
        return ats.length ? [{ progress: section.progress, ats }] : [];
      });
      const subRows: TranscriptRow[] = liveSubs.length
        ? [subActivity(liveSubs), ...liveSubs.flatMap(at => {
          const names = imageLines(entry(at).text).names;
          return names.length ? [{ kind: "pictures" as const, id: `sub:${at}`, at: null, folded: false, pictures: names.map(n => entryPic(n)).join("") }] : [];
        })]
        : [];
      const work = log ? log.rows : [
        ...sections.flatMap<TranscriptRow>(section => section.progress
          ? progressRows(section.ats, latestTool != null && (running || toolParts(entry(latestTool))?.status === "failed") ? latestTool : null, find, false, subSession)
          : rowsOf(p, section.ats, find ? null : section.ats[0])),
        ...subRows,
      ];
      const reply = work.findLast(row => row.kind === "reply" && row.text);
      if (reply?.kind === "reply") {
        reply.copy = true;
        if (running) reply.running = true;
      }

      const head = log?.foldable && !open ? turnHeading({ state, start: start ?? null, ms, stats: log.stats, line: null, turn: t.key, opened: m.opened.has(t.key) }) : turnHeading({ state: open && !running ? "working" : state, start: start ?? null, ms, stats: "", line: null, turn: null, opened: false });
      const shown = newest != null ? [newest, ...unfinished] : unfinished;
      const said = shown.some(at => { const title = toolParts(entry(at))?.title.trim(); return !!title && (title.includes(doing) || doing.includes(title)); });
      const liveDoing = state === "working" && doing !== "Thinking" && !said ? doing : "";
      // Replied, but subagents or commands in the background hold the turn open.
      // A compaction the node started after the reply says so instead.
      const wait = state === "working" && t.answer.length && status !== COMPACTING ? waitLine(backgroundWork(p)) : null;
      // A desktop's running step at the end of the log says by itself that the agent works.
      const end = work.findLast(row => !(row.kind === "note" && row.value.kind === "collapse"));
      const stepShown = !isMobile() && state === "working" && !thinking && !liveDoing && end?.kind === "tool" && end.mark === "running" && !backgroundedEntry(end.at);
      const live: ActivityRow | null = !running ? null : wait ? { kind: "waiting", id: String(t.key), line: wait } : stepShown ? null : { kind: "live", id: String(t.key), state, thinking, start: start ?? null, doing: liveDoing };
      return [...user(), ...(head ? [head] : []), ...work, ...(live ? [live] : [])];
    };
  }

  /// The call at `at` runs, in its turn or in the background.
  function stillRuns(at: number) {
    const status = toolParts(entry(at))?.status;
    return !!status && callLive(status, at);
  }

  /// One line for a run of tools and thoughts, which opens to its calls. The
  /// call at `preview` stays in view under it, as those that still run do. With
  /// `flat`, a line that would only repeat itself inside shows its calls. With
  /// `defaultOpen`, the group starts open unless the reader folded it.
  function progressRows(ats: number[], preview: number | null, find: boolean, flat = false, defaultOpen = false): TranscriptRow[] {
    const key = ats[0], opened = defaultOpen ? !m.closed.has(key) : m.opened.has(key);
    const group: Turn = { key, user: null, steps: ats, answer: [] };
    const kept = new Set(keptSteps(p.entries, group, p.earlier, openedSteps()));
    if (preview != null && ats.includes(preview)) kept.add(preview);
    for (const at of ats) if (unfinished.includes(at) || stillRuns(at)) kept.add(at);
    const folding = ats.filter(at => !kept.has(at));
    const over = ats.filter(at => !unfinished.includes(at));
    const stats = progressSummary(p.entries, group, p.earlier, over);
    const head = !stats || !folding.length ? null : turnHeading({ state: "working", start: null, ms: null, stats, line: isMobile() ? null : stepsLine(p.entries, p.earlier, over), turn: key, opened });
    const seen = opened ? [] : folding.flatMap(at => imageLines(entry(at).text).names);
    const pictures = seen.map(n => entryPic(n)).join("");
    const pics: ActivityRow | null = seen.length ? { kind: "pictures", id: String(folding[0]), at: folding[0], folded: true, pictures } : null;
    const drawn = rowsOf(p, opened ? ats : ats.filter(at => kept.has(at)), find ? null : key);
    const shownRows = flat && opened && drawn.length === 1 && drawn[0].kind === "run" ? drawn[0].tools : drawn;
    const collapse: ActivityRow | null = head && opened ? { kind: "note", id: `collapse:${key}`, at: key, value: { kind: "collapse" } } : null;
    return [...(head ? [head] : []), ...(pics ? [pics] : []), ...shownRows, ...(collapse ? [collapse] : [])];
  }

  /// A finished turn after its message: a heading that counts its steps, what
  /// always shows and the answer, or, opened, every step in order.
  function finishedRows(t: Turn, find: boolean, start: number | undefined, ms: number | null): TranscriptRow[] {
    const mark = turnMark(p.entries, t, p.earlier);
    // What the reader opened stays: its thoughts and runs, each to its end.
    const runs = toolRuns(p.entries, t.steps, p.earlier, openedSteps()).filter(group => m.runs.has(group[0]));
    const thoughts = groupThoughts(p.entries, t.steps.map(at => [at]), p.earlier).filter(group => m.thoughts.has(group[0]));
    const opens = new Set([...runs, ...thoughts].flat());
    const { shown, hidden } = foldTurn(p.entries, t, p.earlier, openedSteps(), at => opens.has(at) || stillRuns(at));
    const opened = hidden.length > 0 && m.opened.has(mark);
    // A turn this window did not see is dated by what was folded or sent.
    const dated = ms == null && hidden.length ? entryTimes(p.entries, t, p.earlier) : {};
    const length = dated.start != null && dated.end != null ? dated.end - dated.start : ms;
    // A turn with only an answer has no summary line.
    const head = t.steps.some(at => isStep(entry(at))) ? turnHeading({ state: "done", start: start ?? null, ms: length, stats: turnCounts(p.entries, t, p.earlier), line: null, turn: hidden.length ? mark : null, opened }) : null;
    let work: TranscriptRow[];

    if (opened || (find && hidden.length)) {
      const latest = t.steps.findLast(at => entry(at).kind === "tool");
      const failed = latest != null && toolParts(entry(latest))?.status === "failed" ? latest : null;
      work = turnSections(p.entries, t, p.earlier).flatMap(section => section.progress
        ? progressRows(section.ats, failed, find, true)
        : rowsOf(p, section.ats, find ? null : mark));
    } else {
      const answer = [...shown, ...t.answer.filter(at => !entry(at).fold)];
      // Pictures of folded calls show without them, but for one a message in view shows.
      const inView = new Set(answer.flatMap(at => imageLines(entry(at).text).names));
      const seen = hidden.filter(at => entry(at).kind === "tool").flatMap(at => imageLines(entry(at).text).names).filter(name => !inView.has(name));
      const pics: ActivityRow[] = seen.length ? [{ kind: "pictures", id: `seen:${t.key}`, at: hidden[0], folded: true, pictures: seen.map(n => entryPic(n)).join("") }] : [];
      work = [...pics, ...rowsOf(p, answer)];
    }

    const reply = work.findLast(row => row.kind === "reply" && row.text);
    if (reply?.kind === "reply") reply.copy = true;
    return [...(head ? [head] : []), ...work];
  }
}

/// A row of the log a redraw puts back where it was: found by `sel`, `off`
/// pixels from the log's top.
interface ScrollAnchor {
  sel: string | null;
  off: number;
  scroll: number;
}

/// The row a click opens or folds, as what finds it again once the log
/// is drawn again: a turn by its heading, a step by its entry.
export function clickedRow(el: HTMLElement) {
  const turn = el.closest<HTMLElement>("[data-turn]");
  if (turn) return `[data-turn="${turn.dataset.turn}"]`;
  const at = el.closest<HTMLElement>("[data-at]");
  return at ? `[data-at="${at.dataset.at}"]` : undefined;
}

/// Where the reader is in the log: the row `sel` when given and there,
/// else the first row in view, and how far it sits from the top, so a
/// redraw puts it back there.
function scrollAnchor(b: HTMLElement, sel?: string): ScrollAnchor {
  const top = b.getBoundingClientRect().top;
  const picked = sel ? b.querySelector<HTMLElement>(sel) : null;
  if (sel && picked) return { sel, off: picked.getBoundingClientRect().top - top, scroll: b.scrollTop };

  for (const el of b.querySelectorAll<HTMLElement>("[data-row]")) {
    const r = el.getBoundingClientRect();
    if (r.bottom > top) return { sel: `[data-row="${el.dataset.row}"]`, off: r.top - top, scroll: b.scrollTop };
  }

  return { sel: null, off: 0, scroll: b.scrollTop };
}

function restoreScroll(b: HTMLElement, a: ScrollAnchor) {
  const el = a.sel != null ? b.querySelector<HTMLElement>(a.sel) : null;
  const top = el ? keptScrollTop(b.scrollTop, a.off, el.getBoundingClientRect().top - b.getBoundingClientRect().top) : a.scroll;
  if (top !== b.scrollTop) b.scrollTop = top;
  markPlace(b);
}

/// The first line of a thought, without its Markdown bold or heading marks.
function thoughtLine(text: string) {
  const line = text.split("\n").map(l => l.trim()).find(Boolean) ?? "";
  return line.replace(/^#+\s*/, "").replace(/\*\*/g, "").trim();
}

interface PlanRow { status: string; content: string; count: number; subs: readonly SubagentRow[] | null }

function PlanTray({ plan, open, asking, toggle, toggleStep }: {
  plan: readonly PlanRow[]; open: boolean; asking: boolean; toggle: () => void; toggleStep: (index: number) => void;
}) {
  const done = plan.filter(item => item.status === "completed").length;
  const running = plan.find(item => item.status === "in_progress");
  return <>
    <button type="button" className="ag-plan" aria-expanded={open} onMouseDown={e => e.preventDefault()} onClick={toggle}>
      {running && !asking ? <Spinner dot /> : <span className={done === plan.length ? "ddot" : "ddot off"} />}
      <span>Plan {done}/{plan.length}{running && <b>{running.content}</b>}</span>
      <Icon name="chev" />
    </button>
    {open && <div className="ag-steps">{plan.map((item, index) => {
      const mark = item.status === "completed" ? <span className="dok"><Icon name="check" /></span> : item.status === "in_progress" && !asking ? <Spinner dot /> : <span className={item.status === "in_progress" ? "ddot hot" : "ddot off"} />;
      const line = <><span className="dmark">{mark}</span><span className={item.status === "pending" ? "t dmut" : "t"}>{item.content}</span></>;
      if (!item.count) return <div key={index} className="it">{line}</div>;
      return <Fragment key={index}>
        <button type="button" className="it" aria-expanded={item.subs !== null} onMouseDown={e => e.preventDefault()} onClick={() => toggleStep(index)}>{line}<small>{plural(item.count, "agent", "agents")}</small><Icon name="chev" /></button>
        {item.subs && <div className="subs"><SubagentsView rows={item.subs} /></div>}
      </Fragment>;
    })}</div>}
  </>;
}
