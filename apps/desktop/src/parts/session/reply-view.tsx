// The said rows of a coding agent's log: the user's prompt, the agent's
// reply and what came with a prompt (Beep's context, another session's
// message, a child's reply). Their bodies are sanitized Markdown HTML.
import { cleanTurnError, conversationBlocked } from "./turnrows.ts";
import { memo, useRef, type MouseEvent, type RefObject } from "react";
import { onPhone } from "../../ui/platform.ts";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { Button, CopyButton } from "../../ui/kit.tsx";
import { needsRichHtml, useRichHtml } from "../../ui/openui.tsx";
import { sessionMessageTitle, type PromptPart } from "../../stores/agents/promptparts-state.ts";
import { baseName } from "../../stores/agentpane/media-state.ts";
import { EntryTime } from "./turn-heading-view.tsx";
import { SubIcon } from "./activity-view.tsx";
import { ItemPicker, useReplyItems } from "./reply-items.tsx";
import { SectionList, useReplySections } from "./reply-sections.tsx";

/// Replies already contain the sanitized Markdown produced by the node.
/// `text` is the reply as the agent wrote it, which its copy button copies.
export interface ReplyRow { kind: "reply"; row: string; markdown: boolean; html: string; text: string; copy: boolean; running?: boolean; sentAt?: number | null }
export interface BlockedRow { kind: "blocked"; id: string; message: string }
export interface PromptRow { kind: "prompt"; row: string; html: string; files: string[]; pictures: string; sentAt?: number | null }
export type ContextRow = { kind: "context"; id: string; type: "context"; text: string } | { kind: "context"; id: string; type: "session"; name: string; project: string | null; html: string } | { kind: "context"; id: string; type: "child"; part: Extract<PromptPart, { kind: "child" }>; body: string; agent: string | null; name: string; project: string | null };

/// A triple-click selects the clicked paragraph of a reply, or the whole
/// prompt: macOS WebKit's own paragraph selection runs on past it to the end
/// of the log. Code blocks keep WebKit's line selection, which stops in them.
function selectOnTripleClick(event: MouseEvent<HTMLElement>, whole: boolean) {
  const box = event.currentTarget, target = event.target instanceof Element ? event.target : null;
  if (event.detail < 3 || event.button !== 0 || target?.closest("summary, button, [role=button], input, textarea, select") || (!whole && target?.closest("pre"))) return;

  event.preventDefault();
  const block = whole ? null : target?.closest("p, li, blockquote, h1, h2, h3, h4, h5, h6, td, th");
  getSelection()?.selectAllChildren(block && box.contains(block) ? block : box);
}

const selectReplyParagraph = (event: MouseEvent<HTMLElement>) => selectOnTripleClick(event, false);
const selectPrompt = (event: MouseEvent<HTMLElement>) => selectOnTripleClick(event, true);

function RichReplyBody({ box, html }: { box: RefObject<HTMLDivElement | null>; html: string }) {
  return <div ref={box} className="reply-body" onMouseDown={selectReplyParagraph}>{useRichHtml(html)}</div>;
}

/// Plain replies render natively via innerHTML; replies with OpenUI or Mermaid
/// reconcile through React so interactive blocks and diagrams stay mounted while streaming.
export const AgentReply = memo(function AgentReply({ reply }: { reply: ReplyRow }) {
  const box = useRef<HTMLDivElement>(null);
  const running = !!reply.running;
  const trackedHtml = reply.markdown ? reply.html : "";
  const sections = useReplySections(box, trackedHtml, running);
  const items = useReplyItems(box, trackedHtml);

  return (
    <div className={`dcoderen agent${reply.markdown ? " md" : ""}${sections ? " sectioned" : ""}`} data-row={reply.row}>
      {sections && <SectionList parts={sections} running={running} />}
      <EntryTime at={reply.sentAt ?? null} />
      {reply.copy && <CopyButton text={reply.text} look="quiet" small icon className="reply-copy" />}
      {needsRichHtml(reply.html)
        ? <RichReplyBody box={box} html={reply.html} />
        : <div ref={box} className="reply-body" onMouseDown={selectReplyParagraph} dangerouslySetInnerHTML={{ __html: reply.html }} />}
      {items && <ItemPicker parts={items} running={running} />}
    </div>
  );
});

