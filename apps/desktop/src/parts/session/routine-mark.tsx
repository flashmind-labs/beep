import { Icon } from "../../ui/icons.tsx";
import { useHasRoutine } from "./routines.ts";

/// A muted loop beside the title of a chat that runs on a schedule.
export function RoutineMark({ machine, session }: { machine: string; session: string }) {
  return useHasRoutine(machine, session)
    ? <span className="cc-rmark" title="Runs on a schedule"><Icon name="loop" size={11} /></span>
    : null;
}
