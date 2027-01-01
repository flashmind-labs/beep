import { useMemo, useRef, useState, type FormEvent } from "react";
import { useStore } from "zustand";
import { sendOnce } from "../../stores/agents/agentsend.ts";
import { AG, AGENT_ACTIVE } from "../../stores/agents/agents-state.ts";
import { openOf } from "../../stores/agents/conversation-state.ts";
import { familyStore, refreshFamily, showsAgents, type Family } from "../../stores/agents/family.ts";
import { agentRows, agentsLayout, type AgentLane, type AgentRow, type AgentsLayout, type AgentMessage } from "../../stores/agents/family-state.ts";
import { buildAxis, fitAxis, ROW_HEIGHT, type TimelineTurn } from "../../stores/timeline/timeline-state.ts";
import { Segmented } from "../../ui/aria-kit.tsx";
import { tokenCount } from "../../ui/format.ts";
import { Button, EmptyPanel, NO_AUTO, Picker } from "../../ui/kit.tsx";
import { sessionProject } from "../project/sessionproject.ts";
import { TimelineCanvas } from "../timeline/timeline-canvas.tsx";
import { openSession, resumeFor } from "./open-state.ts";

const VIEWS = [{ id: "chat", label: "Chat" }, { id: "agents", label: "Agents" }] as const;

/// The family of the page that shows session `session` of `machine`, when it has agents.
function useAgentsFamily(machine: string, session: string): Family | null {
  return useStore(familyStore, family => family && family.open.machine_id === machine && family.open.session === session
    && showsAgents(family) ? family : null);
}

export function AgentsToggle({ machine, session }: { machine: string; session: string }) {
  const family = useAgentsFamily(machine, session);
  return family && <Segmented label="Session view" options={VIEWS} value={family.view} onChange={view => familyStore.setState({ view })} />;
}

export function AgentsSlot({ machine, session }: { machine: string; session: string }) {
  const family = useAgentsFamily(machine, session);
  return family?.view === "agents" ? <AgentsView key={`${machine}\n${session}`} family={family} /> : null;
}

type Picked = { kind: "message"; key: string } | { kind: "lane"; id: string } | null;

/// Lanes take these colors in turn.
const HUES = 4;
const hue = (lane: number) => `hue${lane % HUES}`;
/// The closest a pinch or Ctrl + scroll goes, in pixels per minute; a family
/// short enough to fit near that goes `MIN_ZOOM_RANGE` times past fit-all.
const MAX_PX_PER_MIN = 240, MIN_ZOOM_RANGE = 8;
/// Room before and after a turn, and after the last one for a message's arc.
const AXIS = { padSec: 2, trailing: 40 };
/// The ruler and room for the canvas's scrollbar, above and below the rows.
const AROUND_ROWS = 28 + 12;

/// Time since the family's first turn: `m:ss`, or `h:mm:ss` from an hour on.
function elapsed(seconds: number) {
  const two = (n: number) => String(n).padStart(2, "0");
  const hours = Math.floor(seconds / 3600), minutes = Math.floor(seconds / 60) % 60;

  return `${hours ? `${hours}:${two(minutes)}` : minutes}:${two(seconds % 60)}`;
}

function AgentsView({ family }: { family: Family }) {
  const agents = agentsLayout(family.root, family.members, family.agents, family.turns, family.answeredAt);
  const [picked, setPicked] = useState<Picked>(null);
  const [to, setTo] = useState(family.root.id);

  const shown = picked?.kind === "message" ? agents.messages.find(message => message.key === picked.key) ?? null
    : picked === null ? agents.messages[0] ?? null : null;
  const lane = picked?.kind === "lane" ? agents.lanes.find(lane => lane.id === picked.id) ?? null : null;
  const tokens = agents.lanes.reduce((sum, lane) => sum + (lane.tokens ?? 0), 0);

  const pickMessage = (message: AgentMessage) => { setPicked({ kind: "message", key: message.key }); setTo(agents.lanes[message.to].id); };
  const pickLane = (lane: AgentLane) => { setPicked({ kind: "lane", id: lane.id }); setTo(lane.id); };
  const route = (message: AgentMessage) =>
    `${message.user ? "you" : message.from === null ? "another agent" : agents.lanes[message.from].name} to ${agents.lanes[message.to].name}`;

  return <div className="agmap">
    <div className="agmap-status">{[
      `${agents.lanes.length} agents`, `${agents.messages.length} messages`, tokens ? `${tokenCount(tokens)} tokens` : null,
      family.turns.length ? elapsed(agents.end - agents.start) : null, family.more ? "older turns not shown" : null,
    ].filter(Boolean).join(" · ")}</div>
    {family.turns.length === 0 ? <EmptyPanel text="Turns older than 30 days are not kept." /> : <>
      <AgentsTimeline agents={agents} turns={family.turns} answeredAt={family.answeredAt} picked={shown?.key ?? null} pickMessage={pickMessage} pickLane={pickLane} />
      <div className="agmap-legend"><span className="edit">edit</span><span className="run">run</span><span className="read">read</span><span className="message">message</span><span>dashed = waiting, no tokens</span></div>
      <div className="agmap-below">
        <div className="agmap-list">{agents.messages.map(message => <Button look="plain" key={message.key} className="agmap-msg" aria-pressed={shown?.key === message.key} onClick={() => pickMessage(message)}>
          <span><small>{elapsed(message.at - agents.start)}</small><b>{route(message)}</b></span><span className="text">{message.text}</span>
        </Button>)}</div>
        <div className="agmap-detail">
          {shown && <><h3>{route(shown)} · {elapsed(shown.at - agents.start)}</h3><p>{shown.text}</p></>}
          {lane && <LaneDetail lane={lane} open={lane.id === family.open.session} />}
        </div>
      </div>
    </>}
    <SendBox lanes={agents.lanes} messages={agents.messages} to={to} setTo={setTo} />
  </div>;
}

