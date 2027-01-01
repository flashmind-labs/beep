import { machineName } from "../../stores/agents/nesting-state.ts";
import { Dropdown } from "../../ui/dropdown.tsx";
import { useEffect, useEffectEvent, useState } from "react";
import { createStore } from "zustand/vanilla";
import { useStore } from "zustand";
import { type AgentPage, type AgentRow } from "../../stores/agents/agents-state.ts";
import { promptParts, relayMessage } from "../../stores/agents/promptparts-state.ts";
import { sessions } from "../../stores/agents/sessions.ts";
import { sessionKey } from "../../stores/agents/conversation-state.ts";
import { nativeTarget } from "../../parts/session/session-frame.tsx";
import { go } from "../../parts/center/nav.ts";
import { invoke } from "../../ui/tauri.ts";
import { reason } from "../../ui/format.ts";
import { Button, SheetHead, Spinner } from "../../ui/kit.tsx";
import { openSheet } from "../../ui/parts.tsx";
import { getItem, setItem } from "../../ui/storage.ts";
import { writeClipboard } from "../../ui/clipboard.ts";
import { HarnessIcon } from "../../ui/icons.tsx";

export type Contact = { row: AgentRow; name: string; project: string; status: string; group: string; online: boolean };
type Delivery = { messageId?: string; from: string; to: string; route: string; status: string; at: number };
const logKey = "beep.agent.routes.v1";
const identity = (r: AgentRow) => r.agent + ":" + sessionKey(r);
const address = (r: AgentRow) => ({ machineId: r.machine_id, agent: r.agent, session: r.id });
const describe = (c: Contact) => [c.project, c.row.machine_name, c.row.agent, c.name, c.row.id.slice(0, 8)].join(" · ");

function recent(): Delivery[] {
  try {
    const entries: unknown = JSON.parse(getItem(logKey) ?? "[]");
    return Array.isArray(entries) ? entries.filter((e: unknown): e is Delivery =>
      !!e && typeof e === "object" && "at" in e && typeof e.at === "number" &&
      (!("messageId" in e) || typeof e.messageId === "string") &&
      "from" in e && typeof e.from === "string" && "to" in e && typeof e.to === "string" &&
      "route" in e && typeof e.route === "string" && "status" in e && typeof e.status === "string").slice(0, 100) : [];
  } catch { return []; }
}

const deliveries = createStore(recent);
function record(event: Delivery) {
  const next = [event, ...deliveries.getState()].slice(0, 100);
  deliveries.setState(next, true);
  setItem(logKey, JSON.stringify(next));
}

async function transcript(row: AgentRow) {
  const page = await invoke<AgentPage>("agent_view", { ...address(row), last: 40 });
  if (!page?.session || identity(page.session) !== identity(row) || !Array.isArray(page.entries)) throw new Error("Could not verify this chat.");
  return page.entries;
}

type Route = { name: "Herdr"; terminal: number; pid: number } | { name: "Beep" | "Codex" };
const managed = (r: AgentRow) => sessions.some(s => identity(s) === identity(r) && !s.external && s.status !== "ended");

async function routeTo(row: AgentRow): Promise<Route> {
  if (managed(row)) return { name: "Beep" };
  const owner = nativeTarget(await invoke<unknown>("native_thread", { ...address(row), prompt: null }));
  if (typeof owner === "object" && owner.kind === "herdr") return { name: "Herdr", terminal: owner.terminal, pid: owner.pid };
  if (owner === true && row.agent === "codex") return { name: "Codex" };
  if (owner === "busy") throw new Error("The original client owns this session. Beep could not verify a writable terminal.");
  if (typeof owner === "object") throw new Error("This chat is attached to tmux. Open its terminal to send a message.");
  if (owner === true) throw new Error("The native server is connected. This session needs an interactive terminal to accept messages.");
  throw new Error("No live owner found. Resume this exact chat in its original client to receive messages.");
}

export function coordination(source: Contact, targets: Contact[]) {
  const { render, close } = openSheet("Agent messaging", "am-sheet project-rename-sheet");
  render(<Connection source={source} targets={targets} close={close} />);
}

