// "Remove from this machine" on a row of a project's "Where it lives": the
// machine stops syncing the project and leaves its list; its folder stays,
// unless the user ticks to delete it there too.
import { invoke } from "../../ui/tauri.ts";
import { confirmSheet, type MenuItem, type TickFound } from "../../ui/menu.tsx";
import { notice } from "../../parts/session/viewer-overlay.tsx";
import { state } from "../../stores/center/state.ts";
import { removeBlock, workingIn } from "../../stores/project/removemachine-state.ts";
import type { RunningAgent } from "../../stores/agents/running-state.ts";
import { plainPath } from "../../parts/project/filesync.ts";
import type { WhereRow } from "../../stores/project/projects-state.ts";

/// Why `m` cannot leave `project` now, or null.
export function blocked(project: string, rows: readonly WhereRow[], m: WhereRow) {
  const running = (state.home?.running || []).filter((r): r is RunningAgent => r.kind === "agent");
  return removeBlock(project, rows, m, m.folder ? workingIn(running, m.id, m.folder) : 0);
}

/// What deleting a folder would do, as the desk answers `project_delete_check`.
export interface FolderCheck {
  /// Why the folder would stay, as one sentence.
  stays: string | null;
  /// What only that machine has, a line each.
  onlyHere: string[];
  /// What the delete is given to delete those too.
  confirm: string | null;
}

/// What no look covers, said wherever one allows a delete.
const UNCHECKED = "Not checked: Git hooks and settings, and commits no branch or tag names.";
const KEEP = "Remove, keep the folder";

/// What the ticked sheet says after looking.
export function found(folder: string, name: string, check: FolderCheck): TickFound {
  if (check.stays !== null) return { note: check.stays, lines: [], action: KEEP, confirm: null, allows: false, after: null };
  const deleted = `${folder} is deleted on ${name} once it stops syncing there.`;
  const allowed = { allows: true, after: UNCHECKED };

  if (check.onlyHere.length === 0) {
    return { ...allowed, note: `${deleted} The other machines keep their copies.`, lines: [], action: null, confirm: null };
  }
  return { ...allowed, note: `${deleted} Only ${name} has these, and they go with it:`, lines: check.onlyHere, action: "Delete anyway", confirm: check.confirm };
}

/// Asks, then takes `project` off `m`, and deletes its folder there when ticked.
export function confirmRemove(project: string, m: WhereRow) {
  const folder = m.folder ? plainPath(m.folder) : "The folder";
  confirmSheet({
    title: `Remove ${project} from ${m.name}?`,
    text: `It stops syncing to ${m.name} and leaves the project's machines.`,
    note: `${folder} on ${m.name} stays on disk as it is.`,
    tick: {
      label: `Also delete the folder on ${m.name}`,
      note: `${folder} is deleted on ${m.name} once it stops syncing there.`,
      check: {
        busy: `Looking at what ${folder} on ${m.name} holds, and at the other machines' copies…`,
        failed: KEEP,
        run: async () => found(folder, m.name, await invoke<FolderCheck>("project_delete_check", { project, machineId: m.id })),
      },
    },
    action: "Remove",
    dismissWhileBusy: true,
    // The folder is deleted only after a look that allowed it was shown.
    run: (ticked, checked) => {
      const deleteFolder = ticked && checked?.allows === true;
      return invoke<string | null>("project_remove_from_machine", {
        project, machineId: m.id, deleteFolder,
        ...(deleteFolder && checked.confirm ? { confirm: checked.confirm } : {}),
      });
    },
    closed: (text, bad) => notice(text, { bad }),
  });
}

/// The row menu's line for it; none when it cannot, as the x says why.
export function removeMenuItems(project: string, rows: readonly WhereRow[], m: WhereRow): MenuItem[] {
  if (m.kind !== "here" || blocked(project, rows, m)) return [];
  return [{ label: "Remove from this machine", warn: true, on: () => confirmRemove(project, m) }];
}
