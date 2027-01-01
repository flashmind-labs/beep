import { useState, type FormEvent, type KeyboardEvent } from "react";
import { useStore } from "zustand";
import { sendOnce } from "../../stores/agents/agentsend.ts";
import { AG, AGENT_ACTIVE } from "../../stores/agents/agents-state.ts";
import { openOf } from "../../stores/agents/conversation-state.ts";
import { familyStore, refreshFamily, showsTeam, type Family } from "../../stores/agents/family.ts";
import { teamLayout, type TeamLane, type TeamLayout, type TeamMessage } from "../../stores/agents/family-state.ts";
import { Segmented } from "../../ui/aria-kit.tsx";
import { tokenCount } from "../../ui/format.ts";
import { Button, EmptyPanel, NO_AUTO, Picker } from "../../ui/kit.tsx";
import { sessionProject } from "../project/sessionproject.ts";
import { openSession, resumeFor } from "./open-state.ts";

const VIEWS = [{ id: "chat", label: "Chat" }, { id: "team", label: "Team" }] as const;

/// The family of the page that shows session `session` of `machine`, when it has a team.
function useTeam(machine: string, session: string): Family | null {
  return useStore(familyStore, family => family && family.open.machine_id === machine && family.open.session === session
    && showsTeam(family) ? family : null);
}

export function TeamToggle({ machine, session }: { machine: string; session: string }) {
  const family = useTeam(machine, session);
  return family && <Segmented label="Session view" options={VIEWS} value={family.view} onChange={view => familyStore.setState({ view })} />;
}

export function TeamSlot({ machine, session }: { machine: string; session: string }) {
  const family = useTeam(machine, session);
  return family?.view === "team" ? <TeamView key={`${machine}\n${session}`} family={family} /> : null;
}

type Picked = { kind: "message"; key: string } | { kind: "lane"; id: string } | null;

// The graph in the SVG's own units.
const NAMES = 170, WIDTH = 1120, PLOT = WIDTH - NAMES - 12, LANE = 72, TOP = 50;
const laneY = (lane: number) => TOP + lane * LANE;
/// Lanes take these colors in turn.
const HUES = 4;
const hue = (lane: number) => `hue${lane % HUES}`;

/// Time since the family's first turn: `m:ss`, or `h:mm:ss` from an hour on.
function elapsed(seconds: number) {
  const two = (n: number) => String(n).padStart(2, "0");
  const hours = Math.floor(seconds / 3600), minutes = Math.floor(seconds / 60) % 60;

  return `${hours ? `${hours}:${two(minutes)}` : minutes}:${two(seconds % 60)}`;
}

function TeamView({ family }: { family: Family }) {
  const team = teamLayout(family.root, family.members, family.agents, family.turns, family.answeredAt);
  const [picked, setPicked] = useState<Picked>(null);
  const [to, setTo] = useState(family.root.id);

  const shown = picked?.kind === "message" ? team.messages.find(message => message.key === picked.key) ?? null
    : picked === null ? team.messages[0] ?? null : null;
  const lane = picked?.kind === "lane" ? team.lanes.find(lane => lane.id === picked.id) ?? null : null;
  const tokens = team.lanes.reduce((sum, lane) => sum + (lane.tokens ?? 0), 0);

  const pickMessage = (message: TeamMessage) => { setPicked({ kind: "message", key: message.key }); setTo(team.lanes[message.to].id); };
  const pickLane = (lane: TeamLane) => { setPicked({ kind: "lane", id: lane.id }); setTo(lane.id); };
  const route = (message: TeamMessage) =>
    `${message.user ? "you" : message.from === null ? "another agent" : team.lanes[message.from].name} to ${team.lanes[message.to].name}`;

  return <div className="agteam">
    <div className="agteam-status">{[
      `${team.lanes.length} agents`, `${team.messages.length} messages`, tokens ? `${tokenCount(tokens)} tokens` : null,
      family.turns.length ? elapsed(team.end - team.start) : null, family.more ? "older turns not shown" : null,
    ].filter(Boolean).join(" · ")}</div>
    {family.turns.length === 0 ? <EmptyPanel text="Turns older than 30 days are not kept." /> : <>
      <div className="agteam-scroll"><Graph team={team} picked={shown?.key ?? null} pickMessage={pickMessage} pickLane={pickLane} /></div>
      <div className="agteam-legend"><span className="edit">edit</span><span className="run">run</span><span className="read">read</span><span className="message">message</span><span>dashed = waiting, no tokens</span></div>
      <div className="agteam-below">
        <div className="agteam-list">{team.messages.map(message => <Button look="plain" key={message.key} className="agteam-msg" aria-pressed={shown?.key === message.key} onClick={() => pickMessage(message)}>
          <span><small>{elapsed(message.at - team.start)}</small><b>{route(message)}</b></span><span className="text">{message.text}</span>
        </Button>)}</div>
        <div className="agteam-detail">
          {shown && <><h3>{route(shown)} · {elapsed(shown.at - team.start)}</h3><p>{shown.text}</p></>}
          {lane && <LaneDetail lane={lane} open={lane.id === family.open.session} />}
        </div>
      </div>
    </>}
    <SendBox lanes={team.lanes} messages={team.messages} to={to} setTo={setTo} />
  </div>;
}

