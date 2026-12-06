import { useEffect, useRef } from "react";
import { Button, EmptyPanel, LineRow } from "../../ui/kit.tsx";
import { HarnessIcon } from "../../ui/icons.tsx";
import { go } from "../center/nav.ts";
import { nextLabel, type RoutineRow } from "../../stores/agentpane/routines-state.ts";
import type { SessionRow } from "../../stores/project/projects-state.ts";
import { useRoutineCancel, useRoutineList, useRoutines } from "./routines.ts";

/// One line per routine above the field: "every 5h · check logs and CI · next 14:00", with Cancel.
export function RoutinesLine({ machine, session }: { machine: string; session: string }) {
  const { list, cancelling, cancel, error } = useRoutines(machine, session);

  return <>{list.map(routine => <div className="ag-tasks ag-routines" key={routine.id}>
    <span title={routine.prompt}>{`${routine.schedule}${routine.subagent ? " · subagent" : ""} · ${routine.prompt} · next ${nextLabel(routine.next)}`}</span>
    <Button look="plain" small disabled={cancelling.has(routine.id)} onClick={() => cancel(routine.id)}>Cancel</Button>
  </div>)}{error && <div className="ag-tasks ag-routines" role="alert"><span>{error}</span></div>}</>;
}

/// Draws nothing; runs `changed` when a node pushes its routines, for pages that count them outside a view.
export function RoutinesFollow({ changed }: { changed(): void }) {
  const list = useRoutineList();
  const seen = useRef(list);
  useEffect(() => {
    if (seen.current === list) return;
    seen.current = list;
    changed();
  }, [list, changed]);

  return null;
}

/// The chat a routine belongs to, or a stand-in that opens it by its id.
function chatOf({ chat, machine_id, machine_name, routine }: RoutineRow): SessionRow {
  return chat ?? {
    machine_id, machine_name, id: routine.session, agent: routine.agent, title: null, cwd: routine.cwd, status: "ended", doing: null,
    started_at: 0, last_activity: 0, external: false, question: null, assistant: false, persona: null,
  };
}

/// One line per routine: its chat, when it runs and its prompt, with Cancel on hover.
export function RoutinesList({ rows }: { rows: readonly RoutineRow[] }) {
  const { cancelling, cancel, error } = useRoutineCancel();

  return <>{rows.map(row => {
    const { routine } = row, chat = chatOf(row);

    return <LineRow key={`${row.machine_id}:${routine.id}`}
      lead={<HarnessIcon agent={routine.agent || chat.agent} />}
      title={row.chat?.title || "Untitled chat"}
      sub={<>{`${routine.schedule}${routine.subagent ? " · subagent" : ""} · ${row.machine_name} · next ${nextLabel(routine.next)}`}<span className="cc-rp" title={routine.prompt}>{routine.prompt}</span></>}
      right={<Button look="quiet" small disabled={cancelling.has(routine.id)} onClick={event => { event.stopPropagation(); cancel(row.machine_id, routine.session, routine.id); }}>Cancel</Button>}
      onOpen={() => go("pane", { agent: { kind: "agent", ...chat } })} />;
  })}{error && <EmptyPanel text={error} error />}</>;
}
