import { useLayoutEffect, useRef } from "react";
import { Button, NO_AUTO } from "../../ui/kit.tsx";

/// What a filled-in task adds to the composer: the branch an issue starts on, null for
/// other tasks, and Clear, which takes the task off.
export function ComposerTask({ branch, rename, clear }: { branch: string | null; rename(value: string): void; clear(): void }) {
  const field = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    if (field.current && branch !== null && document.activeElement !== field.current && field.current.value !== branch) field.current.value = branch;
  });

  return <>
    {branch !== null && <input ref={field} className="branch" type="text" {...NO_AUTO} aria-label="Branch name" title="The new branch, in a new worktree" defaultValue={branch} onChange={event => rename(event.currentTarget.value)}/>}
    <Button look="quiet" small title="Back to a plain start" onClick={clear}>Clear</Button>
  </>;
}
