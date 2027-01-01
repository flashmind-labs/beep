// A coding agent session opened as a split tab inside `PaneDock`, beside or
// under the primary conversation: draws what the app holds of it at once, follows
// its pushed updates while shown, renders its entries and open question, and lets
// the user steer, answer or promote it.
import { openSession } from "./open-state.ts";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type FormEvent, type KeyboardEvent } from "react";
import type { AgentEntry, AgentPage, AgentQuestion, AgentRow } from "../../stores/agents/agents-state.ts";
import { openOf, where } from "../../stores/agents/conversation-state.ts";
import { AGENT_ACTIVE } from "../../stores/agents/sessionmenu-state.ts";
import { parseTool } from "../../stores/agents/agentlog.ts";
import { entryTimes, foldTurn, heading, progressSummary, splitTurns, turnCounts, turnMark, type Turn } from "./agentturns.ts";
import { cleanTurnError } from "./turnrows.ts";
import { openAt, openedChanged, opening } from "../../stores/agents/opened-state.ts";
import { Pending } from "./subagents-view.tsx";
import type { replyToQuestion, sendOnce } from "../../stores/agents/agentsend.ts";
import type { feed, keptTranscript } from "./session-follow.ts";
import { transcriptKey, transcripts } from "../../stores/agents/transcript-cache-state.ts";
import { viewRead } from "../../stores/agents/older-state.ts";
import { agentName } from "../../stores/agents/running-state.ts";
import { promptParts } from "../../stores/agents/promptparts-state.ts";
import { AgentStatus } from "./mode-view.tsx";
import { base, linkified, reason } from "../../ui/format.ts";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { Button, EmptyPanel, IconButton, NO_AUTO, Spinner } from "../../ui/kit.tsx";
import { OpenUiActionsProvider, useRichHtml } from "../../ui/openui.tsx";
import { conflicted, invoke } from "../../ui/tauri.ts";
import type { SplitSession } from "../../stores/agentpane/pane-state.ts";

/// What the tab calls on the session modules, handed in by the dock so this view does not import
/// the modules that reach back to it.

export interface SessionTabLinks {
  feed: Pick<typeof feed, "hold" | "live">;
  keptTranscript: typeof keptTranscript;
  sendOnce: typeof sendOnce;
  replyToQuestion: typeof replyToQuestion;
}

