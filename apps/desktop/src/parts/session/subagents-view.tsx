import { Icon } from "../../ui/icons.tsx";
import { useRichHtml } from "../../ui/openui.tsx";
import { Button, Spinner } from "../../ui/kit.tsx";
import type { Loading } from "../../stores/agents/opened-state.ts";
import { StepMarkView, type StepMark } from "./turn-heading-view.tsx";

export type SubagentResult =
  | { kind: "html"; html: string }
  | { kind: "text"; text: string }
  /// The answer was cut from the call: it is being read, or that failed.
  | { kind: "pending"; state: Loading | null; retry: (() => void) | null };

export interface SubagentRow {
  at: number; title: string; agent: string; meta: string; mark: StepMark;
  background?: boolean;
  /// The project of one that works in another than its parent.
  project?: string;
  target: { kind: "child"; id: string; key: string } | { kind: "native" } | { kind: "summary" };
  dismiss: boolean; stoppable: boolean; result: SubagentResult | null;
  prompt: { text: string; open: boolean } | null;
}

/// A body not here yet: a spinner while it is read, then what went wrong and a retry.
export function Pending({ state, retry }: { state: Loading | null; retry: (() => void) | null }) {
  if (state?.kind !== "failed") return <div className="call-pending" data-loading role="status"><Spinner label="Loading the output" /></div>;
  return <div className="call-pending" role="status"><span>{state.text}</span>{retry && <Button small onClick={event => {
    // The button goes while it reads: focus stays on its row.
    const row = event.currentTarget.closest(".dcoderen.tool") ?? event.currentTarget.closest(".res")?.previousElementSibling;
    retry();
    if (row instanceof HTMLElement) row.focus({ preventScroll: true });
  }}>Retry</Button>}</div>;
}

export function SubagentsView({ rows }: { rows: readonly SubagentRow[] }) {
  return <>{rows.map(row => <Subagent key={row.target.kind === "child" ? `${row.at}:${row.target.id}` : row.at} row={row} />)}</>;
}

function Subagent({ row }: { row: SubagentRow }) {
  const kind = row.background
    ? <span className="kind bg" title="Background ACP session"><Icon name="layers" size={11} />{row.agent || "background"}</span>
    : row.agent ? <span className="kind">{row.agent}</span> : null;
  const button = <button className={`dsubrow${row.stoppable ? " stoppable" : ""}`} data-kid={row.target.kind === "child" ? row.target.id : undefined} data-key={row.target.kind === "child" ? row.target.key : undefined} data-native={row.target.kind === "native" ? row.at : undefined} data-subsummary={row.target.kind === "summary" ? row.at : undefined} title={`Open ${row.title}`}><span className="mk"><StepMarkView mark={row.mark} /></span><span className="t"><b>{row.title}{kind}{row.project && <span className="kind">{row.project}</span>}</b><small>{row.meta}</small></span>{row.dismiss && <em className="x" data-subclose={row.at} title="Dismiss from pane"><Icon name="x" /></em>}{row.stoppable && <em className="kstop" data-kidstop title={`Stop ${row.title}`}>Stop</em>}</button>;
  if (row.result !== null) return <>{button}{row.result.kind === "html" ? <SubagentMarkdown html={row.result.html} /> : row.result.kind === "text" ? <div className="dmuted res">{row.result.text}</div> : <div className="dmuted res"><Pending state={row.result.state} retry={row.result.retry} /></div>}</>;
  if (!row.prompt) return button;
  return <div className="dsubprompt" data-row={row.at} data-at={row.at}>{button}<button className="prompt-toggle" data-prompt={row.at} aria-expanded={row.prompt.open}><span style={{ display: "contents" }}><Icon name="chev" /></span>Prompt</button>{row.prompt.open && <pre>{row.prompt.text}</pre>}</div>;
}

function SubagentMarkdown({ html }: { html: string }) {
  const body = useRichHtml(html);
  return <div className="dmuted res md">{body}</div>;
}
