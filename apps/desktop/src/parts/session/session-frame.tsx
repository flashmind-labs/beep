import { readWindowPreference, writeWindowPreference } from "../../ui/window-layout.ts";
import { appendQuote, ComposeField } from "./compose.tsx";
import { DictateButton } from "./dictation.tsx";
import { FilePicker } from "./file-picker.tsx";
import { cloneElement, isValidElement, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type MouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { useStore, type StoreApi } from "zustand";
import { SessionTitle } from "./title-view.tsx";
import { AgentsToggle } from "./agents-view.tsx";
import { fixedTitle } from "../../stores/project/projectbar.ts";
import { createPortal } from "react-dom";
import { agentMessage, draw, type FieldPlace, frameOwner, sessionBody, sessionEditors } from "../../stores/agents/session-frame-state.ts";
import { selectedText } from "../../stores/agents/copy-markdown.ts";

import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { RunningPages } from "./running-view.tsx";
import { RoutinesLine } from "./routines-view.tsx";
import { paneModel } from "./media-layout.ts";
import { WorktreeMenu } from "./worktree-view.tsx";
import { MoveBar, MoveBox, MoveHere } from "./move-view.tsx";
import { FieldAttachments, FieldControl, FieldMenu, FieldQueue, modelPickHost, StopButton, useFieldDrop, WorkLine } from "./composer-ui.tsx";
import { cancelContinue, continuing } from "./continue-here.ts";
import { ComposerPresence, PluginSlot, SessionHeaderSlot } from "../plugins/slot-view.tsx";
import { Button, LineCounts, Spinner, useMobileLayout } from "../../ui/kit.tsx";
import type { ProjectWindowProps } from "../../stores/project/projectwindow.ts";
import type { Persona, SessionUsage } from "../../stores/agents/agents-state.ts";
import { PersonaTag } from "../project/customagents-view.tsx";

function SessionEditors() {
  return useStore(sessionEditors);
}

/// The start page's header. A desktop leaves the project and machine out: the heading below names them.
export function DraftHead({ project, openProject, machine }: { project: string; openProject(): void; machine: StoreApi<string> }) {
  const here = useStore(machine);
  return <><span className="tt agdraft-at"><b><Button look="plain" className="agproj" id="agproj" onClick={openProject}>{project}</Button></b><small id="aghere">{here}</small></span><span id="agedit" className="agedit"><SessionEditors /></span></>;
}

type LineChanges = { additions: number; deletions: number } | null;

export interface SessionHeadProps {
  agent: string; title: string; folder: string; branch: string; cwd: string; machine: string; usage: SessionUsage | null;
  /// The project's colour, as in the sidebar; null outside a listed project.
  color: string | null;
  /// The custom agent it runs as.
  persona: Persona | null;
  /// The lines its checkout changed, which open Changes.
  changes: LineChanges;
  showChanges(): void;
  /// Opens the menu that holds what the header leaves out.
  menu(event: MouseEvent): void;
  /// The session's machine id and its id, for plugins.
  machineId: string; session: string;
  /// The strip under the message field names the machine, branch and context; a desktop's header leaves them out.
  placed: boolean;
  /// The session's machine, harness and id, which the move views follow.
  moveKey: string;
  /// Opens the session's project from its folder name; null outside a project.
  openProject: (() => void) | null;
  windowProps?: ProjectWindowProps | null;
  /// Saves the title on the session's machine; null for a start, which no machine has yet.
  saveTitle: ((value: string) => Promise<void>) | null;
}

export function SessionHead({ agent, title, folder, color, branch, persona, openProject, windowProps = null, cwd, machine, usage, placed, moveKey, saveTitle, machineId, session, changes, showChanges, menu }: SessionHeadProps) {
  // A desktop reads project / title on one line, with the menu after the title.
  // A phone's stylesheet lays these out itself.
  const phone = useMobileLayout();
  const place = <small className={placed ? "aglocation placed" : "aglocation"} title={cwd}><span className="agfolder">{!phone && color && <span className="cc-pdot" style={{ background: color }} />}{openProject ? <Button look="plain" className="agproj" id="agproj" {...windowProps?.clicks} {...windowProps?.menu} onClick={openProject}>{folder}</Button> : <span id="agproj">{folder}</span>}<span id="agbranch">{branch}</span></span><span>@</span><MoveHere id="aghere" moveKey={moveKey} machine={machine} /><PersonaTag persona={persona} /></small>;
  const more = <Button look="quiet" small className="aghead-more" title="More" aria-label="More" aria-haspopup="menu" onClick={menu}><Icon name="more" size={16} /></Button>;
  return <><HarnessIcon agent={agent} className="dapp dcoderav" /><span className="tt">{!phone && <>{place}<span className="agsep" aria-hidden="true">/</span></>}<SessionTitle sessionKey={moveKey} title={title} save={fixedTitle(title) ? null : saveTitle} />{phone && place}</span>{!phone && more}<SessionHeaderSlot machine={machineId} session={session} />{usage && (phone ? <PhoneUsage usage={usage} /> : <HeadUsage usage={usage} placed={placed} />)}{!!(changes?.additions || changes?.deletions) && <Button look="quiet" small className="aghead-diff" aria-label="Show changes" onClick={showChanges}><LineCounts changes={changes} /></Button>}<span id="agstate"><FieldControl slot="state" /></span><span id="agedit" className="agedit"><SessionEditors /></span>{!phone && <AgentsToggle machine={machineId} session={session} />}{phone && more}</>;
}

/// A session's usage in a phone's header: a meter of the context, then the tokens and the spend.
function PhoneUsage({ usage: { context, tokens, spend } }: { usage: SessionUsage }) {
  return <small id="aguse" className="aguse">{context && <ContextMeter context={context} />}{tokens && <span><b>{tokens}</b><em>tokens</em></span>}{spend && <span><b>{spend}</b></span>}</small>;
}

/// A session's usage in a desktop's header: its cost, after a meter of the context once that runs
/// full and no strip under the message field shows it. The header's menu has the rest.
function HeadUsage({ usage: { context, cost }, placed }: { usage: SessionUsage; placed: boolean }) {
  const full = !placed && context && context.percent >= 70 ? context : null;
  if (!full && !cost) return null;

  return <small id="aguse" className="aguse">{full && <ContextMeter context={full} />}{cost && <span title="This conversation's cost at API prices"><b>{cost}</b></span>}</small>;
}

function ContextMeter({ context }: { context: NonNullable<SessionUsage["context"]> }) {
  const fill: CSSProperties & { "--pct": string } = { "--pct": `${Math.min(100, context.percent)}%` };
  return <span className="ctx" data-level={context.percent >= 90 ? "full" : context.percent >= 70 ? "high" : undefined}><i style={fill} /><b>{context.percent}%</b><em>of {context.size}</em></span>;
}

/// The branch the session works on. With more worktrees it is the menu that picks which one Files and
/// Changes show, and says so while that is not the session's.
function PlaceBranch({ moveKey, branch }: { moveKey: string; branch: string }) {
  const menu = useStore(paneModel, state => state.zoomed === null && state.worktrees?.key === moveKey ? state.worktrees : null);
  if (!menu) return branch && <span className="br" title={branch}><Icon name="branch" size={13} /><span>{branch}</span></span>;

  return <span className="wt agwtw"><Icon name="branch" size={13} />{!menu.follow && branch && menu.label !== branch && <span>viewing</span>}<WorktreeMenu {...menu} upward /></span>;
}

/// Under the message field on a desktop: the machine, which opens the move menu, the branch or worktree menu and the context used.
export function FieldPlaceStrip({ moveKey, machine, branch, usage }: FieldPlace) {
  return <div className="agplace">
    <span className="on"><Icon name="tabMachines" size={13} /><MoveHere moveKey={moveKey} machine={machine} /></span>
    <PlaceBranch moveKey={moveKey} branch={branch} />
    {usage?.context && <span className="aguse" title="Context used"><ContextMeter context={usage.context} /></span>}
  </div>;
}

/// Redraws the session head with `change`; false when the frame shows no session head.
export function updateSessionHead(change: Partial<Pick<SessionHeadProps, "title" | "folder" | "color" | "branch" | "usage" | "machine" | "persona" | "changes">>) {
  const owner = frameOwner(), head = owner?.frame.head;
  if (!owner || !isValidElement<SessionHeadProps>(head) || head.type !== SessionHead) return false;
  const unchanged = Object.entries(change).every(([key, value]) => key === "usage" || key === "persona" || key === "changes"
    ? JSON.stringify(head.props[key]) === JSON.stringify(value)
    : head.props[key as keyof typeof change] === value);
  if (unchanged) return true;
  owner.frame = { ...owner.frame, head: cloneElement(head, change) };
  draw(owner);
  return true;
}

/// A tap in the phone's list of commands and steers leaves the field and its keyboard as they are.
function keepPhoneField(event: MouseEvent) {
  if (document.body.classList.contains("mobile")) event.preventDefault();
}

/// The Continue here button of a read-only session Beep can take over: its key and what a click does.
interface ContinueHereProps { target: string; start(): void }

interface SessionFieldProps {
  mode: "native" | "readonly" | "starting" | "writable"; name: string; banner: string; moveKey: string;
  /// The session this field belongs to, for plugins.
  machine: string; session: string;
  continueHere: ContinueHereProps | null;
  attach(files: File[]): unknown;
  /// The key the field's draft is kept under; another conversation's field starts afresh.
  draft: string;
  removeLast(): void;
  send(input: HTMLTextAreaElement): void;
  stop(): void;
  openParent(): void;
  /// Runs a start that failed again; null while it waits or starts.
  retry: (() => void) | null;
  /// Drops a start and leaves its view.
  cancel(): void;
}


function ContinueHere({ target, start }: ContinueHereProps) {
  const state = useStore(continuing);
  const shown = state.kind !== "none" && state.key === target ? state : null;
  if (shown?.kind === "waiting") return <><Button id="agcontinue" disabled><Spinner />Waiting for the turn to end</Button><Button look="quiet" onClick={cancelContinue}>Cancel</Button></>;
  if (shown?.kind === "closing") return <Button id="agcontinue" disabled><Spinner />Closing it there</Button>;
  return <>{shown?.kind === "failed" && <span className="derr">{shown.message}</span>}<Button id="agcontinue" onClick={start}>Continue here</Button></>;
}

const FIELD_HEIGHT = "beep.fieldHeight";
function keptFieldHeight(key: string): number {
  try {
    const height = Number(readWindowPreference(key) ?? readWindowPreference(FIELD_HEIGHT));
    return Number.isFinite(height) ? Math.max(0, height) : 0;
  } catch { return 0; }
}

/// The top edge of the message field: dragging it makes the field taller, up to
/// half the conversation, and a double-click returns it to one line. The height
/// is kept for this window.
function FieldGrip({ preference }: { preference: string }) {
  const grip = useRef<HTMLSpanElement>(null), [height, setHeight] = useState(() => keptFieldHeight(preference));
  const lastPref = useRef(preference);
  if (lastPref.current !== preference) {
    lastPref.current = preference;
    const next = keptFieldHeight(preference);
    if (next !== height) setHeight(next);
  }

  useLayoutEffect(() => { grip.current?.parentElement?.style.setProperty("--field-h", `${height}px`); }, [height]);

  const keep = (next: number) => {
    setHeight(next);
    try { writeWindowPreference(preference, String(next)); } catch { /* kept for this launch only */ }
  };
  const drag = (event: ReactPointerEvent<HTMLSpanElement>) => {
    const field = event.currentTarget.parentElement, area = field?.querySelector("textarea");
    if (!field || !area) return;

    event.preventDefault();
    const from = event.clientY, start = area.offsetHeight, limit = Math.round((field.parentElement?.clientHeight ?? window.innerHeight) / 2);
    const move = (e: PointerEvent) => keep(Math.max(0, Math.min(limit, start + from - e.clientY)));
    const done = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", done); };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", done);
  };

  return <span ref={grip} className="agfield-grip" role="separator" aria-orientation="horizontal" aria-label="Resize the message field" title="Drag to resize, double-click to reset" onPointerDown={drag} onDoubleClick={() => keep(0)} />;
}

