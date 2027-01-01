import { useRef, type ReactNode } from "react";
import { plural } from "../../ui/format.ts";
import { machineDisk, machineDot, type MachineCard, type MacRow } from "../../parts/machines/machine-state.ts";
import { Button, markFade, useEdgeFade, useMobileLayout } from "../../ui/kit.tsx";
import { HazeArt, SceneFloor } from "../../ui/painted-art.tsx";
import { Icon } from "../../ui/icons.tsx";
import { useBuildCapabilities } from "../../ui/tauri.ts";

export type HomeTab = "overview" | "projects" | "prs" | "issues" | "machines";

interface HomeShellProps {
  machines: MachineCard[] | null;
  mac: MacRow | null;
  jump(id: string): void;
  menu(machine: MachineCard, event: MouseEvent): void;
  useMac(): void;
  error: string | null;
  unavailable: boolean;
  offline: string[];
  /// Machines whose disk is almost full.
  lowDisk: { id: string; text: string }[];
  /// Links this server to the user's desktop, while nothing is linked to it.
  link: (() => void) | null;
  content: ReactNode;
  tabs: { key: HomeTab; label: string; count: number | null }[];
  selected: HomeTab;
  open(tab: HomeTab): void;
  /// What sits at the end of the tabs row: the open tab's own switch.
  tools: ReactNode;
}

/// The machines, in one line that fades where it hides more.
function MachineStrip({ content, children }: { content: unknown; children: ReactNode }) {
  const strip = useRef<HTMLDivElement>(null);
  useEdgeFade(strip, content);
  return <div ref={strip} className="cc-mstrip" onScroll={event => markFade(event.currentTarget)}>{children}</div>;
}

export function HomeShell({ machines, mac, jump, menu, useMac, error, unavailable, offline, lowDisk, link, content, tabs, selected, open, tools }: HomeShellProps) {
  const capabilities = useBuildCapabilities();
  const mobile = useMobileLayout();
  const strip = machines && <MachineStrip content={machines}>{machines.map(machine => {
      const disk = machineDisk(machine).text;
      const now = machine.online ? (machine.companion ? "companion" : machine.can_host === false ? "controller" : machine.agents ? plural(machine.agents, "agent", "agents") : "idle") : machine.connecting ? "connecting" : "offline";
      const dot = machineDot(machine);
      return <button key={machine.id} type="button" className={`m${machine.online ? "" : " off"}`} onClick={() => jump(`m-${machine.id}`)} onContextMenu={event => menu(machine, event.nativeEvent)}><span className={dot.className} title={dot.title} /><b>{machine.name}</b><span>{disk === "–" || machine.connecting ? now : `${now} · ${disk}`}</span></button>;
    })}{capabilities.local_host && mac && <div className="m off" title={`${mac.name}: ${mac.title}`}><span className="ddot off" /><b>{mac.name}</b><span className={mac.bad ? "bad" : ""}>{mac.state}</span>{mac.action && <Button look="quiet" small onClick={event => { event.stopPropagation(); useMac(); }}>{mac.action}</Button>}</div>}</MachineStrip>;

  return <>
    <HazeArt />
    <SceneFloor project={null} />
    {/* A phone has the machines over the tabs, a computer in the tabs' row. */}
    {mobile && strip}
    <div className="cc-tabbar">
      <div className="cc-tabs" role="tablist">{tabs.map(tab =>
        <button key={tab.key} type="button" role="tab" aria-selected={tab.key === selected} onClick={() => open(tab.key)}>
          {tab.label}{!!tab.count && <span className="n">{tab.count}</span>}
        </button>)}</div>
      {!mobile && strip}
      {tools}
    </div>
    {error && <div className="cc-note"><span className="ddot bad" /><span className="cc-err">Could not refresh: {error}</span></div>}
    {unavailable ? <div className="cc-note"><span className="ddot off" /><span>Machines and running sessions could not be read.</span></div> : !!offline.length && <div className="cc-note"><span className="ddot bad" /><span><b>{offline.join(", ")} {offline.length === 1 ? "is" : "are"} offline.</b> Their sessions left Running now. They come back when beep-node runs there again.</span></div>}
    {lowDisk.map(disk => <div key={disk.id} className="cc-note"><span className="ddot warn" /><span><b>{disk.text}.</b> Agent sessions fail when the disk is full.</span></div>)}
    {link && <div className="cc-note"><Icon name="laptop" /><span><b>Only this server is linked.</b> Link your desktop to use its machines, projects and keys here.</span><Button look="primary" small onClick={link}>Link your desktop</Button></div>}
    {content}
  </>;
}
