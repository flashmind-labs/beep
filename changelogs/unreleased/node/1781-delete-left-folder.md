### Fixed
- A project that did not run when it was removed now syncs again when you add it again.
- A project whose name is written in two ways (accounts from the old server) keeps its sync.
- When you take a project off this machine with "delete the folder", the folder is now deleted and does not come back after a restart.
- A project removed from this machine does not start to sync again from an old change of another device.
- A first Git copy that was interrupted now continues, and it never writes over a repository that is already complete.

### Changed
- "Delete the folder" deletes only when another online machine surely has all of its files. An older desktop app can no longer delete a folder on an updated machine: update the app.
