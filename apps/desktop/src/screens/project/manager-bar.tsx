// The project's manager on top of its composer: that it runs, what it says, and its agents.
import { useSyncExternalStore } from "react";
import { type AgentSession } from "../../stores/agents/agents-state.ts";
import { managerAgents, projectManager } from "../../stores/agents/assistant-state.ts";
import { runningKey, sessionRuns } from "../../stores/agents/running-state.ts";
import { sessions, sessionsRead } from "../../stores/agents/sessions.ts";
import { go } from "../../parts/center/nav.ts";
import { Button } from "../../ui/kit.tsx";
import { plural } from "../../ui/format.ts";
import { workLine } from "./split-view.tsx";

const follow = (change: () => void) => {
  sessionsRead.add(change);
  return () => { sessionsRead.delete(change); };
};

/// A slim bar while the project's manager runs: its dot, its agents' count, its current line, a
/// chip for each agent and Open chat. Nothing without a manager.
export function ManagerBar({ places }: { places: readonly { machine: string; cwd: string }[] }) {
  const rows = useSyncExternalStore(follow, () => sessions);
  const manager = projectManager(rows, places);
  if (!manager) return null;

  const agents = managerAgents(rows, manager).filter(row => row.status !== "ended");
  const open = () => go("pane", { agent: manager });
  const line = workLine({ ...manager, kind: "agent" });

  return <div className="pm-bar">
    <div className="pm-head"><span className="ddot" /><b>Manager</b><span>{plural(agents.length, "agent", "agents")}</span><span className="sp" /><Button look="quiet" small onClick={open}>Open chat</Button></div>
    {!!line && <div className="pm-line">{line}</div>}
    {!!agents.length && <div className="pm-kids">{agents.map(agent => <AgentChip key={runningKey(agent)} agent={agent} />)}</div>}
  </div>;
}

function AgentChip({ agent }: { agent: AgentSession }) {
  const dot = agent.status === "asking" ? "warn" : sessionRuns(agent) ? "" : "ok";

  return <button type="button" className="pm-kid" title={agent.title ?? undefined} onClick={() => go("pane", { agent })}><span className={`ddot ${dot}`.trim()} />{agent.title || agent.agent}</button>;
}