function Connection({ source, targets, close }: { source: Contact; targets: Contact[]; close(): void }) {
  const [route, found] = useState<Route | null>(null);
  const [error, fail] = useState("");
  const [attempt, retry] = useState(0);
  const [copied, setCopied] = useState(false);
  const { row } = source;
  const machine = machineName(row.machine_name);
  const id = row.id + "@" + machine;
  useEffect(() => {
    let active = true;
    if (!source.online) fail(row.machine_name + " is offline.");
    else void routeTo(row).then(result => { if (active) found(result); }, e => { if (active) fail(reason(e)); });
    return () => { active = false; };
  }, [source, row, attempt]);
  return <div className="pr-form project-connection">
    <SheetHead title="Agent messaging" />
    <strong>{source.name}</strong>
    <p>{source.project} · {row.machine_name}</p>
    {route ? <>
      <p role="status">Connected via {route.name}{route.name === "Herdr" && " · t" + route.terminal}</p>
      <code>{id}</code>
    </> : error ? <p role="alert">{error}</p> : <p><Spinner /> Checking the original session…</p>}
    <p>Run <code>beep-agent list</code> in this project to see available peers.</p>
    <div className="gp-foot">
      <Button look="quiet" onClick={close}>Done</Button>
      {error && source.online && <Button look="quiet" onClick={() => { fail(""); retry(n => n + 1); }}>Retry</Button>}
      {route && <Button look="quiet" onClick={() => void writeClipboard(id).then(() => setCopied(true))}>{copied ? "Copied" : "Copy address"}</Button>}
      <Button look="primary" onClick={() => { close(); relay(source, targets); }}>Send to agent…</Button>
    </div>
  </div>;
}

async function deliver(row: AgentRow, route: Route, prompt: string) {
  if (route.name === "Beep") {
    if (!managed(row)) throw new Error("Session ended.");
    await invoke("agent_steer", { ...address(row), steer: { prompt: { text: prompt } }, seen: null });
    return;
  }
  const terminal = route.name === "Herdr" ? { terminal: [route.terminal, route.pid] } : {};
  const accepted = await invoke<unknown>("native_thread", { ...address(row), ...terminal, prompt }, 95000);
  if (accepted !== true) throw new Error("The original session is unavailable.");
}

export function relay(source: Contact, contacts: Contact[]) {
  let pending = false;
  const { close, render } = openSheet("Send to agent", "am-sheet project-rename-sheet", { canClose: () => !pending });
  render(<Relay source={source} targets={contacts.filter(c => c.online && identity(c.row) !== identity(source.row))}
    close={close} busy={value => { pending = value; }} />);
}

function Relay({ source, targets, close, busy }: { source: Contact; targets: Contact[]; close(): void; busy(value: boolean): void }) {
  const [id, select] = useState("");
  const target = targets.find(t => identity(t.row) === id);
  const [route, setRoute] = useState<Route | null>(null);
  const [text, write] = useState("");
  const [error, fail] = useState("");
  const [sending, setSending] = useState(false);
  const [reading, setReading] = useState(false);
  const [result, finish] = useState("");
  useEffect(() => {
    let active = true;
    if (target) void routeTo(target.row).then(r => { if (active) setRoute(r); }, e => { if (active) fail(reason(e)); });
    return () => { active = false; };
  }, [target]);

  async function insert() {
    setReading(true);
    try {
      const entries = await transcript(source.row);
      const reply = entries.reverse().find(e => e.kind === "agent" && e.text?.trim());
      if (!reply) throw new Error("No agent reply in the last 40 entries.");
      write(prev => [prev, reply.text].filter(Boolean).join("\n\n"));
    } catch (e) { fail(reason(e)); }
    finally { setReading(false); }
  }

  async function send() {
    if (!target || !route || !text.trim() || sending || result) return;
    busy(true);
    setSending(true);
    fail("");
    const messageId = "m" + btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16))))
      .replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
    const event = { messageId, at: Date.now(), from: identity(source.row), to: identity(target.row), route: route.name };
    const machine = machineName(source.row.machine_name);
    const prompt = relayMessage({
      id: source.row.id + "@" + machine, project: (source.row.place?.main || source.row.cwd).split("/").filter(Boolean).at(-1) ?? source.project, provider: source.row.agent,
      live: source.online && source.status !== "History" && !!machine,
    }, messageId, text.trim());
    try {
      await deliver(target.row, route, prompt);
      record({ ...event, status: "Accepted" });
      finish("Accepted by " + route.name + ". Open the destination to read its reply.");
    } catch (e) {
      record({ ...event, status: "Unconfirmed" });
      fail(reason(e));
      finish("Delivery unconfirmed. Check the destination before sending again.");
    } finally { busy(false); setSending(false); }
  }

  return <div className="pr-form">
    <SheetHead title="Send to agent" />
    <p>From {describe(source)}</p>
    <Dropdown field label="Destination agent" value={id || null} disabled={!targets.length || sending || !!result}
      placeholder={targets.length ? "Choose a destination" : "No other chats on online machines"}
      options={targets.map(c => ({ id: identity(c.row), label: describe(c) }))}
      onChange={value => { select(value); setRoute(null); fail(""); }} />
    {target && !result && <p>{route ? "Via " + route.name + " · " + target.row.cwd : error ? "" : "Checking live session…"}</p>}
    <textarea className="gp-field" aria-label="Relay message" placeholder="Write a message or include the latest reply" rows={6}
      value={text} disabled={sending || !!result} onChange={e => write(e.currentTarget.value)} />
    {error && <div className="am-msg bad" role="alert">{error}</div>}
    {result && <p role="status">{result}</p>}
    <div className="gp-foot">
      {!result && <Button look="quiet" disabled={reading || sending} onClick={() => void insert()}>{reading ? <Spinner /> : "Include latest reply"}</Button>}
      <Button look="quiet" disabled={sending} onClick={close}>{result ? "Done" : "Cancel"}</Button>
      {result && target ? <Button look="primary" onClick={() => { close(); go("pane", { agent: target.row }); }}>Open destination</Button>
        : <Button look="primary" disabled={!route || !text.trim() || sending || reading} onClick={() => void send()}>{sending ? <Spinner /> : "Send"}</Button>}
    </div>
  </div>;
}