/// `switchModel` offers to run the failed prompt again on a model the user picks.
export function AgentError({ message, switchModel = false }: { message: string; switchModel?: boolean }) {
  const shown = cleanTurnError(message);
  return <div className="derrcard" role="alert"><b>{conversationBlocked(shown) ? "Conversation blocked" : "The turn did not finish"}</b><span>{shown}</span>{switchModel && <Button small data-agretrymodel="">Retry with another model</Button>}</div>;
}

export const AgentPrompt = memo(function AgentPrompt({ prompt }: { prompt: PromptRow }) {
  return <div className="dcoderen user md" data-at={prompt.row}><b>You <EntryTime at={prompt.sentAt ?? null} /></b>{prompt.html && <div className="said" onMouseDown={selectPrompt} dangerouslySetInnerHTML={{ __html: prompt.html }} />}{prompt.files.length > 0 && <AttachedFiles paths={prompt.files} />}{prompt.pictures && <span className="pics" dangerouslySetInnerHTML={{ __html: prompt.pictures }} />}</div>;
});

/// The files a prompt named, by file name. More than five fold under a
/// count. A click opens the file (`session-click.ts`).
function AttachedFiles({ paths }: { paths: string[] }) {
  const items = <div className="attachment-items">{paths.map((path, i) => <button type="button" key={i} className="attachment-file" data-attachment-path={path} title={path}>{baseName(path)}</button>)}</div>;

  return paths.length > 5 ? <details className="attachment-batch"><summary>{paths.length} attachments</summary>{items}</details> : items;
}

export const AgentContext = memo(function AgentContext({ row }: { row: ContextRow }) {
  if (row.type === "context") return <details className="dcoderen beepctx"><summary>Beep context</summary><pre>{row.text}</pre></details>;
  if (row.type === "child") {
    const title = sessionMessageTitle(row.name) || "Child session";
    const state = row.part.state === "asking" ? "Waiting on you" : row.part.state === "closed" ? "Session ended" : row.part.state === "stopped" ? "Stopped" : row.part.state === "adopted" ? "Given to you" : "Done";
    const body = <div className="dcoderen agent md sessionbody" dangerouslySetInnerHTML={{ __html: row.body }} />;
    const mark = row.agent ? <HarnessIcon agent={row.agent} className="dapp dcoderav" /> : <SubIcon />;
    const status = <span className="ks" data-state={row.part.state}>{state}</span>;
    const source = row.project || "Session reply";

    if (row.part.state === "finished" && !onPhone()) {
      return <div className="dcoderen kidreply sessioncard folded-reply" role="group" aria-label={`Reply from ${title}`}>
        <details>
          <summary className="kh" title={source}><Icon name="chev"/>{mark}<span className="kt"><b>{title}</b></span>{status}</summary>
          {body}
        </details>
        <Button look="quiet" small data-kid={row.part.id} title={`Open ${title}`} aria-label={`Open ${title}`}><Icon name="openWindow" size={13}/></Button>
      </div>;
    }

    return <div className="dcoderen kidreply sessioncard" role="group" aria-label={`Reply from ${title}`}>
      <Button look="plain" className="kh" data-kid={row.part.id} title={`Open ${title}`}>{mark}<span className="kt"><span className="kl">{source}</span><b>{title}</b></span>{status}</Button>
      {body}
    </div>;
  }
  const title = sessionMessageTitle(row.name) || "Other session";
  return <div className="dcoderen fromsession sessioncard" role="group" aria-label={`Message from ${title}`}><div className="kh"><SubIcon /><span className="kt"><span className="kl">{row.project ? `From ${row.project}` : "Message from session"}</span><b>{title}</b></span></div><div className="sessionbody" dangerouslySetInnerHTML={{ __html: row.html }} /></div>;
});