/// The project a member works in, when it is another one than the lead's.
const otherProject = (lane: AgentLane) => lane.row?.parent?.independent ? sessionProject(lane.row)?.label ?? null : null;

/// A lane's use; `open` says its chat is the page's own.
function LaneDetail({ lane, open }: { lane: AgentLane; open: boolean }) {
  const row = lane.row, project = otherProject(lane);
  const openChat = () => {
    if (open) familyStore.setState({ view: "chat" });
    else if (row) openSession(row, { back: AG.back });
  };

  return <>
    <h3>{lane.name}{project && <span className="agmap-tag">{project}</span>}</h3>
    <p className="agmap-used">{[lane.tokens === null ? null : `${tokenCount(lane.tokens)} tok`, `${lane.turns} ${lane.turns === 1 ? "turn" : "turns"}`].filter(Boolean).join(" · ")}</p>
    {row && <Button small onClick={openChat}>Open chat</Button>}
  </>;
}

interface AgentsTimelineProps {
  agents: AgentsLayout;
  turns: readonly TimelineTurn[];
  answeredAt: number;
  picked: string | null;
  pickMessage(message: AgentMessage): void;
  pickLane(lane: AgentLane): void;
}

/// The family on the Timeline's canvas: a row per agent, and an arc per message between two.
function AgentsTimeline({ agents, turns, answeredAt, picked, pickMessage, pickLane }: AgentsTimelineProps) {
  /// Pixels per minute; null shows everything.
  const [chosen, setChosen] = useState<number | null>(null);
  const [width, setWidth] = useState(720);
  const [unfolded, setUnfolded] = useState(false);
  const wrapRef = useRef<HTMLDivElement | null>(null);

  const fit = useMemo(() => fitAxis(turns, answeredAt, width, AXIS), [turns, answeredAt, width]);
  const max = Math.max(MAX_PX_PER_MIN, fit.pxPerMin * MIN_ZOOM_RANGE);
  const pxPerMin = chosen === null ? fit.pxPerMin : Math.min(max, Math.max(fit.pxPerMin, chosen));
  const axis = useMemo(() => buildAxis(turns, pxPerMin, answeredAt, answeredAt * 1000, {
    ...AXIS, gapWidth: fit.gapWidth, minBandWidth: fit.minBandWidth, minWidth: width, minTickSpacing: 64,
    origin: agents.start, tickLabel: sec => elapsed(Math.round(sec - agents.start)),
  }), [turns, pxPerMin, answeredAt, fit, width, agents.start]);

  const rows = agentRows(agents.lanes, unfolded);
  const height = rows.length * ROW_HEIGHT;
  /// The middle of a lane's row; a folded lane is at the fold's.
  const laneY = (lane: number) => {
    const own = rows.findIndex(row => row.kind === "lane" && row.lane === lane);
    const row = own < 0 ? rows.findIndex(row => row.kind === "fold") : own;
    return row * ROW_HEIGHT + ROW_HEIGHT / 2;
  };

  const label = (row: AgentRow) => {
    if (row.kind === "fold") {
      return <button key="fold" type="button" className="htl-srow agfold" aria-expanded={unfolded} onClick={() => setUnfolded(!unfolded)}>
        {row.count} agents with no recorded turns
      </button>;
    }

    const lane = agents.lanes[row.lane], used = [lane.tokens === null ? null : `${tokenCount(lane.tokens)} tok`, otherProject(lane)].filter(Boolean).join(" · ");
    return <button key={lane.id} type="button" className={`htl-srow ${hue(row.lane)}`} aria-label={lane.name} onClick={() => pickLane(lane)}>
      <span className="htl-sbar" />
      <span className="htl-sinfo"><span className="htl-stitle">{lane.name}</span>{used && <span className="htl-smeta">{used}</span>}</span>
    </button>;
  };

  const track = (row: AgentRow) => {
    if (row.kind === "fold") return <div key="fold" className="htl-track" />;

    const lane = agents.lanes[row.lane];
    return <div key={lane.id} className={`htl-track ${hue(row.lane)}`}>
      <div className="agidle" />
      {lane.spans.map(span => {
        const left = axis.xAt(span.from), spanWidth = Math.max(4, axis.xAt(span.to) - left);
        return <div key={span.from} className="htl-turn agspan" style={{ left, width: spanWidth }} onClick={() => pickLane(lane)}>
          {span.ticks.map((tick, k) => <i key={k} className={`agtick ${tick.work}`} style={{ left: Math.max(0, Math.min(axis.xAt(tick.at) - left, spanWidth - 5)) }} />)}
        </div>;
      })}
    </div>;
  };

  const arcs = <svg className="agarcs" width={axis.totalWidth} height={height}>
    {agents.messages.map(message => {
      if (message.from === null) return null;
      const at = axis.xAt(message.at), from = laneY(message.from), to = laneY(message.to);
      const path = `M${at} ${from} C${at + 34} ${from} ${at + 34} ${to} ${at} ${to}`;

      return <g key={message.key} className={`${hue(message.from)}${picked === message.key ? " on" : ""}`} onClick={() => pickMessage(message)}>
        <path className="arc" d={path} /><circle cx={at} cy={to} r={4} /><path className="hit" d={path} />
      </g>;
    })}
  </svg>;

  return <div className="agtime" role="group" aria-label="Agent timeline" style={{ height: height + AROUND_ROWS }}>
    <TimelineCanvas
      axis={{ ...axis, nowX: null }}
      rows={rows}
      wrapRef={wrapRef}
      onWidth={setWidth}
      zoom={{ pxPerMin, min: fit.pxPerMin, max, set: next => setChosen(next > fit.pxPerMin ? next : null) }}
      corner={<span>Agent</span>}
      label={label}
      track={track}
      overlay={arcs}
    />
  </div>;
}

