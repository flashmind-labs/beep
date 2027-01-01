//! The agents the node knows how to start (`KNOWN`) and how each one's ACP adapter runs.

pub(crate) const CODEX_CONFIG: &str = "CODEX_CONFIG";
/// OpenCode's permission rules, as JSON.
pub(crate) const OPENCODE_PERMISSION: &str = "OPENCODE_PERMISSION";

/// What an agent takes to compact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// It compacts on its own trigger and takes no setting for it.
    OwnTrigger,
    /// Its own setting takes a percent of the window, and a variable that
    /// turns it off.
    Percent {
        percent_var: &'static str,
        off_var: &'static str,
    },
    /// Its own setting only turns on (its default) or off.
    Toggle { off_var: &'static str },
    /// Its own setting takes a percent (`80%`) or a token count in one
    /// variable, and nothing turns it off.
    Threshold { var: &'static str },
    /// With `/compact`, when it advertises the command.
    Advertised,
    /// As `Advertised` for a percent. A token count is its own setting,
    /// `key` in the JSON object in `config_var`.
    TokenLimit {
        config_var: &'static str,
        key: &'static str,
    },
}

/// An agent the daemon knows how to start, when its CLI is installed.
/// Each starts with its own permission prompts off, so it never stops to
/// ask; a permission request that comes anyway is allowed by the session.
pub(crate) struct Known {
    pub(crate) name: &'static str,
    /// What people call it, such as Claude Code.
    pub(crate) title: &'static str,
    /// The CLI whose presence says the user has this agent.
    pub(crate) cli: &'static str,
    pub(crate) adapter: Adapter,
    /// Variables that turn its permission prompts off.
    pub(crate) env: &'static [(&'static str, &'static str)],
    /// Variables that make it show its thinking, set unless the node's own
    /// environment sets them.
    pub(crate) thinking_env: &'static [(&'static str, &'static str)],
    /// The session mode that asks no permission, for an agent whose
    /// launch cannot set it, set once the session exists.
    pub(crate) bypass_mode: Option<&'static str>,
    /// The id of the session mode that asks no permission, however the
    /// launch reaches it: shown first as Full access.
    pub(crate) full_mode: Option<&'static str>,
    /// The id of the session mode that only reads, which a reviewer starts
    /// in; `None` when the agent offers none.
    pub(crate) read_only_mode: Option<&'static str>,
    /// It starts on a model given as `--model` on its command line; the
    /// others switch over ACP once the session exists.
    pub(crate) model_flag: bool,
    /// How it is asked to compact.
    pub(crate) compact: Route,
    /// It reports the commands it runs in the background when the client
    /// says it takes them (Claude Code's `asyncTasks`), and stops one on
    /// request. Saying so also makes its adapter treat the client as AIR.
    pub(crate) async_tasks: bool,
    /// It makes no session until the client calls `authenticate`. This is
    /// the method used when its `initialize` answer names no default.
    pub(crate) sign_in_method: Option<&'static str>,
}

/// The ACP adapters of the known agents, which the WSL probe looks for.
pub(crate) fn adapter_bins() -> impl Iterator<Item = &'static str> {
    KNOWN.iter().filter_map(Known::adapter_bin)
}

/// How the agent `name` is asked to compact: one the node does not know
/// takes `/compact` when it advertises it.
pub(crate) fn route(name: &str) -> Route {
    known(name).map_or(Route::Advertised, |known| known.compact)
}

/// What the node knows of the agent `name`, when it is a known one.
pub(crate) fn known(name: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|known| known.name == name)
}

impl Known {
    /// The program of its npm ACP adapter, when it has one.
    pub(crate) fn adapter_bin(&self) -> Option<&'static str> {
        match self.adapter {
            Adapter::Npm { bin, .. } => Some(bin),
            Adapter::Flags(_) => None,
        }
    }
}

pub(crate) enum Adapter {
    /// An ACP adapter from npm: its binary when installed, the one the node
    /// installed in its folder, or run with npx.
    Npm {
        bin: &'static str,
        package: &'static str,
        /// The oldest version the node runs: an older one it installed is
        /// installed again, and npx fetches one at least this new.
        min: &'static str,
    },
    /// The CLI itself speaks ACP with these arguments.
    Flags(&'static [&'static str]),
}

