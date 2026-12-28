// A project's board: its sessions by lane, with the sync conflicts and
// questions that wait on the user.
import { projectWindowProps } from "../../parts/project/projectops.ts";
import { byRecent, runningKey, runningLine, type RunningAgent } from "../../stores/agents/running-state.ts";
import { managerAgents, isAssistant, projectManager } from "../../stores/agents/assistant-state.ts";
import { sessions } from "../../stores/agents/sessions.ts";
import { runningLineAt } from "../../stores/agents/place.ts";
import { sessionMenu } from "../../parts/session/sessionmenu.ts";
import type { BoardCard } from "../center/lanes-view.tsx";
import { endedToday, laneOf, withoutProject } from "../../stores/center/lanes-state.ts";
import { state } from "../../stores/center/state.ts";
import { go } from "../../parts/center/nav.ts";
import { formatAgo } from "../../ui/format.ts";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { conflictList, conflictSub } from "../../parts/project/filesync.ts";
import type { SessionRow } from "../../stores/project/projects-state.ts";
import { fsync } from "../../parts/project/sections.ts";
import { runningDoing, RunningStatus } from "./split-view.tsx";
import { teamBoard, threadOpener } from "./team-view.tsx";
import { RoutineMark } from "../../parts/session/routine-mark.tsx";

/// The cards on project `project`'s board, its team's with them; none leaves the page to the bar.
export function projectCards({ project, url, places, running, past, openTile }: {
  project: string; url: string | null; places: readonly { machine: string; cwd: string }[]; running: readonly RunningAgent[]; past: readonly SessionRow[]; openTile(key: string): void;
}) {
  const projects = state.home?.projects || [];
  const cards: BoardCard[] = [];
  // The manager is the bar's, not a card; its agents carry its tag.
  const manager = projectManager(sessions, places);
  const managed = new Set(manager ? managerAgents(sessions, manager).map(runningKey) : []);
  const managers = new Set(sessions.filter(isAssistant).map(runningKey));

  for (const row of byRecent(running)) {
    if (managers.has(runningKey(row))) continue;
    const lane = laneOf(row.status), open = () => go("pane", { agent: row }), line = runningLineAt(row, projects);
    cards.push({ key: runningKey(row), lane, project, color: null, session: true, chat: row, mark: <><RoutineMark machine={row.machine_id} session={row.id}/>{managed.has(runningKey(row)) && <span className="pm-tag">manager</span>}</>, lead: <HarnessIcon agent={row.agent}/>, title: line.title, sub: withoutProject(line.sub, project),
      foot: <RunningStatus row={row} doing/>, end: <RunningStatus row={row} compact/>, doing: runningDoing(row),
      action: lane === "needs" ? { kind: "run", label: "Answer", primary: true, run: open } : null, dim: false, theirs: false, hint: null, open,
      menu: event => { void sessionMenu(event, row, session => go("pane", { agent: session }), true); } });
  }

  const detail = fsync.detail(project);

  for (const conflict of conflictList(detail)) {
    cards.push({ windowProps: projectWindowProps(project), key: `sync:${conflict.path}`, lane: "needs", project, color: null, session: false, lead: <span style={{ display: "contents" }}><Icon name="sync"/></span>, title: conflict.path,
      sub: conflictSub(null, conflict, detail?.machines ?? []), foot: null, action: { kind: "run", label: "Resolve", primary: false, windowProps: projectWindowProps(project), run: () => openTile("machines") }, dim: false, theirs: false, hint: conflict.path, open: () => openTile("machines"), menu: null });
  }

  for (const session of endedToday(past, Date.now()).filter(row => !managers.has(runningKey(row)))) {
    cards.push({ key: runningKey(session), lane: "done", project, color: null, session: true, chat: session, mark: <RoutineMark machine={session.machine_id} session={session.id}/>, lead: <HarnessIcon agent={session.agent}/>, ...runningLine(session, projects),
      foot: formatAgo(session.last_activity, "since"), action: null, dim: false, theirs: false, hint: null, open: () => go("pane", { agent: { kind: "agent", ...session } }), menu: null });
  }

  return teamBoard(project, cards, threadOpener(project, url, openTile));
}
