import { useEffect } from "react";
import { useStore } from "zustand";
import { ensureStash, stash, stashAnchor, toggleStash } from "./stash.tsx";

export function StashIndicator({ project }: { project: string | null }) {
  const count = useStore(stash, state => project ? state.entries.get(project)?.length ?? 0 : 0);
  const open = useStore(stash, state => project !== null && state.open === project);
  useEffect(() => { if (project) ensureStash(project); }, [project]);
  if (!project) return null;

  return <span className="prompt-stash-slot" data-stash-project={project}>{count > 0 && <button ref={stashAnchor(project)} className="prompt-stash-count" data-stash-open={project} aria-haspopup="dialog" aria-expanded={open} onClick={e => { e.preventDefault(); toggleStash(project); }}>Stash {count}</button>}</span>;
}

/// The stash under a start composer; `away` while a menu above it is open.
export function StashBar({ project, away = false }: { project: string | null; away?: boolean }) {
  return <div className={`agkeys${away ? " away" : ""}`}><StashIndicator project={project} /></div>;
}