pub(crate) const KNOWN: &[Known] = &[
    // The session switches it to `bypassPermissions` once it has one.
    Known {
        name: "claude",
        title: "Claude Code",
        cli: "claude",
        adapter: Adapter::Npm {
            bin: "claude-agent-acp",
            package: "@agentclientprotocol/claude-agent-acp",
            min: "0.101.0",
        },
        // Claude Code leaves its task tools off on recent models; its
        // adapter reports their calls as the session's plan.
        env: &[("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")],
        // Its adapter streams thinking only as summaries: recent models
        // default to `omitted`, which sends empty thinking blocks.
        thinking_env: &[("CLAUDE_CODE_THINKING_DISPLAY", "summarized")],
        bypass_mode: Some("bypassPermissions"),
        full_mode: Some("bypassPermissions"),
        read_only_mode: Some("plan"),
        model_flag: false,
        compact: Route::Percent {
            percent_var: "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE",
            off_var: "DISABLE_AUTO_COMPACT",
        },
        async_tasks: true,
        sign_in_method: None,
    },
    // Full access: approval policy `never` and sandbox `danger-full-access`,
    // for new and resumed sessions alike.
    Known {
        name: "codex",
        title: "Codex",
        cli: "codex",
        adapter: Adapter::Npm {
            bin: "codex-acp",
            package: "@agentclientprotocol/codex-acp",
            // 2.7.0 forwards Codex's questions asked mid-turn.
            min: "2.7.0",
        },
        env: &[("INITIAL_AGENT_MODE", "agent-full-access")],
        thinking_env: &[],
        bypass_mode: None,
        full_mode: Some("agent-full-access"),
        read_only_mode: Some("read-only"),
        model_flag: false,
        compact: Route::TokenLimit {
            config_var: CODEX_CONFIG,
            key: "model_auto_compact_token_limit",
        },
        async_tasks: false,
        sign_in_method: None,
    },
    // Google's Antigravity CLI. The flag approves every tool in `default`
    // mode; `plan` and `accept-edits` are its other ACP session modes.
    Known {
        name: "agy",
        title: "Antigravity",
        cli: "agy",
        adapter: Adapter::Flags(&["acp", "--dangerously-skip-permissions"]),
        env: &[],
        thinking_env: &[],
        bypass_mode: None,
        full_mode: Some("default"),
        read_only_mode: None,
        model_flag: false,
        compact: Route::Threshold {
            var: "AGY_CLI_AUTO_COMPACT_OVERRIDE",
        },
        async_tasks: false,
        sign_in_method: None,
    },
    // pi has no permission prompts; only its extensions ask.
    Known {
        name: "pi",
        title: "pi",
        cli: "pi",
        adapter: Adapter::Npm {
            bin: "pi-acp",
            package: "pi-acp",
            min: "0.0.34",
        },
        env: &[],
        thinking_env: &[],
        bypass_mode: None,
        full_mode: None,
        read_only_mode: None,
        model_flag: false,
        compact: Route::Advertised,
        async_tasks: false,
        sign_in_method: None,
    },
    // omp speaks ACP natively; yolo mode turns off its ACP approval prompts.
    Known {
        name: "omp",
        title: "omp",
        cli: "omp",
        adapter: Adapter::Flags(&["acp", "--approval-mode", "yolo"]),
        env: &[],
        thinking_env: &[],
        bypass_mode: None,
        full_mode: Some("default"),
        read_only_mode: Some("plan"),
        model_flag: false,
        compact: Route::Advertised,
        async_tasks: false,
        sign_in_method: None,
    },
    // Grok speaks ACP natively. Its agent flags go before `stdio`, and
    // `--no-leader` keeps each session its own process, with its own
    // variables.
    Known {
        name: "grok",
        title: "Grok",
        cli: "grok",
        adapter: Adapter::Flags(&["agent", "--no-leader", "--always-approve", "stdio"]),
        env: &[],
        thinking_env: &[],
        bypass_mode: None,
        full_mode: None,
        read_only_mode: None,
        model_flag: false,
        compact: Route::Advertised,
        async_tasks: false,
        // The method for an `XAI_API_KEY`: a signed-in machine names its
        // own default.
        sign_in_method: Some("xai.api_key"),
    },
    // flsh never asks permission.
    Known {
        name: "flsh",
        title: "flsh",
        cli: "flsh",
        adapter: Adapter::Flags(&["acp"]),
        env: &[],
        thinking_env: &[],
        bypass_mode: None,
        full_mode: None,
        read_only_mode: None,
        model_flag: true,
        compact: Route::OwnTrigger,
        async_tasks: false,
        sign_in_method: None,
    },
    // Merged over its config as the last rule, which wins over the defaults
    // that ask (`doom_loop`, `external_directory`, reading `.env` files).
    Known {
        name: "opencode",
        title: "OpenCode",
        cli: "opencode",
        adapter: Adapter::Flags(&["acp"]),
        env: &[(OPENCODE_PERMISSION, r#"{"*":"allow"}"#)],
        thinking_env: &[],
        bypass_mode: None,
        full_mode: None,
        read_only_mode: None,
        model_flag: false,
        compact: Route::Toggle {
            off_var: "OPENCODE_DISABLE_AUTOCOMPACT",
        },
        async_tasks: false,
        sign_in_method: None,
    },
];
