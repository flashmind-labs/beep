### Fixed
- A machine that has no checkout of a project no longer shows in its file sync.
- In the browser, a project that was added while it was removed elsewhere now says "Not syncing here", and "Sync here" repairs it. "Sync here" starts after 30 seconds at the latest.
- Adding or creating a project in a folder that holds only Beep's sync mark works.
- "Delete the folder" now works when you take a project off a machine, and the folder does not come back after that machine restarts.

### Changed
- On desktop and in the browser, "delete the folder" deletes only when another online machine has all of the files, and for a Git project the commits that sync carries. If not, the project is taken off, the folder stays, and Beep says why.
- Before the delete, Beep lists what only that machine has (changed, untracked and ignored files, stashes, worktrees, branches, files that sync leaves out). You must then choose "Delete anyway".
- The sheet says what it did not check, and what became of the folder also after you closed it. A long delete is no longer reported as "no answer".
- A Git project with many branches is compared correctly. A partial or shallow clone does not count as a copy. Large files (LFS) are listed as not checked.
- A machine that runs an older Beep cannot say what it has, so its folder stays. Update it first. An older desktop app can no longer delete a folder on an updated machine.
