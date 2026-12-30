import { HintView, type HintViewModel } from "../../parts/bar/hints-view.tsx";
import type { CSSProperties } from "react";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { bareVersion, coderColumns, coders, machineTag, nodeBehind, nodeVersion, removalNote, specLine, toolChips } from "../../stores/machines/machines-state.ts";
import { adapterLine } from "../../stores/machines/adapters-state.ts";
import type { Asking, Machine } from "./machines.tsx";
import { clockWarning } from "../../stores/machines/clock.ts";
import { Button, onRowKey, SkeletonRows } from "../../ui/kit.tsx";
import { linkLabel, unlinkedServer } from "./jointicket.tsx";
import { onPhone } from "../../ui/platform.ts";

interface ListProps {
  list: Machine[] | null;
  error: string;
  hosted: boolean;
  mac: string | null;
  newest: string | null;
  asking: Asking | null;
  adapterTries: Map<string, { busy: boolean; error: string }>;
  hints: HintViewModel | null;
  age: (milliseconds: number) => string;
  open: (id: string) => void;
  add: () => void;
  link: () => void;
  askRemove: (id: string) => void;
  cancelRemove: () => void;
  remove: () => void;
  retryAdapter: (id: string) => void;
}

type ColumnStyle = CSSProperties & { "--ag": number };

export function MachineList(p: ListProps) {
  const list = p.list ?? [], on = list.filter(m => m.online).length;
  const summary = p.list ? [on && `${on} online`, list.length - on && `${list.length - on} offline`].filter(Boolean).join(", ") : "";
  const say = summary || "Where Beep runs commands and coding agents";
  const columns = coderColumns(list.map(m => m.env?.tools ?? []));
  // A grid cannot repeat a column zero times, so a list without agents keeps one, empty.
  const style: ColumnStyle = { "--ag": Math.max(1, columns.length) };
  const linkFirst = unlinkedServer(p.list);
  const actions = <span className="dline"><Button look={linkFirst ? "primary" : "quiet"} id="mcLinkDesktop" onClick={p.link}>{linkLabel()}</Button><Button look={onPhone() || linkFirst ? "secondary" : "primary"} id="mcAdd" onClick={p.add}>Add a machine</Button></span>;
  return <>
    {p.hosted ? <div className="dmc-head"><span className="dmuted">{say}</span>{actions}</div> : <div className="dhead"><span className="tt"><b>Machines</b><small>{say}</small></span>{actions}</div>}
    {p.hosted && !onPhone() && !!list.length && <div className="dmr dmr-head" aria-hidden="true"><span>Cores</span><span>Memory</span><span>Node</span></div>}
    {p.error && <div className="derr dpadx">{p.error}</div>}
    {p.list && !list.length ? <div className="dempty"><span className="dicon"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round"><rect x="3" y="4" width="18" height="7" rx="2" /><rect x="3" y="13" width="18" height="7" rx="2" /><path d="M7 7.5h.01M7 16.5h.01" /></svg></span><b className="dbig">No machines yet.</b><span className="dmuted dblock">Add one to run commands and coding agents on it.</span></div> : <div className={`dlist${p.hosted ? " dset-box" : ""}`}>{p.hosted && !onPhone()
      ? list.map(m => <MachineRow key={m.id} machine={m} props={p} />)
      : <div className="dmt" style={style}>{list.map(m => <MachineCard key={m.id} machine={m} columns={columns} props={p} />)}</div>}</div>}
    {!p.hosted && p.hints && <HintView value={p.hints} />}
  </>;
}

/// The question under a machine that waits for Remove's answer; `ids` gives
/// its buttons ids.
export function RemoveAsk({ machine: m, asking, ids = false, remove, cancel }: { machine: Machine; asking: Asking; ids?: boolean; remove: () => void; cancel: () => void }) {
  const note = removalNote(m);

  return <div className="ask"><span>Remove {m.name} from the mesh? {note} {m.can_host === false ? "To reconnect, pair it again." : "To use it again, add it with a new setup command."}</span>{asking.error && <span className="derr">{asking.error}</span>}<span className="acts"><Button danger id={ids ? "rmYes" : undefined} disabled={asking.busy} onClick={remove}>Remove</Button><Button look="quiet" id={ids ? "rmNo" : undefined} autoFocus onClick={cancel}>Cancel</Button></span></div>;
}

/// What a machine's agents wait for: a tool being set up, or one that failed.
function Adapters({ machine: m, props: p }: { machine: Machine; props: ListProps }) {
  const tried = p.adapterTries.get(m.id);
  if (!m.online) return null;
  return <>
    {(m.adapters ?? []).map((a, i) => { const text = adapterLine(a); return <span key={`${a.agent}-${i}`} className={`dmad${a.failed === null ? "" : " bad"}`}><span title={text}>{text}</span>{a.failed !== null && <Button small disabled={tried?.busy} onClick={e => { e.stopPropagation(); p.retryAdapter(m.id); }}>{tried?.busy ? "Trying again…" : "Try again"}</Button>}</span>; })}
    {tried?.error && <span className="dmad bad"><span>{tried.error}</span></span>}
  </>;
}

