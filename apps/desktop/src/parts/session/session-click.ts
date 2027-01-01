// What a click in the open session's log and pane does.
import { PANE, S, windowRequests } from "../../stores/bar/core.ts";
import { openViewer } from "./media.tsx";
import { linkedPath, resolvePath, type FileRef } from "../../stores/agentpane/media-state.ts";
import { openSessionBeside, showArtifact, showRunning, showSubagents } from "./media.ts";
import { openLinked, openPath, openPicture } from "./pane-open.ts";
import { atBottom } from "../../stores/agents/logscroll.ts";
import { copyCode } from "./turnrows.ts";
import { AG, type AgentRow, type AgentSession, openOf, where } from "../../stores/agents/agents-state.ts";
import { fullPic } from "./images.tsx";
import { childRow, findLinkedSession, linkedModel, linkedSession, parseSessionRef, type SessionLinkRef } from "../../stores/agents/nesting-state.ts";
import { familyRows } from "../../stores/agents/family.ts";
import { parentSession, keepNativeSession, nextSessions, sessions } from "../../stores/agents/sessions.ts";
import { showChanges } from "./changes.ts";
import { turnsOf, clickedRow, drawAgentBody, jumpToLatest, closeSub } from "./logview.tsx";
import { toggleModelPicker, closeModelPicker, retryWithModel } from "./modelpill.tsx";
import { cycleMode } from "./modepill.tsx";
import { answerAgentQuestion, interruptAgent } from "./messages.ts";
import { invoke } from "../../ui/tauri.ts";
import { onPhone, primaryModifier } from "../../ui/platform.ts";
import { readError } from "../../stores/agentpane/read-file.ts";
import { imageLines, parseTool, subagent } from "../../stores/agents/agentlog.ts";
import { continuedFrom, continuedIn } from "../../stores/agents/continue-state.ts";
import { nativeBrief, nativeSession } from "../../stores/agents/native-session-state.ts";
import { isOpen, openSession, resumeFollow, setNote } from "./open-state.ts";
import { agentMessage, sessionBody } from "../../stores/agents/session-frame-state.ts";

/// How long a card waits for the machine to list a child that is not in the list yet.
const KID_WAIT_MS = 3000;

/// Opens a linked file in the Artifacts tab when it is listed there without a
/// line target, else in its own pane tab.
function openLinkedOrArtifact(ref: FileRef) {
  const cwd = AG.page?.session.cwd;
  if (cwd && ref.line === null && showArtifact(resolvePath(cwd, ref.path))) return;
  openLinked(ref);
}

/// Opens the conversation of the subagent whose call is entry `at`; false when it has none to open.
function openNative(at: number) {
  const entry = AG.page ? AG.page.entries[at - AG.page.earlier] : null;
  if (!AG.page || !entry) return false;

  const { title, status, output } = parseTool(imageLines(entry.text).text);
  const child = subagent(output);
  const row = child?.session && nativeSession(AG.page.session, child.session, title.split("\n")[0], status, child.model);
  if (!row) return false;

  keepNativeSession(row, AG.page.session, nativeBrief(title, entry.tool));
  openSession(row, { back: AG.back });
  return true;
}

