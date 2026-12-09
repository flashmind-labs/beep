// The project's manager on top of its composer: that it runs, what it says, and its agents.
import type { AgentSession } from "../../stores/agents/agents-state.ts";
import { runningKey, sessionRuns } from "../../stores/agents/running-state.ts";
import { go } from "../center/nav.ts";
import { Button, workLine } from "../../ui/kit.tsx";
import { plural } from "../../ui/format.ts";

/// A slim bar while the project's manager runs: its dot, its agents' count, its current line, a
/// chip for each agent and Open chat.
export function ManagerBar({ manager, agents }: { manager: AgentSession; agents: readonly AgentSession[] }) {
  const line = workLine(manager);

  return <div className="pm-bar">
    <div className="pm-head"><span className="ddot" /><b>Manager</b><span>{plural(agents.length, "agent", "agents")}</span><span className="sp" /><Button look="quiet" small onClick={() => go("pane", { agent: manager })}>Open chat</Button></div>
    {!!line && <div className="pm-line">{line}</div>}
    {!!agents.length && <div className="pm-kids">{agents.map(agent => <AgentChip key={runningKey(agent)} agent={agent} />)}</div>}
  </div>;
}

function AgentChip({ agent }: { agent: AgentSession }) {
  const dot = agent.status === "asking" ? "warn" : sessionRuns(agent) ? "" : "ok";

  return <button type="button" className="pm-kid" title={agent.title ?? undefined} onClick={() => go("pane", { agent })}><span className={`ddot ${dot}`.trim()} />{agent.title || agent.agent}</button>;
}
