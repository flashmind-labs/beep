### Performance
- Agent Rust builds use kache, which reuses compiled crates across worktrees, instead of sccache. The node sets it as Cargo's wrapper in your Cargo config unless you already chose one, and uses a kache you installed yourself.