export function agentClick(e: MouseEvent) {
  if (S.view !== "agent") return;
  const target = e.target as HTMLElement, body = sessionBody();
  /// The element `selector` finds from the click when it is in the log, or also in the pane.
  const inLog = <T extends HTMLElement = HTMLElement>(selector: string) => { const el = target.closest<T>(selector); return el && body?.contains(el) ? el : null; };
  const inLogOrSub = <T extends HTMLElement = HTMLElement>(selector: string) => { const el = target.closest<T>(selector); return el && (body?.contains(el) || el.closest(".agpview.subs .res, .ag-steps .subs .res")) ? el : null; };
  const inLogOrPane = <T extends HTMLElement = HTMLElement>(selector: string) => { const el = target.closest<T>(selector); return el && (body?.contains(el) || el.closest(".agpane, .ag-steps")) ? el : null; };
  const opt = target.closest<HTMLElement>("[data-agopt]");
  if (opt) return answerAgentQuestion(Number(opt.dataset.agopt), opt.dataset.agquestion ?? "");
  if (target.closest("[data-agcancel]")) return void interruptAgent();
  if (target.closest("#agmodelb")) return toggleModelPicker();
  if (target.closest("[data-agretrymodel]")) return retryWithModel();
  if (target.closest("#agmodeb")) { cycleMode(); agentMessage.current?.focus(); return; }
  const inPicker = e.composedPath().some(node => node instanceof Element && node.matches(".agc-pick, [data-agtask]"));
  if (AG.modelOpen && !inPicker) closeModelPicker();
  const closing = target.closest<HTMLElement>(".agpane [data-subclose]");
  if (closing) return closeSub(Number(closing.dataset.subclose));
  const stopping = inLogOrPane<HTMLElement>("[data-kidstop]");
  if (stopping) return void stopKid(stopping);
  const prompt = inLog<HTMLElement>("[data-prompt]");

  if (prompt) {
    const at = Number(prompt.dataset.prompt);
    AG.steps.set(at, prompt.getAttribute("aria-expanded") !== "true");
    return drawAgentBody(clickedRow(prompt));
  }

  const summary = target.closest<HTMLElement>("[data-subsummary]");
  if (summary) { const at = Number(summary.dataset.subsummary); AG.steps.set(at, !AG.steps.get(at)); drawAgentBody(); return; }
  const sub = inLogOrPane<HTMLElement>("[data-native]");
  if (sub) { openNative(Number(sub.dataset.native)); return; }
  // The line of what a replied turn waits for opens its oldest subagent, or the Running tab.
  const wait = inLog<HTMLElement>("[data-wait]");

  if (wait) {
    if (wait.dataset.wait === "running") showRunning();
    else if (!openNative(Number(wait.dataset.wait))) showSubagents();
    return;
  }

  // An agent another agent started opens as its own session.
  const kid = inLogOrPane<HTMLElement>("[data-kid]");
  if (kid) { void openKid(kid.dataset.kid!, kid.dataset.key); return; }
  if (target.closest("#agup, #agup2")) return openParent();
  // The line that links a chat to the one it went on from, or to the one that went on from it.
  const continued = inLog<HTMLElement>("[data-continued]");
  if (continued) return openContinued(continued.dataset.continued === "in");
  // "Show all N lines" opens the whole output in a box that scrolls.
  const all = inLog<HTMLElement>("[data-all]");

  if (all) {
    const at = Number(all.dataset.all);
    if (!AG.all.delete(at)) AG.all.add(at);
    return drawAgentBody(clickedRow(all));
  }

  if (inLog("pre.out.all")) return;
  // Retry answers for itself: the row around it stays open.
  if (inLog(".call-pending")) return;
  // A file chip on a manager's line shows the changes.
  if (inLog("[data-diff]")) return showChanges();
  // A run of calls opens and folds where it is, like a thought.
  const runBtn = inLog<HTMLElement>("[data-run]");
  if (runBtn && AG.open && !target.closest("a[href]")) return toggleRow(turnsOf(AG.open.session).runs, Number(runBtn.dataset.run));
  // The files a turn made fold and open, like a run of calls.
  const madeHead = inLog<HTMLElement>("[data-madeat]");
  if (madeHead && AG.open) return toggleRow(turnsOf(AG.open.session).made, Number(madeHead.dataset.madeat));

  // A file a turn made opens in the Artifacts tab, or else in its own tab.
  const madeFile = inLog<HTMLElement>("[data-made]");

  if (madeFile) {
    if (!showArtifact(madeFile.dataset.made!)) openLinked({ path: madeFile.dataset.made!, line: null });
    return;
  }

  const copy = inLogOrSub<HTMLElement>("[data-copy]");
  if (copy) return copyCode(copy);
  if (target.closest("#agjump")) { jumpToLatest(); return; }
  // A thought opens and folds where it is; only its row draws again.
  const thought = inLog<HTMLElement>("[data-thought]");
  if (thought && AG.open) return toggleRow(turnsOf(AG.open.session).thoughts, Number(thought.dataset.thought));

  // The heading toggles the steps; the bottom chevron returns to it.
  const turn = inLog<HTMLElement>("[data-turn]");

  if (turn && AG.open) {
    const m = turnsOf(AG.open.session), key = Number(turn.dataset.turn);
    const collapse = turn.hasAttribute("data-collapse");
    const wasOpen = collapse || turn.getAttribute("aria-expanded") === "true";
    const heading = () => body?.querySelector<HTMLButtonElement>(`.hd[data-turn="${key}"]`);
    // Bring the heading into view before the shorter turn is virtualized.
    if (collapse) heading()?.scrollIntoView({ block: "nearest" });
    if (wasOpen) {
      m.opened.delete(key);
      if (key >= 0) m.closed.add(key);
    } else {
      m.closed.delete(key);
      m.opened.add(key);
    }
    drawAgentBody(clickedRow(turn));

    if (collapse) {
      const head = heading();
      head?.focus({ preventScroll: true });
      head?.scrollIntoView({ block: "nearest" });
    }

    return;
  }

  // A file a step names opens in the media pane.
  const step = inLog<HTMLElement>("[data-media]");
  if (step) { openPath(step.dataset.media!); return; }
  const attachment = inLog<HTMLElement>("[data-attachment-path]");
  if (attachment?.dataset.attachmentPath) { openPath(attachment.dataset.attachmentPath); return; }

  // A markdown link to another session opens it (Cmd/Ctrl-click opens beside on desktop).
  const sessionAnchor = inLogOrPane<HTMLAnchorElement>("a[href]");
  const linkedSess = sessionAnchor && linkedSession(sessionAnchor.getAttribute("href") ?? "");
  if (linkedSess) { void openSessionLink(linkedSess, primaryModifier(e)); return; }
  const linkedMod = sessionAnchor && linkedModel(sessionAnchor.getAttribute("href") ?? "");
  if (linkedMod) { windowRequests.notify({ kind: "agent-settings", id: linkedMod.agent }); return; }
  // Inline code that names a known session opens it the same way.
  const sessionCode = inLogOrSub("code.fref[data-session]");
  const codeSess = sessionCode && parseSessionRef(sessionCode.dataset.session ?? "");
  if (codeSess) { void openSessionLink(codeSess, primaryModifier(e)); return; }

  // A markdown link to a file opens it in the pane; bar/events.ts sends web links out.
  const fileLink = inLogOrSub<HTMLAnchorElement>("a[href]");
  const linkedFile = fileLink && linkedPath(fileLink.getAttribute("href")!);
  if (linkedFile) { openLinkedOrArtifact(linkedFile); return; }
  // Inline code that names a file opens it the same way.
  const codeRef = inLogOrSub("code.fref[data-file]");
  const codeFile = codeRef && linkedPath(codeRef.dataset.file ?? "");
  if (codeFile) { openLinkedOrArtifact(codeFile); return; }
  // A file the reply names opens its picture, as its thumbnail does, or
  // else the file itself from the machine, in the media pane.
  const link = inLogOrSub<HTMLElement>("a.imgl");
  const linked = link?.dataset.img != null ? link.closest(".dcoderen")?.querySelectorAll<HTMLImageElement>(":scope > .pics img.pic, :scope > [data-tool-content] > .pics img.pic")[Number(link.dataset.img)] : null;
  if (link && !linked?.getAttribute("src")) { if (link.dataset.path) openPath(link.dataset.path); return; }
  // The agent's pictures open in the media pane, the user's own full size.
  // One still loading opens once it is here. The tile may be a thumbnail, so
  // what opens is read whole.
  const pic = linked ?? inLog<HTMLImageElement>("img.pic");

  if (pic) {
    const o = AG.open;
    if (!o || !pic.getAttribute("src")) return;
    const name = (link ? link.textContent : null) || pic.dataset.name || pic.alt;
    const unread = () => { setNote("Could not read the whole picture."); drawAgentBody(); };

    if (!pic.closest(".dcoderen.user")) {
      fullPic(o, pic).then(url => { if (isOpen(o)) url ? openPicture(url, name) : unread(); }).catch(() => { if (isOpen(o)) unread(); });
      return;
    }

    const all = [...pic.parentElement!.querySelectorAll<HTMLImageElement>("img.pic[src]")];
    Promise.all(all.map(i => fullPic(o, i))).then(urls => {
      if (!isOpen(o)) return;
      // Each opens by its data URL, which can be saved or copied.
      const read = all.flatMap((i, at) => { const url = urls[at]; return url ? [{ img: i, url }] : []; });
      const at = read.findIndex(r => r.img === pic);
      if (at < 0) return unread();
      openViewer(read.map(({ img: i, url }) => ({ url, name: i.dataset.name || i.alt, caption: "", saves: url.startsWith("data:") })), at);
    }).catch(() => { if (isOpen(o)) unread(); });
    return;
  }

  // An Artifact call opens what it published in the Artifacts tab.
  const art = inLog<HTMLElement>("[data-artifact]");
  if (art && !getSelection()!.toString() && showArtifact(art.dataset.artifact!)) return;
  const tool = inLog<HTMLElement>(".dcoderen.tool[data-at]");

  if (tool && !getSelection()!.toString() && !target.closest(".out, .ddiff, .cmd, .call-details")) {
    const at = Number(tool.dataset.at);
    AG.steps.set(at, !tool.classList.contains("open"));
    return drawAgentBody(clickedRow(tool));
  }

  // A pasted block opens by itself; remember it so a redraw keeps it open.
  const paste = inLog<HTMLElement>(".dcoderen.user[data-at] details.paste > summary");

  if (paste) {
    const key = `${paste.closest<HTMLElement>("[data-at]")!.dataset.at}:${paste.parentElement!.dataset.paste}`;
    if (!AG.opened.delete(key)) AG.opened.add(key);
    // Once it opened, the next redraw follows the bottom only if it is still in view.
    requestAnimationFrame(() => { const b = sessionBody(); if (b) b.stuck = atBottom(b); });
    return;
  }

  if (target.closest("#agresume")) return resumeFollow();
}