export function SessionField({ mode, name, banner, moveKey, machine, session, continueHere, attach, draft, removeLast, send, stop, openParent, retry, cancel }: SessionFieldProps) {
  const fieldPreference = `${FIELD_HEIGHT}:${draft}`;
  const input = agentMessage, dropping = useFieldDrop(), box = useRef<HTMLDivElement>(null);
  // Files still being read join the message they are sent with.
  const sendWith = (files: File[]) => { void attach(files); if (input.current) send(input.current); };
  if (mode === "native") return <div className="dinput small" id="agfield"><textarea id="agnativemsg" rows={1} aria-label="Messages are sent from the parent conversation" disabled placeholder="Open the parent conversation to send a message" /><span id="agmodel"><FieldControl slot="model" /></span><Button id="agnativeparent" onClick={openParent}>Open parent</Button></div>;
  if (mode === "starting") return <div className="dmuted dbanner dtakeover"><span>{banner}</span>{retry && <Button onClick={retry}>Retry</Button>}<Button look="quiet" onClick={cancel}>Cancel</Button></div>;
  if (mode === "readonly") return continueHere ? <div className="dmuted dbanner dtakeover"><span>{banner}</span><ContinueHere {...continueHere} /></div> : <div className="dmuted dblock dbanner">{banner}</div>;
  return <><MoveBox moveKey={moveKey} /><div id="agplan"><FieldControl slot="plan" /></div><div className="ag-work"><div className="ag-worklist" onMouseDown={keepPhoneField}><FieldControl slot="steps" /><div id="agtasks"><FieldControl slot="tasks" /></div><RunningPages /><RoutinesLine machine={machine} session={session} /><div data-agent-queue-slot style={{ display: "contents" }}><FieldQueue /></div></div><div data-agent-work-line style={{ display: "contents" }}><WorkLine /></div></div><ComposerPresence machine={machine} session={session} /><PluginSlot name="composer" /><QuoteSelection /><div ref={box} className={dropping ? "dinput small dropping" : "dinput small"} id="agfield"><MoveBar moveKey={moveKey} /><FieldGrip preference={fieldPreference} /><FilePicker attach={attach} send={sendWith} /><div data-agent-attachment-slot style={{ display: "contents" }}><FieldAttachments /></div><ComposeField ref={input} draft={draft} images={attach} removeLast={removeLast} grow={156} id="agmsg" rows={1} placeholder={`Message ${name}`} /><span id="agmode"><FieldControl slot="mode" /></span><span id="agmodel"><FieldControl slot="model" /></span><DictateButton field={input} host={box} /><StopButton stop={stop} /><Button id="agsend" aria-label="Send" onClick={() => { if (input.current) send(input.current); }}><Icon name="send" /></Button><div data-agent-menu-slot style={{ display: "contents" }}><FieldMenu /></div></div><div id="agpickm" ref={modelPickHost}><FieldControl slot="pick" /></div></>;
}