export function SessionTabView({ session, hidden, close, links }: { session: SplitSession; hidden: boolean; close(): void; links: SessionTabLinks }) {
  const { feed, keptTranscript, sendOnce, replyToQuestion } = links;
  const key = transcriptKey(openOf(session));
  const held = useSyncExternalStore(transcripts.subscribe, () => transcripts.peek(key));
  const [error, setError] = useState("");
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [sendErr, setSendErr] = useState("");
  const [answering, setAnswering] = useState<number | null>(null);
  /// The finished turns opened, by `turnMark`.
  const [opened, setOpened] = useState<ReadonlySet<number>>(new Set());
  useSyncExternalStore(followOpened, () => opening.revision(key));
  const scroller = useRef<HTMLDivElement>(null);
  const stuck = useRef(true);
  /// The turn that worked at the last draw, by its key.
  const [worked, setWorked] = useState<number | null>(null);
  const page = held?.page ?? null;

  useEffect(() => {
    if (hidden) return;
    const o = openOf(session);
    let shown = true;
    let release = () => {};
    // A page read by other means, the one kept on disk or the one read when the follow could not
    // open, is held like a pushed one, as a snapshot with no cursor the node could resume from.
    const keep = (page: AgentPage) => {
      if (!shown) return;
      const next = page.earlier + page.entries.length;
      transcripts.receive(key, { kind: "snapshot", page, cursor: { start: page.earlier, next, fingerprint: "" }, resumed: false });
      setError("");
    };

    // A page read after the follow went live is older than what it pushed.
    const view = () => invoke<AgentPage>("agent_view", { ...where(o), last: viewRead(window.innerHeight) }).then(page => { if (!links.feed.live(o)) keep(page); }, e => { if (shown) setError(reason(e)); });

    // A follow that cannot open is read once; the feed opens it again every few seconds.
    const hold = () => {
      if (!shown) return;
      release = feed.hold(o, () => void view());
    };

    // The page kept on disk draws at once, and the follow goes on from its cursor.
    if (transcripts.peek(key)) hold();
    else void keptTranscript(o).then(kept => { if (kept && !transcripts.peek(key)) keep(kept); hold(); });

    return () => { shown = false; release(); };
  }, [key, hidden]);

  // Before the place is measured below.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stuck.current) el.scrollTop = el.scrollHeight;
  }, [page]);

  // A turn that ends folds, unless the reader has scrolled up: then it stays open.
  const turns = page ? splitTurns(page.entries, page.earlier) : [];
  const working = page && AGENT_ACTIVE.has(page.session.status) ? turns.at(-1)?.key ?? null : null;
  if (working !== worked) {
    setWorked(working);
    const ended = turns.find(t => t.key === worked);
    if (page && ended && !stuck.current) setOpened(new Set(opened).add(turnMark(page.entries, ended, page.earlier)));
  }

  const rows = page ? splitRows(page, turns, working, opened) : [];
  const loading = rows.some(row => row.kind === "fold");

  // A turn opened at the end stays where it is, also while its steps are on the way.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el) stuck.current = atEnd(el) && !loading;
  }, [opened, loading]);

  const read = (at: number) => { if (page) void openAt(at, { session: openOf(session), page }); };

  // The folds of an opened turn are read; one that failed waits for Retry.
  useEffect(() => {
    for (const row of rows) if (row.kind === "fold" && !opening.get(row.at, key)) read(row.at);
  });

  const toggle = (mark: number) => {
    setOpened(before => {
      const next = new Set(before);
      if (!next.delete(mark)) next.add(mark);
      return next;
    });
  };
  const retry = (at: number, mark: number) => {
    read(at);
    scroller.current?.querySelector<HTMLElement>(`[data-split-turn="${mark}"]`)?.focus({ preventScroll: true });
  };

  const current = page?.session ?? null;
  const status = current?.status ?? session.status;
  const active = AGENT_ACTIVE.has(status);
  const writable = !(current?.external ?? session.external);
  const question = current?.question ?? null;

  const promote = () => {
    const row: AgentRow = current ?? {
      machine_id: session.machine_id, machine_name: session.machine_name, id: session.id, agent: session.agent,
      title: session.title, cwd: session.cwd, status: session.status, doing: null, started_at: 0, last_activity: 0,
      external: session.external, question: null, assistant: false, persona: null,
    };
    close();
    openSession(row);
  };

  const submit = async (event?: FormEvent) => {
    event?.preventDefault();
    const text = draft.trim();
    if (!text || sending || !writable) return;
    setSending(true);
    setSendErr("");
    const failed = await sendOnce(openOf(session), active ? { steer: { text } } : { prompt: { text } }, null);

    // A conflict means the session moved on; waiting/timeout means the outbox owns delivery.
    if (!failed || failed.kind === "waiting" || failed.kind === "timeout" || conflicted(failed.message)) {
      setDraft("");
      stuck.current = true;
    } else {
      setSendErr(failed.message);
    }

    setSending(false);
  };

  const stop = () => {
    void sendOnce(openOf(session), { cancel: null }, null).then(failed => { if (failed) setSendErr(failed.message); });
  };

  const answer = async (q: AgentQuestion, reply: string) => {
    setAnswering(q.id);
    const failed = await replyToQuestion(openOf(session), q.id, reply);
    if (failed && !conflicted(failed.error)) setSendErr(reason(failed.error));
    setAnswering(null);
  };

  const sendAction = async (text: string) => {
    const clean = text.trim();
    if (!clean || !writable) return "This session is read-only.";
    const failed = await sendOnce(openOf(session), active ? { steer: { text: clean } } : { prompt: { text: clean } }, null);
    if (!failed || failed.kind === "waiting" || failed.kind === "timeout" || conflicted(failed.message)) {
      stuck.current = true;
      return "";
    }
    return failed.message;
  };

  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      void submit();
    }
  };

  return <div className="agsplit">
    <div className="agsplit-head">
      <HarnessIcon agent={session.agent} className="dapp dcoderav" />
      <span className="tt">
        <b>{current?.title || session.title || agentName(session.agent)}</b>
        <small>{[base(current?.cwd || session.cwd), current?.machine_name || session.machine_name].filter(Boolean).join(" @ ")}</small>
      </span>
      <AgentStatus status={status} subagents={current?.subagents} stopping={false} />
      <Button look="quiet" small onClick={promote} title="Move this session to the main pane">Open main</Button>
    </div>
    <div className="dbody agsplit-body" ref={scroller} onScroll={event => {
      stuck.current = atEnd(event.currentTarget);
    }}>
      {!page && !error && <div className="dmuted"><Spinner /> Loading session…</div>}
      {error && <div className="derr">{error}</div>}
      {page && !page.entries.length && !question && <EmptyPanel text="No messages yet." />}
      {page && <OpenUiActionsProvider onAction={writable ? sendAction : null}><div className="dagmain">{rows.map(row => {
        switch (row.kind) {
          case "entry": return <SplitEntry key={row.at} entry={row.entry} />;
          case "line": return <div key={`line:${row.at}`} className="agsplit-tool"><span>{row.line}</span></div>;
          case "turn": return <div key={`turn:${row.mark}`} className="dcoderturn"><button type="button" className={`hd${row.open ? " open" : ""}`} data-split-turn={row.mark} aria-expanded={row.open} onClick={() => toggle(row.mark)}><span>{row.line}</span><Icon name="chev" /></button></div>;
          case "fold": return <Pending key={`fold:${row.at}`} state={opening.get(row.at, key)} retry={() => retry(row.at, row.mark)} />;
        }
      })}</div></OpenUiActionsProvider>}
      {question && <SplitQuestion question={question} busy={answering === question.id} answer={reply => { void answer(question, reply); }} />}
      {page?.error && <div className="derr">{cleanTurnError(page.error)}</div>}
    </div>
    {sendErr && <div className="derr agsplit-err">{sendErr}</div>}
    {writable && <form className="dinput small agsplit-field" onSubmit={event => { void submit(event); }}>
      <textarea rows={1} {...NO_AUTO} placeholder={`Message ${agentName(session.agent)}`} aria-label={`Message ${current?.title || agentName(session.agent)}`}
        value={draft} disabled={sending} onChange={event => setDraft(event.currentTarget.value)} onKeyDown={onKey} />
      {active && <IconButton icon="stop" label="Stop" small onClick={stop} />}
      <Button look="primary" small type="submit" aria-label="Send" disabled={sending || !draft.trim()}><Icon name="send" /></Button>
    </form>}
  </div>;
}

