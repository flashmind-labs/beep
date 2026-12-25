import { memo } from "react";
import { conflictCount } from "../../parts/project/filesync.ts";
import { projectName, type Project } from "../../stores/project/projects-state.ts";
import { useOpensInOtherWindow, type ProjectWindowProps } from "../../stores/project/projectwindow.ts";
import { plural, spoken } from "../../ui/format.ts";
import { Icon } from "../../ui/icons.tsx";
import { WindowMark } from "../../ui/kit.tsx";

const sameMachines = (a: Project["machines"], b: Project["machines"]) =>
  a === b || (a.length === b.length && a.every((m, i) => m.name === b[i].name && m.folder === b[i].folder));

/// A project in the sidebar, over its conversations: its name opens its page and the plus starts a
/// conversation in it. `chats` is how many it has when not all are listed; sync conflicts show as a hot count instead.
export const SidebarProjectRow = memo(function SidebarProjectRow({ project, chats, conflicts, current, open, start, windowProps }: { project: Project; chats: number; conflicts: number; current: boolean; open(): void; start(): void; windowProps: ProjectWindowProps }) {
  const otherWindow = useOpensInOtherWindow(project.name), name = projectName(project), cut = name.lastIndexOf("/") + 1;
  return <div className="cc-si cc-chat" {...windowProps.menu}><button {...windowProps.clicks} type="button" className="open" aria-label={spoken(name, conflicts)} title={[name, ...project.machines.map(machine => `${machine.name}: ${machine.folder}`)].join("\n")} aria-current={current ? "true" : undefined} onClick={open}><span className="tt">{cut > 0 && <span className="org">{name.slice(0, cut)}</span>}{name.slice(cut)}</span>{otherWindow && <WindowMark />}{!!conflicts && <span className="n hot" title={conflictCount(conflicts)}>{conflicts}</span>}{!conflicts && !!chats && <span className="n" title={plural(chats, "conversation", "conversations")}>{chats}</span>}</button><button type="button" className="pa" title="New conversation" aria-label={`New conversation in ${name}`} onClick={start}><Icon name="plus" /></button></div>;
}, (prev, next) => prev.project.name === next.project.name && projectName(prev.project) === projectName(next.project) && prev.chats === next.chats
  && prev.conflicts === next.conflicts && prev.current === next.current && sameMachines(prev.project.machines, next.project.machines));
