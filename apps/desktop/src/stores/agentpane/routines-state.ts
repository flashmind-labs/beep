import { clock } from "../../ui/format.ts";
import { isRecord } from "../../ui/plugin-rows.ts";
import { projectOf } from "../agents/running-state.ts";
import type { SessionRow } from "../project/projects-state.ts";

/// A routine of a session, as its node pushes it. `next` is Unix seconds. A node from before
/// the list leaves `agent` and `cwd` empty, and older nodes omit `model` and `harness`.
export interface RoutineView {
  id: string;
  session: string;
  prompt: string;
  schedule: string;
  next: number;
  created_at: number;
  agent: string;
  cwd: string;
  subagent: boolean;
  model: string | null;
  harness: string | null;
}

function isOptionalString(value: unknown): value is string | null | undefined {
  return value === undefined || value === null || typeof value === "string";
}

function isRoutine(value: unknown): value is RoutineView {
  return isRecord(value) && typeof value.id === "string" && typeof value.session === "string" && typeof value.prompt === "string"
    && typeof value.schedule === "string" && typeof value.next === "number" && typeof value.created_at === "number"
    && (value.agent === undefined || typeof value.agent === "string") && (value.cwd === undefined || typeof value.cwd === "string")
    && (value.subagent === undefined || typeof value.subagent === "boolean")
    && isOptionalString(value.model) && isOptionalString(value.harness);
}

/// Reads a `routines.<session>` push: the unit `"Missing"` for no state, else
/// `{ Sessions: { Routines: { routines } } }`. Null for anything else, which keeps the last list.
export function parseRoutines(data: unknown): RoutineView[] | null {
  if (data === "Missing") return [];
  const reply = isRecord(data) && isRecord(data.Sessions) && isRecord(data.Sessions.Routines) ? data.Sessions.Routines : null;
  const listed = reply?.routines;

  if (!Array.isArray(listed) || !listed.every(isRoutine)) return null;

  return listed.map(routine => ({
    ...routine,
    agent: routine.agent ?? "",
    cwd: routine.cwd ?? "",
    subagent: routine.subagent ?? false,
    model: routine.model ?? null,
    harness: routine.harness ?? null,
  }));
}

/// How a subagent routine's target reads inline: empty for in-chat, `" · subagent"`, or
/// `" · subagent (harness / model)"` when either override is set.
export function subagentLabel(routine: Pick<RoutineView, "subagent" | "harness" | "model">): string {
  if (!routine.subagent) return "";
  const target = [routine.harness, routine.model].filter((part): part is string => Boolean(part)).join(" / ");

  return target ? ` · subagent (${target})` : " · subagent";
}

/// One routine of the all-routines list, with the chat it belongs to when it is known.
export interface RoutineRow { machine_id: string; machine_name: string; routine: RoutineView; chat: SessionRow | null; project: string | null }

/// Every machine's routines as rows, the soonest first. A routine's chat is the session on its
/// machine whose id is the routine's session; its project is the one holding the chat's folder.
export function routineRows(
  byMachine: ReadonlyMap<string, readonly RoutineView[]>,
  sessions: readonly SessionRow[],
  machines: ReadonlyMap<string, string>,
  projects: Parameters<typeof projectOf>[1] = [],
): RoutineRow[] {
  const rows: RoutineRow[] = [];

  for (const [machine_id, routines] of byMachine) {
    for (const routine of routines) {
      const chat = sessions.find(s => s.machine_id === machine_id && s.id === routine.session) ?? null;
      const project = projectOf({ machine_id, cwd: chat?.cwd ?? routine.cwd }, projects)?.name ?? null;
      rows.push({ machine_id, machine_name: machines.get(machine_id) ?? chat?.machine_name ?? machine_id, routine, chat, project });
    }
  }

  return rows.sort((a, b) => a.routine.next - b.routine.next);
}

/// Whether `machine` has a routine of `session`.
export function hasRoutine(byMachine: ReadonlyMap<string, readonly RoutineView[]>, machine: string, session: string) {
  return byMachine.get(machine)?.some(routine => routine.session === session) ?? false;
}

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// When a routine runs next: `14:00` today, else `Mon 09:00`.
export function nextLabel(next: number, now = new Date()) {
  const at = new Date(next * 1000);
  const time = clock(at.getTime());

  return at.toDateString() === now.toDateString() ? time : `${DAYS[at.getDay()]} ${time}`;
}
