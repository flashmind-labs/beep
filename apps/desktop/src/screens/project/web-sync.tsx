// Whether a project is on this device, on the web version: Sync here, or why it waits.
import { useEffect, useSyncExternalStore, type MouseEvent, type ReactNode } from "react";
import { useStore } from "zustand";
import { ensureMac, MACHINES, machinesChanged } from "../../stores/machines/machine-store.ts";
import { followWebProjects, syncHere, webProjects, type WebWaiting } from "../../stores/project/web-projects-state.ts";
import { Button, Spinner } from "../../ui/kit.tsx";
import { useBuildCapabilities } from "../../ui/tauri.ts";
import { pickHere } from "../addproject/folderbrowser.tsx";

async function chooseFolder(project: string) {
  try {
    const folder = await pickHere(`Folder for ${project}`, null);
    if (folder !== null) await syncHere(project, folder);
  } catch (error) { console.warn("choosing a folder:", error); }
}

/// A card opens its project on a click or a key: these do their own thing only.
const alone = (action: () => void) => (event: MouseEvent) => {
  event.stopPropagation();
  action();
};

const NOTES: Record<WebWaiting["state"], (detail: string) => string> = {
  needs_folder: () => "",
  low_space: () => "Paused: less than 5 GB free",
  sync_off: detail => `Sync is off on ${detail}`,
  failed: detail => detail,
  no_device: () => "Waits for a device that has it",
  not_syncing: () => "Not syncing here",
};

const followMac = (changed: () => void) => {
  machinesChanged.add(changed);
  return () => { machinesChanged.delete(changed); };
};

/// `places` are the machines with a checkout, their ids parted by spaces; null for a folder
/// agents run in, which is no project to sync.
export function WebSync({ project, places }: { project: string; places: string | null }) {
  const capable = useBuildCapabilities(c => c.auto_projects);

  return capable && places !== null ? <WebSyncHere project={project} places={places} /> : null;
}

/// This device's id can come after the card drew.
function WebSyncHere({ project, places }: { project: string; places: string }) {
  const me = useSyncExternalStore(followMac, () => MACHINES.mac?.id ?? null);
  useEffect(() => { ensureMac().catch(error => { console.warn("reading this device:", error); }); }, []);

  return me === null ? null : <WebSyncState project={project} here={places.split(" ").includes(me)} />;
}

function WebSyncState({ project, here }: { project: string; here: boolean }) {
  const adding = useStore(webProjects, s => s.projects?.adding === project);
  const why = useStore(webProjects, s => s.projects?.waiting.get(project));
  const failure = useStore(webProjects, s => s.failures.get(project));
  const known = useStore(webProjects, s => s.projects !== null);
  useEffect(() => { void followWebProjects(); }, []);

  if (!known) return null;

  let content: ReactNode = null;
  const note = failure ?? (why ? NOTES[why.state](why.detail) : "");

  if (adding) content = <><Spinner dot /> <span>Adding…</span></>;
  else if (here && why?.state === "not_syncing") content = <>
    <span className="note">{note}</span>
    <Button small onClick={alone(() => void syncHere(project, null))}>Sync here</Button>
  </>;
  else if (here) content = why?.state === "no_device" || why?.state === "failed" ? <span className="note">{note}</span> : null;
  else content = <>
    {note && <span className="note" title={note}>{note}</span>}
    {why?.state === "needs_folder" ? <Button small onClick={alone(() => void chooseFolder(project))}>Choose a folder</Button>
      : why?.state !== "sync_off" && <Button small onClick={alone(() => void syncHere(project, null))}>Sync here</Button>}
  </>;

  return content && <div className="pj-web" onKeyDown={event => event.stopPropagation()}>{content}</div>;
}
