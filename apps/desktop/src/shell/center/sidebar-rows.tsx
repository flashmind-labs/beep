import { memo } from "react";
import { conflictCount } from "../../parts/project/filesync.ts";
import { projectName, type Project } from "../../stores/project/projects-state.ts";
import type { SidebarProject } from "../../stores/center/sidebar-state.ts";
import { useOpensInOtherWindow, type ProjectWindowProps } from "../../stores/project/projectwindow.ts";
import { plural, spoken } from "../../ui/format.ts";
import { Icon } from "../../ui/icons.tsx";
import { Spinner, WindowMark } from "../../ui/kit.tsx";

const sameMachines = (a: Project["machines"], b: Project["machines"]) =>
  a === b || (a.length === b.length && a.every((m, i) => m.name === b[i].name && m.folder === b[i].folder));

/// A project in the sidebar: its name opens its page and the plus starts a conversation in it. At its
/// end, the first there is of: its sync conflicts, the conversations that ask the user, one at work, or how many are open.
export const SidebarProjectRow = memo(function SidebarProjectRow({ row, conflicts, current, open, start, windowProps }: { row: SidebarProject; conflicts: number; current: boolean; open(): void; start(): void; windowProps: ProjectWindowProps }) {
  const { project } = row, otherWindow = useOpensInOtherWindow(project.name), name = projectName(project), cut = name.lastIndexOf("/") + 1;
  const count = row.open ? plural(row.open, "conversation", "conversations") : null, asks = row.asks ? `${row.asks} ${row.asks === 1 ? "asks" : "ask"} you` : null;
  const state = conflicts ? <span className="n hot" title={conflictCount(conflicts)}>{conflicts}</span>
    : asks ? <span className="n asks">{asks}</span>
    : row.working ? <Spinner dot className="n" label="Working" />
    : row.open > 0 && <span className="n">{row.open}</span>;

  return <div className="cc-si cc-chat" {...windowProps.menu}><button {...windowProps.clicks} type="button" className="open" aria-label={spoken(name, conflicts, count, asks)} title={[name, ...(count ? [count] : []), ...project.machines.map(machine => `${machine.name}: ${machine.folder}`)].join("\n")} aria-current={current ? "true" : undefined} onClick={open}><span className="tt">{cut > 0 && <span className="org">{name.slice(0, cut)}</span>}{name.slice(cut)}</span>{otherWindow && <WindowMark />}{state}</button><button type="button" className="pa" title="New conversation" aria-label={`New conversation in ${name}`} onClick={start}><Icon name="plus" /></button></div>;
}, (prev, next) => prev.row.project.name === next.row.project.name && projectName(prev.row.project) === projectName(next.row.project) && prev.row.open === next.row.open && prev.row.asks === next.row.asks && prev.row.working === next.row.working
  && prev.conflicts === next.conflicts && prev.current === next.current && sameMachines(prev.row.project.machines, next.row.project.machines));