/// Opens or folds the row at `at`, which stays where it is on screen.
function toggleRow(opened: Set<number>, at: number) {
  if (!opened.delete(at)) opened.add(at);
  drawAgentBody(`[data-row="${at}"]`);
}

/// Opens the agent a card names. A child started after the list was pushed is not in it yet, so a miss waits
/// for the lists that follow, until the row is in one or `KID_WAIT_MS` passes (a retitle or another session's
/// push does not end it); one still missing is gone, which the log says. Nothing comes back, and no note
/// is set, once the session the click was in is no longer the open one.
async function kidSession(id: string, key?: string) {
  // A finished one may have left the list: its parent's family still has it.
  const row = childRow(familyRows(), id, key);
  if (row) return row;
  const o = AG.open;
  const until = Date.now() + KID_WAIT_MS;
  let found: ReturnType<typeof childRow>;

  while (!found && Date.now() < until) {
    await nextSessions(until - Date.now());
    found = childRow(sessions, id, key);
  }
  if (!isOpen(o)) return undefined;
  if (!found) { setNote("That agent's session is no longer on its machine."); drawAgentBody(); }
  return found;
}

async function openKid(id: string, key?: string) {
  const row = await kidSession(id, key);
  if (row) openSession(row, { back: AG.back });
}

/// Opens a session referenced by a `beep://session/...` link or inline session id.
/// Checks the loaded list first, then asks the backend (mirror, search index, online nodes).
export async function openSessionLink(ref: SessionLinkRef, beside = false) {
  const origin = AG.open;
  const preferMachineId = AG.page?.session.machine_id ?? null;
  let row: AgentRow | null = findLinkedSession(sessions, ref, preferMachineId) ?? null;

  if (!row) {
    try {
      row = await invoke<AgentSession | null>("agent_session_find", {
        session: ref.id,
        machine: ref.machine,
        preferMachineId,
      });
    } catch (e) {
      if (!origin || isOpen(origin)) { setNote(readError(e)); drawAgentBody(); }
      return;
    }
    if (origin && !isOpen(origin)) return;
  }

  if (!row) {
    setNote("That session was not found on your machines.");
    drawAgentBody();
    return;
  }

  if (beside && !onPhone()) {
    openSessionBeside({
      machine_id: row.machine_id, machine_name: row.machine_name, agent: row.agent, id: row.id,
      title: row.title ?? null, cwd: row.cwd, status: row.status, external: row.external,
    });
    return;
  }

  if (PANE) windowRequests.notify({ kind: "open-session", agent: row });
  else openSession(row, { back: AG.back });
}