/// The range selected inside the open conversation when it has text and lies
/// wholly within a single agent reply.
function selectedAgentRange(selection: Selection | null): Range | null {
  if (!selection || selection.isCollapsed || !selection.rangeCount) return null;

  const range = selection.getRangeAt(0);
  if (!range.toString().trim()) return null;

  const body = sessionBody();
  const replyOf = (node: Node) => {
    const el = node instanceof Element ? node : node.parentElement;
    if (!el || el.closest("button, summary, [role='button']")) return null;
    return el.closest<HTMLElement>(".dcoderen.agent");
  };
  const start = replyOf(range.startContainer);
  if (!start || start !== replyOf(range.endContainer) || (body && !body.contains(start))) return null;
  return range;
}

function quoteSelectedReply(): boolean {
  const field = agentMessage.current;
  if (!field || !field.isConnected || field.readOnly) return false;

  const selection = getSelection(), range = selectedAgentRange(selection);
  const text = range ? selectedText(range) : "";
  if (!text.trim()) return false;

  // Clear the DOM selection before focusing the textarea: in WebKit,
  // removeAllRanges() after focus blurs the textarea's caret.
  selection?.removeAllRanges();
  return appendQuote(field, text);
}

/// Floating Quote button over a selection in an agent reply; Q while shown.
function QuoteSelection() {
  const [rect, setRect] = useState<DOMRect | null>(null);
  const shownRef = useRef(false);
  shownRef.current = rect !== null;

  useEffect(() => {
    const update = () => {
      const sel = getSelection();
      if (!sel || sel.isCollapsed || !sel.rangeCount) {
        if (shownRef.current) setRect(null);
        return;
      }

      const field = agentMessage.current;
      if (!field || !field.isConnected || field.readOnly) {
        if (shownRef.current) setRect(null);
        return;
      }

      const range = selectedAgentRange(sel);
      const box = range?.getBoundingClientRect() ?? null;
      const body = sessionBody()?.getBoundingClientRect();
      const visible = box && (box.width > 0 || box.height > 0)
        && (!body || (box.bottom > body.top && box.top < body.bottom));
      setRect(visible ? box : null);
    };
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "q" || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      const target = event.target instanceof HTMLElement ? event.target : null;
      if (target && target !== agentMessage.current && target.closest("input, textarea, select, [contenteditable='true']")) return;
      if (quoteSelectedReply()) event.preventDefault();
    };

    document.addEventListener("selectionchange", update);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("selectionchange", update);
      document.removeEventListener("keydown", onKey);
    };
  }, []);

  // Only watch scroll and resize while the quote popup is actually visible.
  useEffect(() => {
    if (!rect) return;
    let frame = 0;
    const sync = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        const field = agentMessage.current;
        if (!field || !field.isConnected || field.readOnly) { setRect(null); return; }
        const range = selectedAgentRange(getSelection());
        const box = range?.getBoundingClientRect() ?? null;
        const body = sessionBody()?.getBoundingClientRect();
        const visible = box && (box.width > 0 || box.height > 0)
          && (!body || (box.bottom > body.top && box.top < body.bottom));
        setRect(visible ? box : null);
      });
    };

    window.addEventListener("scroll", sync, { capture: true, passive: true });
    window.addEventListener("resize", sync);
    return () => {
      if (frame) cancelAnimationFrame(frame);
      window.removeEventListener("scroll", sync, { capture: true });
      window.removeEventListener("resize", sync);
    };
  }, [rect !== null]);

  if (!rect) return null;

  const left = Math.round(Math.min(Math.max(8, rect.left + rect.width / 2 - 38), window.innerWidth - 84));
  const below = rect.bottom + 6;
  const top = Math.round(below + 34 <= window.innerHeight ? below : Math.max(8, rect.top - 36));
  return createPortal(
    <div className="agquote-pop" role="toolbar" aria-label="Selection actions" style={{ left, top }} onMouseDown={e => e.preventDefault()}>
      <Button small look="quiet" onClick={() => { quoteSelectedReply(); }} title="Quote selection in message (Q)">Quote<kbd>Q</kbd></Button>
    </div>,
    document.body,
  );
}

// A draft and the session it starts share the same dock nodes. Their terminals
// stay mounted while only the header and conversation are replaced.
