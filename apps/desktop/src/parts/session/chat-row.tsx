import { memo, type MouseEvent } from "react";
import { go, openFromMain } from "../center/nav.ts";
import { agentName, runningWhen, sessionIdle, sessionRuns, type RunningAgent } from "../../stores/agents/running-state.ts";
import { sessionOffers } from "../../stores/agents/sessionmenu-state.ts";
import { noteRecent } from "../../stores/project/projectrows.ts";
import { HarnessIcon } from "../../ui/icons.tsx";
import { Spinner } from "../../ui/kit.tsx";
import { closeAgentSession } from "./session.tsx";
import { sessionMenu } from "./sessionmenu.ts";

/// An open conversation of `project`, listed in the sidebar and on the project's card. `current` is the one on screen.
export function ProjectChat({ chat, project, current }: { chat: RunningAgent; project: string; current: boolean }) {
  return <ChatRow chat={chat} age={runningWhen(chat).replace(/ ago$/, "")} current={current}
    open={() => { noteRecent(project); openFromMain({ view: "pane", arg: { agent: chat } }, project); }}
    close={sessionIdle(chat) && sessionOffers(chat).close ? () => void closeAgentSession(chat) : null}
    menu={event => void sessionMenu(event.nativeEvent, chat, picked => go("pane", { agent: picked }), true)} />;
}

/// A conversation under its project: its agent, its title, and whether it asks, works or since when it
/// rests. A middle click closes one that can be closed.
const ChatRow = memo(function ChatRow({ chat, age, current, open, close, menu }: { chat: RunningAgent; age: string; current: boolean; open(): void; close: (() => void) | null; menu(event: MouseEvent): void }) {
  const title = chat.title || agentName(chat.agent);
  return <button type="button" className={`cc-si cc-conv ${chat.status}`} title={`${title}\n${chat.machine_name}`} aria-current={current ? "true" : undefined} onClick={open} onAuxClick={event => { if (event.button === 1) close?.(); }} onContextMenu={event => { event.stopPropagation(); menu(event); }}><HarnessIcon agent={chat.agent} /><span className="tt">{title}</span><ChatState chat={chat} age={age} /></button>;
}, (prev, next) => prev.current === next.current && !prev.close === !next.close && prev.chat.id === next.chat.id && prev.chat.title === next.chat.title && prev.chat.agent === next.chat.agent
  && prev.chat.status === next.chat.status && sessionRuns(prev.chat) === sessionRuns(next.chat) && prev.age === next.age);

function ChatState({ chat, age }: { chat: RunningAgent; age: string }) {
  if (chat.status === "asking") return <span className="n asks">Asks you</span>;
  if (sessionRuns(chat)) return <Spinner dot className="n" label={chat.status === "starting" ? "Starting" : "Working"} />;
  return <span className="n">{age}</span>;
}