/// The project a member works in, when it is another one than the lead's.
const otherProject = (lane: TeamLane) => lane.row?.parent?.independent ? sessionProject(lane.row)?.label ?? null : null;

/// A lane's use; `open` says its chat is the page's own.
function LaneDetail({ lane, open }: { lane: TeamLane; open: boolean }) {
  const row = lane.row, project = otherProject(lane);
  const openChat = () => {
    if (open) familyStore.setState({ view: "chat" });
    else if (row) openSession(row, { back: AG.back });
  };

  return <>
    <h3>{lane.name}{project && <span className="agteam-tag">{project}</span>}</h3>
    <p className="agteam-used">{[lane.tokens === null ? null : `${tokenCount(lane.tokens)} tok`, `${lane.turns} ${lane.turns === 1 ? "turn" : "turns"}`].filter(Boolean).join(" · ")}</p>
    {row && <Button small onClick={openChat}>Open chat</Button>}
  </>;
}

const onActivate = (act: () => void) => (event: KeyboardEvent) => {
  if (event.key !== "Enter" && event.key !== " ") return;
  event.preventDefault();
  act();
};

function Graph({ team, picked, pickMessage, pickLane }: { team: TeamLayout; picked: string | null; pickMessage(message: TeamMessage): void; pickLane(lane: TeamLane): void }) {
  const x = (at: number) => NAMES + (at - team.start) / (team.end - team.start) * PLOT;
  const height = team.lanes.length * LANE + 32;

  return <svg className="agteam-graph" viewBox={`0 0 ${WIDTH} ${height}`} role="group" aria-label="Agent timeline">
    {[0, 1, 2, 3, 4, 5, 6].map(step => {
      const at = team.start + (team.end - team.start) * step / 6;
      return <g key={step} aria-hidden="true"><line className="grid" x1={x(at)} x2={x(at)} y1={22} y2={height - 20} /><text x={x(at)} y={14} textAnchor={step === 6 ? "end" : "start"}>{elapsed(Math.round(at - team.start))}</text></g>;
    })}
    {team.lanes.map((lane, i) => {
      const y = laneY(i), project = otherProject(lane);
      return <g key={lane.id} className={hue(i)}>
        <g className="lane" role="button" tabIndex={0} aria-label={lane.name} onClick={() => pickLane(lane)} onKeyDown={onActivate(() => pickLane(lane))}>
          <rect className="area" x={0} y={y - 18} width={NAMES - 10} height={40} />
          <circle cx={10} cy={y - 5} r={4} />
          <text className="name" x={22} y={y}>{lane.name.length > 18 ? `${lane.name.slice(0, 17)}…` : lane.name}</text>
          <text x={22} y={y + 16}>{[lane.tokens === null ? null : `${tokenCount(lane.tokens)} tok`, project].filter(Boolean).join(" · ")}</text>
        </g>
        <line className="idle" x1={NAMES} x2={NAMES + PLOT} y1={y} y2={y} />
        {lane.spans.map(span => <g key={span.from} onClick={() => pickLane(lane)}>
          <rect className="span" x={x(span.from)} y={y - 16} width={Math.max(4, x(span.to) - x(span.from))} height={32} rx={6} />
          {span.ticks.map((tick, k) => <rect key={k} className={`tick ${tick.work}`} x={Math.min(x(tick.at), x(span.to) - 5) + 1} y={y - 10} width={3} height={20} rx={1.5} />)}
        </g>)}
      </g>;
    })}
    {team.messages.map(message => {
      if (message.from === null) return null;
      const at = x(message.at), from = laneY(message.from), to = laneY(message.to);
      const path = `M${at} ${from} C${at + 34} ${from} ${at + 34} ${to} ${at} ${to}`;

      return <g key={message.key} className={`${hue(message.from)}${picked === message.key ? " on" : ""}`} onClick={() => pickMessage(message)}>
        <path className="arc" d={path} /><circle cx={at} cy={to} r={4} /><path className="hit" d={path} />
      </g>;
    })}
  </svg>;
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

const timesShown = (lanes: readonly TeamLane[], messages: readonly TeamMessage[], to: string, logged: string) =>
  messages.filter(message => message.user && lanes[message.to].id === to && message.text === logged).length;

/// A message to one agent: it joins a running turn, starts one when idle and
/// resumes an ended session. It stays listed until the turn log shows it.
function SendBox({ lanes, messages, to, setTo }: { lanes: TeamLane[]; messages: TeamMessage[]; to: string; setTo(id: string): void }) {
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

  return <form className="agteam-send" onSubmit={event => void send(event)}>
    <Picker field label="Recipient" value={target?.id ?? null} options={targets.map(lane => ({ id: lane.id, label: `to ${lane.name}` }))} onChange={setTo} />
    <input aria-label="Message" placeholder="Tell an agent something while it works" value={text} onChange={event => setText(event.currentTarget.value)} {...NO_AUTO} />
    <Button look="primary" type="submit" disabled={!target || !text.trim() || sending}>Send</Button>
    {waiting.map((one, i) => <span key={i} className="agteam-pending" role="status">{one.held ? "Waiting for" : "Sent to"} {one.name}: {one.logged}</span>)}
    {error && <span className="derr" role="alert">{error}</span>}
  </form>;
}