function Network({ events, contacts }: { events: Delivery[]; contacts: Map<string, Contact> }) {
  const sample = !events.length;
  const pairs = new Map<string, { from: string; to: string; count: number }>();
  for (const { from, to } of events) {
    const key = JSON.stringify([from, to]);
    const pair = pairs.get(key);
    if (pair) pair.count++;
    else if (pairs.size < 8) pairs.set(key, { from, to, count: 1 });
  }
  const edges = sample ? [
    { from: "Claude Code", to: "Codex", count: 1 },
    { from: "Claude Code", to: "Antigravity", count: 1 },
    { from: "Codex", to: "Antigravity", count: 1 },
  ] : [...pairs.values()];
  const left = [...new Set(edges.map(e => e.from))];
  const right = [...new Set(edges.map(e => e.to))];
  const height = Math.max(left.length, right.length) * 56;
  const y = (ids: string[], id: string) => height * (ids.indexOf(id) + .5) / ids.length;
  function labels(ids: string[]) {
    return <div className="flow-labels">{ids.map(id => {
      const c = contacts.get(id);
      return <div key={id} title={c ? describe(c) : id}>
        <HarnessIcon agent={c?.row.agent ?? (sample ? id === "Claude Code" ? "claude" : id === "Codex" ? "codex" : "agy" : "")}/>
        <span>{c?.name ?? id}<small>{c ? c.project + " · " + c.row.machine_name : sample ? id === "Claude Code" ? "Planning" : id === "Codex" ? "Implementation" : "Review" : "External"}</small></span>
      </div>;
    })}</div>;
  }
  return <div className="agent-flow">
    {labels(left)}
    <svg viewBox={"0 0 200 " + height} preserveAspectRatio="none" style={{ height }} aria-label={sample ? "Sample message routes" : "Recent message routes"} role="img">
      {edges.map(({ from, to, count }) => {
        const start = y(left, from), end = y(right, to);
        return <g key={JSON.stringify([from, to])}>
          <title>{contacts.get(from)?.name ?? from} → {contacts.get(to)?.name ?? to} · {count}</title>
          <path d={`M6 ${start} C96 ${start} 104 ${end} 189 ${end}`} fill="none" stroke="currentColor" opacity=".65" strokeWidth={Math.min(4, 1 + Math.log2(count))}/>
          <circle cx="6" cy={start} r="3" fill="currentColor"/>
          <path d={`M188 ${end-4} l8 4 -8 4Z`} fill="currentColor"/>
        </g>;
      })}
    </svg>
    {labels(right)}
  </div>;
}