/// A machine in Settings on a desktop: its name over its system, its size in columns, then its
/// coding agents and tools.
function MachineRow({ machine: m, props: p }: { machine: Machine; props: ListProps }) {
  const env = m.env, hosts = m.can_host !== false, tag = machineTag(m), clock = clockWarning(m.id, env?.os ?? null);
  const behind = m.id !== p.mac && nodeBehind(m.version, p.newest);
  const system = m.companion ? "Companion · Observer" : !hosts ? "Phone · Controller" : env ? specLine({ ...env, cpus: 0, memory_mb: 0 }) : "No report yet";
  const agents = env && hosts ? coders(env.tools) : [], tools = env && hosts ? toolChips(env.tools) : { shown: [], more: [] };
  const open = () => p.open(m.id);

  return <div className={m.online ? "dmach dmr" : "dmach dmr off"} data-machine={m.id} role="button" tabIndex={0} aria-label={m.name} onClick={open} onKeyDown={onRowKey(open)}>
    <span className="tile"><Icon name={hosts ? "tabMachines" : "phone"} size={15} /></span>
    <span className="who">
      <span className="nm"><b>{m.name}</b><span className={`ddot${m.online ? "" : " off"}`} title={m.online ? "Online" : "Offline"} />
        {tag && <span className="dtag" title="Removed after a day offline">{tag}</span>}{clock && <span className="clockoff" title={clock.title}>{clock.text}</span>}</span>
      <span className="os" title={system}>{[system, !m.online && `seen ${p.age(Date.now() - m.seen_at)} ago`].filter(Boolean).join(" · ")}</span>
    </span>
    <span className="num" title={env ? specLine(env) : undefined}>{env?.cpus || ""}</span>
    <span className="num">{env?.memory_mb ? `${Math.round(env.memory_mb / 1024)} GB` : ""}</span>
    <span className="num" title={behind ? `beep-node ${m.version}; ${p.newest} is out` : nodeVersion(m.version)}>{hosts && m.version}{hosts && behind && <span className="up">update</span>}</span>
    <Icon name="chev" />
    {env && hosts && <span className="has">
      {agents.length ? agents.map(t => { const v = bareVersion(t.name, t.version) ?? "", login = env.logins.find(l => l.tool === t.name); return <span key={t.name} className="ag" title={`${t.name} ${v}${!login ? "" : login.signed_in ? ", signed in" : ", not signed in"}`}><HarnessIcon agent={t.name} className="dmag-ic" />{v}{login && !login.signed_in && <em>not signed in</em>}</span>; }) : <span>No coding agents</span>}
      {!!tools.shown.length && <span className="tools" title={[...tools.shown, ...tools.more].join(", ")}>{tools.shown.join(", ")}{!!tools.more.length && ` +${tools.more.length}`}</span>}
    </span>}
    <Adapters machine={m} props={p} />
  </div>;
}

function MachineCard({ machine: m, columns, props: p }: { machine: Machine; columns: string[]; props: ListProps }) {
  const env = m.env, tag = machineTag(m), clock = clockWarning(m.id, env?.os ?? null);
  const spec = m.companion ? "Companion · Observer" : m.can_host === false ? "Phone · Controller" : env ? specLine(env) : "No report yet";
  const version = nodeVersion(m.version);
  const behind = m.id !== p.mac && nodeBehind(m.version, p.newest);
  const asking = p.asking?.id === m.id ? p.asking : null;
  const agents = env ? coders(env.tools) : [];
  const tools = env ? toolChips(env.tools) : { shown: [], more: [] };
  const open = () => p.open(m.id);
  return <div className="dmach" data-machine={p.hosted ? m.id : undefined} role={p.hosted ? "button" : undefined} tabIndex={p.hosted ? 0 : undefined} aria-label={p.hosted ? m.name : undefined} onClick={p.hosted ? open : undefined} onKeyDown={p.hosted ? onRowKey(open) : undefined}>
    <span className="l1"><span className={`ddot${m.online ? "" : " off"}`} title={m.online ? "Online" : "Offline"} /><b>{m.name}</b>
      {tag && <span className="dtag" title="Removed after a day offline">{tag}</span>}
      {!m.online && <span className="seen">Seen {p.age(Date.now() - m.seen_at)} ago</span>}
      {clock && <span className="clockoff" title={clock.title}>{clock.text}</span>}
      <span className="spec" title={spec}>{spec}</span>
      {m.can_host !== false && <span className="dmnv" title={behind ? `beep-node ${m.version}; ${p.newest} is out` : version}>{version}{behind && <span className="up">update</span>}</span>}
      {!p.hosted && m.id !== p.mac && !asking && <Button danger aria-label={`Remove ${m.name}`} onClick={() => p.askRemove(m.id)}>Remove…</Button>}
    </span>
    {p.hosted && <span className="ch"><Icon name="chev" /></span>}
    {env && m.can_host !== false && <>
      {agents.length ? agents.map(t => { const v = bareVersion(t.name, t.version) ?? "", login = env.logins.find(l => l.tool === t.name); const title = `${t.name} ${v}${!login ? "" : login.signed_in ? ", signed in" : ", not signed in"}`; return <span key={t.name} className="dmag" style={{ gridColumn: columns.indexOf(t.name) + 1 }} title={title}><HarnessIcon agent={t.name} className="dmag-ic" /><span className="v">{v}</span>{login && <span className={login.signed_in ? "in" : "out"} />}</span>; }) : <span className="none">No coding agents</span>}
      {!!tools.shown.length && <span className="l3">{tools.shown.map(n => <span className="dmt-t" key={n}>{n}</span>)}{!!tools.more.length && <span className="dmt-t" title={tools.more.join(", ")}>+{tools.more.length}</span>}</span>}
      <Adapters machine={m} props={p} />
    </>}
    {asking && !p.hosted && <RemoveAsk machine={m} asking={asking} ids remove={p.remove} cancel={p.cancelRemove} />}
  </div>;
}


export function MachineLoading() {
  return <SkeletonRows widths={[78, 56, 68]} />;
}
