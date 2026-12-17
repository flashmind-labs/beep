### Performance

- Desktop: Folded file panes defer folder watches until shown, and leaving a session or opening one outside a Git repository drops background folder watches. Editing project files also skips Git worktree checks when Git metadata has not changed.
