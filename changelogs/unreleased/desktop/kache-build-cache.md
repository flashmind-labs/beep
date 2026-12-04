### Performance
- Agent Rust builds on this computer use kache, which reuses compiled crates across worktrees, instead of sccache. Beep sets it as Cargo's wrapper in your Cargo config unless you already chose one, and uses a kache you installed yourself.
