import { useState, type ReactNode } from "react";
import { Segmented } from "../../ui/aria-kit.tsx";
import { Button, CopyButton, NO_AUTO, SheetHead, Spinner } from "../../ui/kit.tsx";
import { HOME_SEARCH, INSTALL, INSTALL_COMPANION, INSTALL_COMPANION_WINDOWS, INSTALL_WINDOWS, KINDS, describeMachine, macOption, timeLeft, withSearch, type AddState, type MacSeen, type TicketKind } from "../../stores/machines/addmachine-state.ts";
import type { SetupMachine } from "../../stores/machines/setup-state.ts";
import { AddMachineSetup } from "./setup-view.tsx";

interface AddMachineBodyProps {
  state: AddState; kind: TicketKind; mac: MacSeen | null; macAsked: boolean; now: number;
  machines?: readonly SetupMachine[];
  selectKind: (kind: TicketKind) => void; useThisMac: () => void; start: () => void; close: () => void;
}

export function AddMachineBody(p: AddMachineBodyProps) {
  const [search, setSearch] = useState(HOME_SEARCH);
  const option = p.state.step === "linked" || p.state.step === "paired" ? null : macOption(p.mac, p.macAsked);
  const done = p.state.step === "linked" || p.state.step === "paired" || p.state.step === "expired";
  return <>
    <SheetHead title="Add a machine" />
    {option && <div className="am-mac"><div className="am-label">This computer</div>{option.button ? <div className="am-line"><div className="am-mac-text">{option.text}</div><Button look="primary" onClick={p.useThisMac}>{option.button}</Button></div> : option.busy ? <div className="am-wait"><Spinner />{option.text}</div> : <div className={`am-msg${option.bad ? " bad" : ""}`}>{option.done && <><span className="ddot" /> </>}{option.text}</div>}</div>}
    {!done && <div className="am-kinds">
      <Segmented label="Kind of machine" options={KINDS.map(k => ({ id: k.kind, label: k.title }))} value={p.kind} onChange={p.selectKind} />
      <div className="am-os">{KINDS.find(k => k.kind === p.kind)?.sub}</div>
    </div>}
    <Body {...p} search={search} setSearch={setSearch} />
  </>;
}

function Body(p: AddMachineBodyProps & { search: string; setSearch: (text: string) => void }) {
  const { state, kind } = p;
  switch (state.step) {
    case "loading": return <div className="am-wait"><Spinner />Making a ticket</div>;
    case "waiting": {
      const status = <div className="am-status am-wait"><Spinner />Waiting for {kind === "phone" ? "the phone" : kind === "companion" ? "the companion" : kind === "desktop" ? "the other computer" : "the machine"} · <span className="left">{timeLeft(state.expiresAt, p.now)} left</span><span className="end"><Button look="quiet" onClick={p.close}>Cancel</Button></span></div>;
      if (kind === "phone" && state.qrSvg) return <><div className="am-phone-qr" aria-label="Phone pairing QR code" dangerouslySetInnerHTML={{ __html: state.qrSvg }} /><div className="am-os">In Beep on your phone, open Linked devices, tap Link workspace, then scan this code.</div><details className="am-phone-manual"><summary>Copy ticket instead</summary><CodeLine text={state.command} /></details>{status}</>;
      if (kind === "phone") return <><Step title="Paste this ticket in Beep on your phone, under Devices"><CodeLine text={state.command} /></Step>{status}</>;
      if (kind === "desktop") return <><Step n={1} title="Copy this ticket"><CodeLine text={state.command} /></Step><Step n={2} title="On the other computer, open Settings, Machines"><div className="am-os">Select Link another desktop, or Link your desktop in a browser. Then paste the ticket.</div></Step>{status}</>;
      if (kind === "companion") return <><Install n={1} title="Install beep-companion" unix={INSTALL_COMPANION} windows={INSTALL_COMPANION_WINDOWS} /><Step n={2} title="Run this where your companion runs"><CodeLine text={state.command} /></Step><div className="am-os">It cannot add or remove machines, edit settings or credentials, or approve prompts. Remove it anytime under Machines.</div>{status}</>;
      return <><Install n={1} title="Install beep-node on the machine" unix={INSTALL} windows={INSTALL_WINDOWS} /><Step n={2} title="Run this on it"><CodeLine text={withSearch(state.command, p.search)} /><label className="am-search">Look for projects in<input className="am-code" {...NO_AUTO} value={p.search} onChange={e => p.setSearch(e.currentTarget.value)} /></label></Step>{status}</>;
    }
    case "paired": return kind === "companion"
      ? <><div className="am-done"><span className="ddot" /><b>Companion paired</b></div><div className="am-sub">Your companion can start agents and run tools on your online nodes, without mesh-admin rights or hosting projects.</div><Button look="primary" onClick={p.close}>Done</Button></>
      : <><div className="am-done"><span className="ddot" /><b>Phone paired</b></div><div className="am-sub">Observe projects and agents from your phone. Phones do not host projects or run code, and stay out of Machines.</div><Button look="primary" onClick={p.close}>Done</Button></>;
    case "linked": {
      const machines = p.machines ?? [];
      const live = machines.find(m => m.id === state.machine.id);
      const machine: SetupMachine = live ?? {
        id: state.machine.id,
        name: state.machine.name,
        online: true,
        can_host: kind !== "phone" && kind !== "companion",
        env: state.machine.env ? { os: state.machine.env.os, tools: state.machine.env.tools, logins: [] } : null,
      };
      const what = describeMachine(machine);
      return <>
        <div className="am-done"><span className="ddot" /><b>{machine.name} joined</b></div>
        {what && <div className="am-sub">{what}.</div>}
        {kind === "node" || kind === "container"
          ? <AddMachineSetup machine={machine} machines={machines} close={p.close} />
          : <><div className="am-sub">It shows under Machines and can run agents now.</div><Button look="primary" onClick={p.close}>Done</Button></>}
      </>;
    }
    case "expired": return <><div className="am-msg">{kind === "phone" ? "This code expired. Phone codes work once and last 5 minutes." : kind === "companion" ? "This ticket expired. Companion tickets work once and last 5 minutes." : "This ticket expired. A ticket works once and lasts an hour."}</div><Button look="primary" onClick={p.start}>New ticket</Button></>;
    case "error": return <><div className="am-msg bad">{state.message || "Could not make a ticket."}</div><div className="am-line"><Button look="primary" onClick={p.start}>Try again</Button><Button look="quiet" onClick={p.close}>Close</Button></div></>;
  }
}

function Step({ n, title, end, children }: { n?: number; title: string; end?: ReactNode; children: ReactNode }) {
  return <div className="am-step"><div className="am-step-head">{n && <span className="n">{n}</span>}<b>{title}</b>{end}</div>{children}</div>;
}

type System = "unix" | "windows";
const SYSTEMS: readonly { id: System; label: string }[] = [{ id: "unix", label: "macOS, Linux" }, { id: "windows", label: "Windows" }];

/// The command that installs a program, for the system the machine runs.
function Install({ n, title, unix, windows }: { n: number; title: string; unix: string; windows: string }) {
  const [system, setSystem] = useState<System>("unix");
  return <Step n={n} title={title} end={<Segmented label="System" options={SYSTEMS} value={system} onChange={id => setSystem(id)} />}>
    <CodeLine text={system === "unix" ? unix : windows} />
    {system === "windows" && <div className="am-os">In PowerShell</div>}
  </Step>;
}

function CodeLine({ text }: { text: string }) {
  return <div className="am-copy"><code>{text}</code><CopyButton text={text} look="quiet" icon /></div>;
}