type SplitRow =
  | { kind: "entry"; at: number; entry: AgentEntry }
  | { kind: "line"; at: number; line: string }
  /// A finished turn's folded steps as one line, which opens them in place.
  | { kind: "turn"; mark: number; line: string; open: boolean }
  /// Folded messages of an opened turn, while they are read.
  | { kind: "fold"; at: number; mark: number };

const atEnd = (el: HTMLElement) => el.scrollHeight - el.scrollTop - el.clientHeight < 32;

/// The entries the tab draws. The turn `working` shows all of them. A finished turn's steps are folded to one line
/// until it is opened; a folded run of tools is always one line.
function splitRows(page: AgentPage, turns: Turn[], working: number | null, opened: ReadonlySet<number>): SplitRow[] {
  const { entries, earlier } = page;
  const entry = (at: number): SplitRow => ({ kind: "entry", at, entry: entries[at - earlier] });

  return turns.flatMap(t => {
    const user = t.user == null ? [] : [entry(t.user)];
    const mark = turnMark(entries, t, earlier);
    const all = () => [...t.steps, ...t.answer].flatMap((at): SplitRow[] => {
      const en = entries[at - earlier];
      if (en.fold?.kind === "Turn") return [{ kind: "fold", at, mark }];
      if (en.fold) return [{ kind: "line", at, line: progressSummary(entries, { ...t, steps: [at] }, earlier) }];
      return en.kind === "folded" ? [] : [entry(at)];
    });
    if (t.key === working) return [...user, ...all()];

    const { shown, hidden } = foldTurn(entries, t, earlier, new Set(), () => false);
    if (!hidden.length) return [...user, ...shown.map(entry), ...t.answer.map(entry)];
    const times = entryTimes(entries, t, earlier);
    const ms = times.start == null || times.end == null ? null : times.end - times.start;
    const open = opened.has(mark);
    const line = [heading("done", ms), turnCounts(entries, t, earlier)].filter(Boolean).join(" · ");
    return [...user, { kind: "turn", mark, line, open }, ...(open ? all() : [...shown.map(entry), ...t.answer.map(entry)])];
  });
}

const followOpened = (changed: () => void) => openedChanged.follow(changed);

function SplitEntry({ entry }: { entry: AgentEntry }) {
  if (entry.kind === "user") {
    const userText = promptParts(entry.text).filter(part => part.kind === "user").map(part => part.text).join("\n").trim() || entry.text;
    return <div className="dcoderen user">{userText}</div>;
  }
  if (entry.kind === "tool") {
    const { title, status } = parseTool(entry.text);
    const line = title.split("\n")[0];
    return <div className={`agsplit-tool${status === "failed" ? " bad" : ""}`}><span>{line}</span>{status && <small>{status === "in_progress" ? "running" : status}</small>}</div>;
  }
  if (entry.kind === "thought" || entry.kind === "folded") return null;
  if (entry.kind === "other") return <div className="dmuted">{entry.text}</div>;
  return <SplitAgentReply entry={entry} />;
}

function SplitAgentReply({ entry }: { entry: AgentEntry & { html?: string } }) {
  const html = useRichHtml(entry.html || linkified(entry.text));
  return <div className="dcoderen agent md">{html}</div>;
}

function SplitQuestion({ question, busy, answer }: { question: AgentQuestion; busy: boolean; answer(reply: string): void }) {
  const allow = question.options.findIndex(opt => opt.allow);
  return <div className="dcard dcoder">
    <div className="q">
      <b>{question.text}</b>
      {question.detail && <code>{question.detail}</code>}
      <div className="dups">
        {question.options.map((option, index) => <Button key={option.id} look={index === allow ? "primary" : "secondary"} danger={!option.allow && allow >= 0}
          disabled={busy} onClick={() => answer(option.id)}>{option.name}</Button>)}
      </div>
    </div>
  </div>;
}