windowRequests.follow(request => {
  if (request.kind !== "open-session-link") return;
  const ref = linkedSession(request.href);
  if (ref) void openSessionLink(ref, false);
});

/// Stop on a running child's row: stops its turn, as Stop in its own log does.
async function stopKid(x: HTMLElement) {
  const kid = x.closest<HTMLElement>("[data-kid]");
  const row = kid && await kidSession(kid.dataset.kid!, kid.dataset.key);
  if (!row) return;

  try {
    await invoke("agent_steer", { ...where(openOf(row)), steer: "cancel" });
  } catch (e) {
    setNote(readError(e));
    drawAgentBody();
  }
}

/// Opens the session the open one went on from, or with `onward` the one that went on from it.
function openContinued(onward: boolean) {
  const s = AG.open && AG.page?.session;
  const row = s && (onward ? continuedIn(s, sessions) : continuedFrom(s, sessions));
  if (row) openSession(row, { back: AG.back });
}

/// Opens the session that started the open one.
export function openParent() {
  const row = AG.open && AG.page && parentSession(AG.page.session);
  if (row) openSession(row, { back: AG.back });
}

/// Tool rows and a manager's lines also open from the keyboard; details stay selectable.
export function toolKey(event: KeyboardEvent) {
  const target = event.target;
  if (!(target instanceof HTMLElement) || !target.matches('.dcoderen.tool[data-at][role="button"], .mrow .mm[role="button"], code.fref[data-file], code.fref[data-session]') || !(sessionBody()?.contains(target) || target.closest(".agpview.subs .res, .ag-steps .subs .res")) || !["Enter", " "].includes(event.key)) return;
  event.preventDefault();
  target.click();
}
