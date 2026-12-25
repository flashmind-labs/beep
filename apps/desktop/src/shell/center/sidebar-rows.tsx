import { memo, type MouseEvent } from "react";
import { conflictCount } from "../../parts/project/filesync.ts";
import { agentName, runningWhen, sessionRuns, type RunningAgent } from "../../stores/agents/running-state.ts";
import { projectName, type Project } from "../../stores/project/projects-state.ts";
import { useOpensInOtherWindow, type ProjectWindowProps } from "../../stores/project/projectwindow.ts";
import { spoken } from "../../ui/format.ts";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { Spinner, WindowMark } from "../../ui/kit.tsx";

const sameMachines = (a: Project["machines"], b: Project["machines"]) =>
  a === b || (a.length === b.length && a.every((m, i) => m.name === b[i].name && m.folder === b[i].folder));

/// A project in the sidebar, over its conversations: its name opens its page, the plus starts a
/// conversation in it, and its sync conflicts show as a hot count.
export const SidebarProjectRow = memo(function SidebarProjectRow({ project, pinned, conflicts, current, open, start, windowProps }: { project: Project; pinned: boolean; conflicts: number; current: boolean; open(): void; start(): void; windowProps: ProjectWindowProps }) {
  const otherWindow = useOpensInOtherWindow(project.name), name = projectName(project);
  return <div className="cc-si cc-chat" {...windowProps.menu}><button {...windowProps.clicks} type="button" className="open" aria-label={spoken(name, conflicts)} title={[name, ...project.machines.map(machine => `${machine.name}: ${machine.folder}`)].join("\n")} aria-current={current ? "true" : undefined} onClick={open}><span className="tt">{name}</span>{pinned && <Icon name="pin" size={10} />}{otherWindow && <WindowMark />}{!!conflicts && <span className="n hot" title={conflictCount(conflicts)}>{conflicts}</span>}</button><button type="button" className="pa" title="New conversation" aria-label={`New conversation in ${name}`} onClick={start}><Icon name="plus" /></button></div>;
}, (prev, next) => prev.project.name === next.project.name && projectName(prev.project) === projectName(next.project) && prev.pinned === next.pinned
  && prev.conflicts === next.conflicts && prev.current === next.current && sameMachines(prev.project.machines, next.project.machines));

/// A conversation under its project: its agent, its title, and whether it asks, works or since when it
/// rests. A middle click closes one that can be closed.
export const SidebarChatRow = memo(function SidebarChatRow({ chat, current, open, close, menu }: { chat: RunningAgent; current: boolean; open(): void; close: (() => void) | null; menu(event: MouseEvent): void }) {
  const title = chat.title || agentName(chat.agent);
  return <button type="button" className={`cc-si cc-conv ${chat.status}`} title={`${title}\n${chat.machine_name}`} aria-current={current ? "true" : undefined} onClick={open} onAuxClick={event => { if (event.button === 1) close?.(); }} onContextMenu={menu}><HarnessIcon agent={chat.agent} /><span className="tt">{title}</span><ChatState chat={chat} /></button>;
}, (prev, next) => prev.current === next.current && !prev.close === !next.close && prev.chat.id === next.chat.id && prev.chat.title === next.chat.title && prev.chat.agent === next.chat.agent
  && prev.chat.status === next.chat.status && sessionRuns(prev.chat) === sessionRuns(next.chat) && runningWhen(prev.chat) === runningWhen(next.chat));

function ChatState({ chat }: { chat: RunningAgent }) {
  if (chat.status === "asking") return <span className="n asks">Asks you</span>;
  if (sessionRuns(chat)) return <Spinner dot className="n" label={chat.status === "starting" ? "Starting" : "Working"} />;
  return <span className="n">{runningWhen(chat).replace(/ ago$/, "")}</span>;
}
