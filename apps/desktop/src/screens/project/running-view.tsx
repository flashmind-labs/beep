import { HarnessIcon } from "../../ui/icons.tsx";
import { EmptyPanel, LineRow, SectionHead } from "../../ui/kit.tsx";
import { RunningStatus } from "./split-view.tsx";
import { byRecent, runningKey, type RunningAgent } from "../../stores/agents/running-state.ts";
import { runningLineAt } from "../../stores/agents/place.ts";
import { moveLabel } from "../../stores/agents/move-store.ts";
import { sessionMenu } from "../../parts/session/sessionmenu.ts";
import { state } from "../../stores/center/state.ts";
import { go } from "../../parts/center/nav.ts";
import { sessionDrag } from "../../parts/session/drop-overlay.tsx";
import { RoutineMark } from "../../parts/session/routine-mark.tsx";

export function ProjectRunning({ running }: { running: RunningAgent[] }) {
  return <><SectionHead title="Agents" count={running.length} />{running.length ? <div className="cc-panel">{byRecent(running).map(row => {
    const { title, sub } = runningLineAt(row, state.home?.projects || []);
    const moving = moveLabel(row);
    const open = () => go("pane", { agent: row });
    return <LineRow key={runningKey(row)} dataKey={runningKey(row)} lead={<HarnessIcon agent={row.agent} />} title={title} mark={<RoutineMark machine={row.machine_id} session={row.id}/>} sub={sub} right={<RunningStatus row={row} />} rowTitle={moving?.why || undefined} events={sessionDrag(row)} onOpen={open} onContext={event => void sessionMenu(event, row, selected => go("pane", { agent: selected }), true)} />;
  })}</div> : <EmptyPanel text="No agent is working in this project right now." />}</>;
}