export function Communication({ contacts, destinations }: { contacts: Contact[]; destinations: Contact[] }) {
  const sent = useStore(deliveries);
  const [observed, update] = useState<Delivery[]>([]);
  const [note, report] = useState("");
  const [reading, setReading] = useState(false);
  const byId = new Map(contacts.map(c => [identity(c.row), c]));
  async function scan() {
    setReading(true);
    const list = destinations.filter(c => c.online).sort((a, b) => (b.row.last_activity ?? 0) - (a.row.last_activity ?? 0)).slice(0, 20);
    const found: Delivery[] = [];
    let missing = 0;
    async function inspect(target: Contact) {
      try {
        const entries = await transcript(target.row);
        for (const e of entries) {
          if (e.kind !== "user" || !e.text) continue;
          for (const part of promptParts(e.text)) {
            if (part.kind !== "session" || !part.id) continue;
            const peers = contacts.filter(c => part.id === c.row.id + "@" + c.row.machine_name || part.id === c.row.id + "@" + machineName(c.row.machine_name) || part.id === c.row.id);
            found.push({ messageId: part.messageId ?? "", from: peers.length === 1 ? identity(peers[0].row) : part.name || part.id,
              to: identity(target.row), route: part.parent ? "Reply" : "Transcript", status: "Observed", at: e.sent_at ? e.sent_at * 1000 : 0 });
          }
        }
      } catch { missing++; }
    }
    for (let i = 0; i < list.length; i += 3) await Promise.all(list.slice(i, i + 3).map(inspect));
    update(found.filter(e => e.from !== e.to));
    report(missing ? missing + " chats unavailable" : "");
    setReading(false);
  }
  const available = destinations.some(c => c.online);
  const load = useEffectEvent(() => { if (!reading) void scan(); });
  useEffect(() => { if (available) load(); }, [available]);
  function endpoint(id: string) {
    const c = byId.get(id);
    return c ? <Button look="plain" title={describe(c)} onClick={() => go("pane", { agent: c.row })}>
      <HarnessIcon agent={c.row.agent}/><span>{c.name}<small>{c.project} · {c.row.machine_name}</small></span>
    </Button> : <span>{id.split("\n").at(-1)}</span>;
  }
  // A local relay may also arrive through the destination's transcript.
  const seen = new Set<string>();
  const events = [...sent.filter(e => e.status === "Accepted"), ...observed, ...sent.filter(e => e.status !== "Accepted")]
    .filter(e => {
      if (!e.messageId) return true;
      const key = JSON.stringify([e.to, e.messageId]);
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    }).sort((a, b) => b.at - a.at);
  const confirmed = events.filter(e => e.status !== "Unconfirmed");
  const live = destinations.filter(c => c.online && c.status !== "History");
  const groups = new Map<string, Contact[]>();
  for (const c of live) {
    const key = JSON.stringify([c.row.machine_id, c.group]);
    const group = groups.get(key);
    if (group) group.push(c);
    else groups.set(key, [c]);
  }
  return <section className="agent-routes">
    <div className="flow-head"><strong>Message routes</strong>
      {!confirmed.length && <small>Sample network</small>}
      <Button small look="quiet" aria-label="Check recent chats" disabled={reading} onClick={() => void scan()}>{reading ? <Spinner /> : "Refresh activity"}</Button>
    </div>
    <Network events={confirmed} contacts={byId} />
    {note && <small role="status">{note}</small>}
    <div className="flow-head"><strong>Live agents</strong><small>{live.length}</small></div>
    {!live.length && <small>No active sessions connected</small>}
    {[...groups].map(([key, group]) => <div key={key} className="flow-group">
      <div className="flow-head">{group[0].project}<small>{group[0].row.machine_name}</small></div>
      {group.map(c => <div className="flow-peer" key={identity(c.row)}>
        <HarnessIcon agent={c.row.agent} />
        <Button look="plain" title={describe(c)} onClick={() => go("pane", { agent: c.row })}>{c.name}</Button>
        <Button small look="quiet" title="Check connection" onClick={() => coordination(c, destinations)}>{c.status}</Button>
        <Button small disabled={destinations.length < 2} onClick={() => relay(c, destinations)}>Relay…</Button>
      </div>)}
    </div>)}
    {!!events.length && <div className="flow-head"><strong>Recent activity</strong></div>}
    {events.map((e, i) => <div className="agent-route" key={e.at + ":" + i}>
      {endpoint(e.from)}<div>→<small>{e.route} · {e.status}</small>{e.at > 0 && <small>{new Date(e.at).toLocaleString()}</small>}</div>{endpoint(e.to)}
    </div>)}
  </section>;
}