/// A message sent from the box that the turn log does not show yet.
interface Pending {
  to: string;
  name: string;
  /// As the log will hold it: one line, cut to 200 characters.
  logged: string;
  /// How often the log showed it when it was sent.
  before: number;
  /// The app still delivers it: the node has not taken it yet.
  held: boolean;
}

const timesShown = (lanes: readonly AgentLane[], messages: readonly AgentMessage[], to: string, logged: string) =>
  messages.filter(message => message.user && lanes[message.to].id === to && message.text === logged).length;

/// A message to one agent: it joins a running turn, starts one when idle and
/// resumes an ended session. It stays listed until the turn log shows it.
function SendBox({ lanes, messages, to, setTo }: { lanes: AgentLane[]; messages: AgentMessage[]; to: string; setTo(id: string): void }) {
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  const [sent, setSent] = useState<Pending[]>([]);
  const targets = lanes.filter(lane => lane.row !== null);
  const target = targets.find(lane => lane.id === to) ?? targets[0];
  const waiting = sent.filter(one => timesShown(lanes, messages, one.to, one.logged) <= one.before);

  const send = async (event: FormEvent) => {
    event.preventDefault();
    const row = target?.row, words = text.trim();
    if (!target || !row || !words || sending) return;
    setSending(true);
    setError("");

    const logged = [...words.split(/\s+/).join(" ")].slice(0, 200).join("").trimEnd();
    const pending = { to: target.id, name: target.name, logged, before: timesShown(lanes, messages, target.id, logged) };
    const open = openOf(row);
    const failed = await sendOnce(open, AGENT_ACTIVE.has(row.status) ? { steer: { text: words } } : { prompt: { text: words } }, null,
      row.status === "ended" ? { resume: resumeFor(open) } : {});

    // Waiting and timeout mean the app still delivers it.
    if (!failed || failed.kind === "waiting" || failed.kind === "timeout") {
      setText("");
      setSent([...waiting, { ...pending, held: failed !== null }]);
      refreshFamily(row.machine_id);
    } else {
      setError(failed.message);
    }

    setSending(false);
  };

  return <form className="agmap-send" onSubmit={event => void send(event)}>
    <Picker field label="Recipient" value={target?.id ?? null} options={targets.map(lane => ({ id: lane.id, label: `to ${lane.name}` }))} onChange={setTo} />
    <input aria-label="Message" placeholder="Tell an agent something while it works" value={text} onChange={event => setText(event.currentTarget.value)} {...NO_AUTO} />
    <Button look="primary" type="submit" disabled={!target || !text.trim() || sending}>Send</Button>
    {waiting.map((one, i) => <span key={i} className="agmap-pending" role="status">{one.held ? "Waiting for" : "Sent to"} {one.name}: {one.logged}</span>)}
    {error && <span className="derr" role="alert">{error}</span>}
  </form>;
}
