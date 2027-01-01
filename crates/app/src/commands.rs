//! The commands a window can call, by name.

#[cfg(desktop)]
use crate::voice;
use crate::{
    agents,
    error::DesktopError,
    fleet, home,
    host::{App, Call, FromCall, Raw, Reply},
    machines, notes, palette, plugins, projects, report, settings, start, store, usage,
};
use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::{
    Value,
    value::{RawValue, to_raw_value},
};

/// `Now` ran inline, `Later` is to be awaited. The error is what the command's own
/// error serializes to.
pub enum Ran {
    Now(Result<Reply, Value>),
    Later(BoxFuture<'static, Result<Reply, Value>>),
}

/// What a command returned. A `Result` answers through the inherent `reply`, which
/// method lookup prefers to `Plain`'s.
struct Answer<T>(T);

impl<T: Serialize, E: Serialize> Answer<Result<T, E>> {
    fn reply(self) -> Result<Reply, Value> {
        match self.0 {
            Ok(value) => json(value).map(Reply::Json),
            Err(error) => Err(refusal(error)?),
        }
    }
}

impl<E: Serialize> Answer<Result<Raw, E>> {
    fn reply(self) -> Result<Reply, Value> {
        match self.0 {
            Ok(Raw(bytes)) => Ok(Reply::Raw(bytes)),
            Err(error) => Err(refusal(error)?),
        }
    }
}

trait Plain {
    fn reply(self) -> Result<Reply, Value>;
}

impl<T: Serialize> Plain for Answer<T> {
    fn reply(self) -> Result<Reply, Value> {
        json(self.0).map(Reply::Json)
    }
}

fn json(value: impl Serialize) -> Result<Box<RawValue>, Value> {
    to_raw_value(&value).map_err(|e| Value::String(e.to_string()))
}

fn refusal(error: impl Serialize) -> Result<Value, Value> {
    serde_json::to_value(error).map_err(|e| Value::String(e.to_string()))
}

/// Why an argument of `command` could not be read.
fn refused(command: &str, error: DesktopError) -> Ran {
    Ran::Now(Err(Value::String(format!("command `{command}`: {error}"))))
}

/// A command's function, by the types of its parameters.
trait Parameters<Types> {
    /// The states it takes that `app` does not hold.
    fn unmanaged(app: &App) -> Vec<&'static str>;
}

macro_rules! parameters {
    ($($name:ident)*) => {
        impl<Function, Output, $($name: FromCall),*> Parameters<($($name,)*)> for Function
        where
            Function: Fn($($name),*) -> Output,
        {
            fn unmanaged(app: &App) -> Vec<&'static str> {
                let _ = app;
                let states: &[Option<&'static str>] = &[$($name::unmanaged(app)),*];
                states.iter().copied().flatten().collect()
            }
        }
    };
}

parameters!();
parameters!(A);
parameters!(A B);
parameters!(A B C);
parameters!(A B C D);
parameters!(A B C D E);
parameters!(A B C D E F);
parameters!(A B C D E F G);
parameters!(A B C D E F G H);
parameters!(A B C D E F G H I);
parameters!(A B C D E F G H I J);
parameters!(A B C D E F G H I J K);
parameters!(A B C D E F G H I J K L);
parameters!(A B C D E F G H I J K L M);
parameters!(A B C D E F G H I J K L M N);
parameters!(A B C D E F G H I J K L M N O);
parameters!(A B C D E F G H I J K L M N O P);

/// The states the command `_function` takes that `app` does not hold.
fn unmanaged_by<Types, Function: Parameters<Types>>(
    _function: &Function,
    app: &App,
) -> Vec<&'static str> {
    Function::unmanaged(app)
}

/// Defines `known`, `run` and `unmanaged` over the listed commands: each entry is a path and its
/// parameter names. An entry without `async` runs inline, in the order its caller
/// sent it. `#[cfg(...)]` on the line above an entry leaves the command out of a build.
macro_rules! commands {
    ($($(#[cfg($cfg:meta)])? $($path:ident)::+ ($($arg:ident),*) $($later:ident)?),* $(,)?) => {
        pub fn known(name: &str) -> bool {
            [$($(#[cfg($cfg)])? commands!(@name $($path)+)),*].contains(&name)
        }

        /// Each state a command takes that `app` does not hold, as `command: type`. None
        /// after `start`.
        pub fn unmanaged(app: &App) -> Vec<String> {
            let mut missing = Vec::new();

            $(
                $(#[cfg($cfg)])?
                {
                    let name = commands!(@name $($path)+);
                    let states = unmanaged_by(&$($path)::+, app);
                    missing.extend(states.into_iter().map(|state| format!("{name}: {state}")));
                }
            )*

            missing
        }

        /// Runs command `name`, which `known` answers for.
        pub fn run(name: &str, call: Call) -> Ran {
            $(
                $(#[cfg($cfg)])?
                {
                    if name == commands!(@name $($path)+) {
                        $(
                            let $arg = match FromCall::from_call(&call, stringify!($arg)) {
                                Ok(value) => value,
                                Err(e) => return refused(name, e),
                            };
                        )*
                        return commands!(@run [$($later)?] $($path)::+ ($($arg),*));
                    }
                }
            )*

            Ran::Now(Err(Value::String(format!("no command `{name}`"))))
        }
    };
    (@name $last:ident) => {
        stringify!($last)
    };
    (@name $first:ident $($rest:ident)+) => {
        commands!(@name $($rest)+)
    };
    (@run [] $($path:ident)::+ ($($arg:ident),*)) => {
        Ran::Now(Answer($($path)::+($($arg),*)).reply())
    };
    (@run [async] $($path:ident)::+ ($($arg:ident),*)) => {
        Ran::Later(Box::pin(async move { Answer($($path)::+($($arg),*).await).reply() }))
    };
}

commands! {
    store::ui_storage::ui_storage_all(storage),
    store::ui_storage::ui_storage_set(app, window, storage, key, value),
    store::ui_storage::ui_storage_remove(app, window, storage, key),
    store::ui_storage::ui_storage_import(app, window, storage, entries),
    store::view_cache::center_cached(cache),
    store::view_cache::center_keep_pages(cache, pages),
    store::view_memory::view_memory_all(memory),
    store::view_memory::view_memory_set(app, window, memory, key, value),
    store::view_memory::view_memory_import(app, window, memory, entries),
    store::view_memory::view_memory_forget(app, window, memory, prefix),
    fleet::agents::agent_hosts(fleet) async,
    fleet::agents::agent_timeline(fleet, machine_id, before, since, limit) async,
    agents::overlay::agent_family(fleet, machine_id, session) async,
    fleet::events::mesh_topics(app, window, events, id, topics, paused) async,
    fleet::events::mesh_watch(app, window, fleet, events, id, topics, on_event, since) async,
    fleet::phone::mobile_paired(fleet) async,
    fleet::phone::mobile_pair(fleet, ticket, name) async,
    fleet::phone::mobile_network_changed(fleet) async,
    settings::app::settings(app, prefs, fleet) async,
    settings::app::set_save_folder(prefs, folder),
    settings::app::use_downloads(prefs),
    settings::app::set_agent_notices(prefs, enabled),
    settings::app::set_forge_notices(prefs, enabled),
    settings::app::set_node_auto_update(prefs, enabled),
    settings::app::open_url(app, view, url),
    settings::editor_settings_get(fleet) async,
    settings::editor_settings_save(fleet, settings) async,
    settings::dictation_settings_get(fleet) async,
    settings::dictation_settings_save(fleet, settings) async,
    settings::cli_login::cli_logins() async,
    settings::cli_login::use_cli_login(fleet, host) async,
    settings::cli_login::use_gh_account(fleet, login) async,
    settings::credentials::check_credential(fleet, id) async,
    settings::credentials::list_credentials(fleet) async,
    settings::credentials::api_providers(),
    settings::credentials::list_github_accounts(fleet) async,
    settings::credentials::remove_credential(fleet, id) async,
    settings::credentials::save_credential(fleet, credential) async,
    settings::credentials::set_github_orgs(fleet, id, enabled) async,
    settings::credentials::set_default_github_account(fleet, id) async,
    settings::gh_sign_in::cancel_gh_sign_in(sign_in),
    settings::gh_sign_in::gh_sign_in(app, view, fleet, sign_in, on_code) async,
    settings::skill_libraries::skill_libraries_list(session) async,
    settings::skill_libraries::skill_library_add(session, url, global) async,
    settings::skill_libraries::skill_library_update(session, name) async,
    settings::skill_libraries::skill_library_remove(session, name) async,
    settings::skill_libraries::skill_library_set_global(session, name, pick) async,
    settings::skill_libraries::skill_library_set_skill(session, name, skill, installed) async,
    settings::skill_libraries::skill_library_uninstall_projects(session, name) async,
    settings::skill_libraries::project_skills_get(session, project) async,
    settings::skill_libraries::project_skills_set(session, project, picks, keep_out_of_git) async,
    settings::skill_libraries::skill_libraries_find(session, fleet) async,
    settings::skill_libraries::skill_libraries_problems(fleet) async,
    settings::skill_sync::skill_sync_get(fleet) async,
    settings::skill_sync::skill_sync_set(fleet, enabled) async,
    settings::skill_sync::project_sync_get(fleet) async,
    settings::skill_sync::project_sync_set(fleet, enabled) async,
    settings::skill_sync::docker_containers_get(fleet) async,
    settings::skill_sync::docker_containers_set(fleet, enabled) async,
    settings::skill_sync::tool_updates_get(fleet) async,
    settings::skill_sync::tool_updates_set(fleet, enabled) async,
    #[cfg(desktop)]
    voice::dictation::dictation_start(app, view, dictations, engine, model, on_event) async,
    #[cfg(desktop)]
    voice::dictation::dictation_audio(dictations, id, pcm_base64) async,
    #[cfg(desktop)]
    voice::dictation::dictation_stop(dictations, id) async,
    #[cfg(desktop)]
    voice::dictation::dictation_cancel(dictations, id),
    #[cfg(desktop)]
    voice::local_dictation::dictation_local_models(app, local) async,
    #[cfg(desktop)]
    voice::local_dictation::dictation_model_download(app, local, model, on_event) async,
    #[cfg(desktop)]
    voice::local_dictation::dictation_model_cancel_download(local, model),
    #[cfg(desktop)]
    voice::live::voice_settings_get(app) async,
    #[cfg(desktop)]
    voice::live::voice_settings_save(app, settings) async,
    #[cfg(desktop)]
    voice::live::voice_gemini_models(app) async,
    #[cfg(desktop)]
    voice::live::voice_elevenlabs_voices(app) async,
    #[cfg(desktop)]
    voice::live::voice_create_agent(app) async,
    #[cfg(desktop)]
    voice::live::voice_start(app, view, voices, on_event) async,
    #[cfg(desktop)]
    voice::live::voice_audio(voices, id, pcm_base64) async,
    #[cfg(desktop)]
    voice::live::voice_tool_result(voices, id, call_id, output) async,
    #[cfg(desktop)]
    voice::live::voice_interrupted(voices, id, played_ms) async,
    #[cfg(desktop)]
    voice::live::voice_stop(voices, id) async,
    #[cfg(desktop)]
    voice::tools::voice_tool_run(app, view, name, arguments) async,
    settings::app::mac_control(app, prefs, machine, fleet),
    settings::app::set_mac_control(app, prefs, machine, fleet, enabled),
    #[cfg(desktop)]
    machines::forwards::machine_forward_port(fleet, forwards, machine_id, port) async,
    machines::add::mesh_join(fleet, capabilities, ticket) async,
    machines::add::mesh_invite(fleet, tickets, kind, temporary, phone, companion) async,
    machines::add::machine_search(fleet, machine_id) async,
    machines::mcp_servers::machine_mcp_harnesses(fleet, machine_id) async,
    machines::mcp_servers::machine_mcp_servers(fleet, machine_id, harness) async,
    machines::mcp_servers::save_machine_mcp_server(fleet, machine_id, harness, previous, server) async,
    machines::mcp_servers::remove_machine_mcp_server(fleet, machine_id, harness, name) async,
    machines::mcp_servers::apply_machine_mcp_server(app, fleet, machine_id, harness, name) async,
    machines::add::ticket_machine(fleet, ticket) async,
    machines::add::set_machine_search(app, fleet, machine_id, search) async,
    machines::list::list_machines(fleet) async,
    machines::tools::machine_log(fleet, id) async,
    machines::list::machine_clocks(fleet) async,
    machines::list::node_release(fleet, prefs) async,
    machines::list::remove_machine(fleet, id) async,
    machines::list::rename_machine(fleet, id, name) async,
    machines::list::save_machine_log(app, name, text),
    machines::tools::update_machine(fleet, prefs, id) async,
    machines::devices::device_attach(app, window, fleet, attached, machine_id, id, view, max_side, video, on_event) async,
    machines::devices::device_boot(app, fleet, machine_id, id) async,
    machines::devices::device_detach(attached, view),
    machines::devices::device_drawn(attached, view),
    machines::list::device_hosts(fleet),
    machines::devices::device_input(attached, view, input) async,
    machines::devices::device_list(app, fleet, machine_id) async,
    machines::devices::device_platforms(fleet, machine_id, root) async,
    machines::devices::device_shutdown(app, fleet, machine_id, id) async,
    machines::terminals::terminal_attach(app, window, fleet, attached, id, view, from, cols, rows, on_event) async,
    machines::terminals::terminal_bind_session(fleet, id, session_id) async,
    machines::terminals::terminal_close(app, fleet, held, id) async,
    machines::terminals::terminal_detach(attached, id, view),
    machines::terminals::terminal_input(attached, id, view, data) async,
    machines::terminals::terminal_open(fleet, terminal) async,
    machines::terminals::terminal_output(fleet, id) async,
    machines::terminals::terminal_resize(attached, id, view, cols, rows) async,
    machines::terminals::terminals_all(app, fleet, held) async,
    machines::terminals::terminals_for_session(fleet, session_id) async,
    machines::terminals::terminals_list(app, fleet, held, project) async,
    machines::tools::update_machine_tool(app, fleet, machine_id, tool) async,
    machines::tools::machine_set_up(fleet, machine_id, need) async,
    machines::sign_in::machine_sign_in(fleet, machine_id, tool, step) async,
    notes::notes_dismiss(app, notes, ids),
    notes::skill_keep(fleet, machine, name, hash) async,
    notes::skill_reveal(app, view, folder, name),
    notes::notes_list(notes),
    notes::notes_read(app, notes, fleet, ids) async,
    projects::branches::preview_import(fleet, repo) async,
    projects::branches::find_import_fork(fleet, repo) async,
    projects::branches::project_branches(fleet, project) async,
    projects::create::project_forges(fleet) async,
    projects::create::create_project(fleet, name, repository, machine_ids, folders) async,
    projects::file_sync::project_git_auto_recovery(fleet, project, enabled) async,
    projects::file_sync::project_syncthing_mode(fleet, machines, project, enabled) async,
    projects::file_sync::project_ignored_sync(fleet, project, settings) async,
    projects::file_sync::project_sync_rules(fleet, project, rules) async,
    projects::file_sync::project_handoff_work(fleet, project, from, to) async,
    projects::file_sync::syncthing_in_use(fleet) async,
    projects::file_sync::project_syncthing_files(fleet, machines, machine_id, folder, enabled) async,
    projects::file_sync::project_sync(fleet, cache) async,
    projects::file_sync::project_sync_detail(fleet, project) async,
    projects::file_sync::project_sync_pause(fleet, project, paused) async,
    projects::file_sync::project_sync_resolve(fleet, project, machine_id, path, keep_copy) async,
    projects::file_sync::project_sync_start_over(fleet, project, machine_id) async,
    projects::git_items::git_items(fleet, cache) async,
    projects::git_sync::project_git_state(app, fleet, project, fetch) async,
    projects::git_sync::project_git_move(fleet, project, machine_id, branch, direction) async,
    projects::git_sync::project_git_switch(app, fleet, project, machine_id, root, current, branch) async,
    projects::groups::project_groups(fleet, cache) async,
    projects::groups::project_group_save(fleet, id, name, paths) async,
    projects::groups::project_group_delete(fleet, id) async,
    projects::history::project_git_history(fleet, project, machine_id, revision, offset, search, fresh) async,
    projects::history::project_git_files(fleet, project, machine_id, commit) async,
    projects::history::project_git_diff(fleet, project, machine_id, commit, only, lockfiles, context) async,
    projects::import::found_projects(session, app) async,
    projects::import::found_machines(fleet),
    projects::import::rescan_found(fleet, session, app, machine_id) async,
    projects::import::host_repos(fleet) async,
    projects::import::open_folder(app, path),
    projects::import::import_project(fleet, machines, repo, machine_id, folder, worktrees, parent, syncthing_files) async,
    projects::import::list_machine_folder(fleet, machine_id, path) async,
    projects::import::list_machine_tree(fleet, machine_id, path) async,
    projects::list::projects_on_top(fleet, cache) async,
    projects::list::pin_project_to_top(fleet, project, pinned) async,
    projects::list::remove_project(app, fleet, project) async,
    projects::list::rename_project(fleet, project, name, repositories) async,
    projects::list::project_rename_repositories(fleet, project) async,
    projects::list::project_remotes(fleet, project) async,
    projects::list::save_project_remote(fleet, project, request) async,
    projects::list::remove_project_remote(fleet, project, name) async,
    projects::live::follow_project(app, window, fleet, followed, project_id) async,
    projects::live::unfollow_project(app, window, followed, project_id),
    projects::live::follow_project_run(window, followed, project_id, run_id, host),
    projects::page::project_sessions(app, fleet, window, project) async,
    projects::page::project_sessions_more(app, project) async,
    projects::page::project_task_session(app, fleet, project, title) async,
    projects::page::project_sessions_forget(app, window, project),
    projects::page::projects_sessions(app, fleet, window) async,
    projects::page::project_machines(fleet, project) async,
    projects::page::project_add_to_machine(fleet, machines, project, machine_id, folder) async,
    projects::page::project_change_folder(fleet, machines, project, machine_id, folder) async,
    projects::page::project_delete_check(fleet, project, machine_id) async,
    projects::page::project_remove_from_machine(app, fleet, machines, mirror, project, machine_id, delete_folder, confirm) async,
    projects::page::project_syncthing(app, project) async,
    projects::runs::center_project_lists(fleet, project_id, refresh) async,
    projects::runs::center_project_runs(fleet, project_id, refresh) async,
    projects::runs::center_project_run(fleet, project_id, run_id, host, refresh) async,
    projects::team_live::team_record(app, fleet, project_id) async,
    projects::team_live::team_invites(app, window, fleet) async,
    projects::team::team_invite(fleet, project_id) async,
    projects::team::team_ticket(fleet, ticket) async,
    projects::team::team_prepare(fleet, session, app, ticket) async,
    projects::team::team_join(fleet, ticket) async,
    projects::team::team_remove(fleet, project_id, login) async,
    projects::team::team_leave(fleet, project_id) async,
    projects::team::team_readmit(fleet, project_id, login) async,
    projects::team::team_settings(fleet, project_id, pickup, pickup_limit, asks) async,
    projects::team::team_invite_contact(fleet, project_id, contact) async,
    projects::team::contacts(fleet) async,
    projects::team::contact_remove(fleet, contact) async,
    projects::team::issue_assign(fleet, project_id, number, logins) async,
    projects::team::team_cards(fleet, project_id) async,
    projects::team::team_dismiss(fleet, project_id, card) async,
    projects::team::team_invite_drop(fleet, from, repo, ticket) async,
    projects::threads::center_pull_request_head(fleet, project_id, number) async,
    projects::threads::center_thread_detail(fleet, project_id, number) async,
    projects::threads::center_comment_thread(fleet, project_id, kind, number, body) async,
    agents::accounts::agent_accounts(fleet) async,
    agents::accounts::agent_account_names(fleet) async,
    agents::accounts::save_agent_token(app, fleet, agent_slug, name, secret) async,
    agents::accounts::revoke_agent_token(app, fleet, agent_slug, name) async,
    agents::accounts::codex_login_start(fleet, machine_id) async,
    agents::accounts::codex_login_state(fleet, machine_id, task) async,
    agents::accounts::codex_login_cancel(fleet, machine_id, task) async,
    agents::accounts::agent_profile(agent, fleet, app, sign_in, name, logout) async,
    agents::accounts::agent_profile_identity(agent, name) async,
    #[cfg(target_os = "macos")]
    agents::processes::native_thread(fleet, capabilities, machine_id, agent, session, prompt, choice, terminal) async,
    #[cfg(target_os = "macos")]
    agents::processes::native_history(app, fleet, capabilities, machine_id, before) async,
    #[cfg(target_os = "macos")]
    agents::processes::native_controls(fleet, capabilities, machine_id, agent, session) async,
    agents::accounts::claude_sign_in(app, fleet, sign_in, name) async,
    agents::accounts::cancel_claude_sign_in(sign_in) async,
    agents::artifacts::agent_preview_export(app, name, kind, data) async,
    agents::artifacts::agent_page_files(pages, src),
    agents::artifacts::agent_artifact(fleet, pages, view, machine_id, root, path, preview, alongside) async,
    agents::artifacts::agent_artifacts_present(fleet, machine_id, paths) async,
    agents::custom::custom_agents(fleet, machine_id, folder) async,
    agents::diff::agent_places(window, fleet, live, machine_id, asks) async,
    agents::diff::agent_commands(fleet, machine_id, session) async,
    agents::diff::agent_worktrees(window, fleet, live, machine_id, folder, session) async,
    agents::files::agent_tree(window, fleet, live, machine_id, root, path, ignored, deep, fresh) async,
    agents::files::agent_file_hashes(fleet, machine_id, root, paths) async,
    agents::files::agent_tree_text(fleet, machine_id, root, path) async,
    agents::files::agent_tree_save(app, fleet, machine_id, root, path) async,
    agents::files::agent_upload_stage(uploads, id, offset, size, data) async,
    agents::files::agent_upload_send(app, fleet, uploads, id, machine_id, root, path, agent, session) async,
    agents::files::agent_upload_cancel(uploads, id) async,
    agents::files::agent_discard_draft_attachment(fleet, machine_id, draft, path) async,
    agents::files::agent_tree_edit(fleet, machine_id, root, action) async,
    agents::files::agent_tree_read_bytes(fleet, machine_id, root, path, offset) async,
    agents::files::agent_tree_write_bytes(fleet, machine_id, root, path, data) async,
    agents::files::agent_csv_query(fleet, machine_id, root, path, op) async,
    agents::files::agent_lsp_definition(fleet, machine_id, root, path, line, column, text) async,
    agents::files::agent_tree_save_many(app, fleet, machine_id, root, paths) async,
    agents::flsh_settings::flsh_settings_get(fleet) async,
    agents::flsh_settings::flsh_settings_save(fleet, settings) async,
    agents::flsh_settings::flsh_openrouter_model_providers(model) async,
    agents::follow::agent_unfollow(window, follows, id) async,
    agents::follow::agent_follow_show(app, window, follows, id),
    agents::follow::agent_follow(app, window, fleet, follows, id, machine_id, agent, session, last, after, on_event, full) async,
    agents::follow::agent_open_running(window, follows, id, at),
    agents::harnesses::agent_harnesses(fleet, machine_id, refresh) async,
    agents::harnesses::harness_settings_save(app, fleet, machines, machine_id, agent, settings) async,
    agents::harnesses::agent_harness_update(app, fleet, machine_id, agent) async,
    agents::harnesses::agent_adapters_install(app, fleet, machine_id) async,
    agents::harnesses::harness_settings_all(fleet, agent) async,
    agents::harnesses::harness_settings_save_all(fleet, machines, from_machine, agent, settings, include_program) async,
    agents::harnesses::harness_compact(fleet, agent) async,
    agents::harnesses::harness_compact_save(fleet, agent, compact) async,
    agents::harnesses::harness_model_compacts(fleet, agent) async,
    agents::harnesses::harness_model_compacts_save(fleet, agent, rules) async,
    agents::harnesses::harness_driver(fleet, agent) async,
    agents::harnesses::harness_driver_save(fleet, agent, driver) async,
    agents::harnesses::project_harnesses(fleet, project) async,
    agents::harnesses::project_harnesses_save(fleet, project, harnesses) async,
    agents::harnesses::harness_default_model(fleet, agent) async,
    agents::harnesses::harness_default_model_save(fleet, agent, model) async,
    agents::instructions::instructions_get(fleet) async,
    agents::instructions::instructions_save(fleet, text, base, note) async,
    agents::instructions::instructions_versions(fleet) async,
    agents::kept_transcripts::transcript_kept(kept, machine_id, agent, session) async,
    agents::sessions::transcript_forget(kept, opened, machine_id, agent, session) async,
    agents::media::agent_image(fleet, machine_id, session, key) async,
    agents::media::agent_thumb(fleet, machine_id, session, key) async,
    agents::media::agent_file(app, fleet, machine_id, path, offset, session) async,
    agents::media::agent_file_open(app, fleet, machine_id, path, session) async,
    agents::media::agent_file_save(app, fleet, machine_id, path, session) async,
    agents::media::agent_files_forget(app, session) async,
    agents::moving::session_move(fleet, machines, machine_id, to, agent, session, project, cwd, mode, model, stop) async,
    agents::moving::session_move_probe(fleet, machine_id) async,
    agents::moving::session_move_cancel(fleet, session) async,
    agents::moving::session_moves(fleet) async,
    agents::moving::session_move_progress(fleet, session) async,
    agents::outbox::outbox_list(outbox, machine_id, agent, session),
    agents::outbox::outbox_take(app, outbox, id),
    agents::outbox::outbox_attach(app, window, token, read),
    agents::outbox::outbox_cancel(app, window, outbox, token),
    agents::outbox::outbox_drain(app, outbox, machine_id, agent, session),
    agents::pi_settings::pi_settings_get(fleet) async,
    agents::pi_settings::pi_settings_save(fleet, settings, fields) async,
    agents::processes::agent_stop_process(app, fleet, machine_id, session, pid) async,
    agents::processes::agent_cancel_routine(fleet, machine_id, session, id) async,
    agents::processes::agent_close_external(fleet, machine_id, agent, session) async,
    agents::processes::agent_stop_container(fleet, machine_id, session, id) async,
    agents::review::agent_review_start(fleet, machine_id, agent, cwd, base, parent, model, effort, fast) async,
    agents::review::agent_review(fleet, machine_id, id) async,
    agents::review::agent_reviews(fleet, machine_id, session) async,
    agents::sessions::agent_sessions(app, fleet) async,
    agents::sessions::agent_session_find(app, fleet, session, machine, prefer_machine_id) async,
    agents::sessions::agent_title_save(fleet, machine_id, agent, session, title) async,
    agents::sessions::agent_start(fleet, machine_id, agent, cwd, prompt, model, effort, fast, checkout, images, assistant, account) async,
    agents::sessions::agent_models(fleet, machine_id, agent) async,
    agents::sessions::agent_resume(fleet, machine_id, agent, session, prompt, model) async,
    agents::sessions::agent_deletable(fleet, machine_id),
    agents::sessions::agent_delete(app, fleet, machine_id, agent, session) async,
    agents::sessions::agent_view(app, window, fleet, shown, machine_id, agent, session, opened, last, before, full) async,
    agents::sessions::agent_older(fleet, opened, machine_id, agent, session, last, before, full) async,
    agents::sessions::agent_open(window, fleet, opened, machine_id, agent, session, at, row) async,
    agents::sessions::session_folder_here(fleet, machine_id, cwd) async,
    agents::sessions::agent_device(fleet, machine_id, agent, session) async,
    agents::sessions::agent_modes(fleet, machine_id, agent, session) async,
    agents::sessions::agent_tasks(fleet, machine_id, agent, session) async,
    agents::sessions::agent_relocate(app, fleet, machine_id, agent, session, folder) async,
    agents::sessions::agent_adopt(fleet, machine_id, manager, machine, session) async,
    agents::starts::agent_begin(app, fleet, starts, machine_id, agent, cwd, prompt, model, effort, fast, checkout, images, assistant, account, continues) async,
    agents::starts::agent_begin_retry(app, starts, session),
    agents::stash::prompt_stash_list(app, project) async,
    agents::stash::prompt_stash_put(app, project, message) async,
    agents::stash::prompt_stash_read(app, project, id) async,
    agents::stash::prompt_stash_take(app, project, id, swap) async,
    agents::stash::prompt_stash_remove(app, project, id) async,
    agents::diff::work_diff(fleet, machine_id, root, only, lockfiles, uncommitted, context) async,
    agents::steer::agent_steer(app, window, fleet, machine_id, agent, session, steer, seen, attach, resume) async,
    home::center_home(app) async,
    home::center_answer_agent(app, window, fleet, machine_id, agent, session, question, reply) async,
    home::notes_answer(app, id, allow) async,
    palette::search::center_find_prompts(app, query, project) async,
    palette::lists::center_palette_index(app, cache),
    palette::lists::center_palette_refresh(app) async,
    usage::usage_get(fleet, voice, app_fleet, refresh) async,
    usage::usage_period(fleet, first, last) async,
    plugins::command::plugins_placements(app),
    plugins::command::plugins_publish(app, update),
    plugins::command::plugins_instances(app, view, batch),
    plugins::command::plugins_event(app, event),
    plugins::command::plugins_wanted(app),
    plugins::command::plugins_asset(app, hash),
    plugins::command::plugins_visible(app, view, visible),
    plugins::command::plugins_status(app),
    #[cfg(desktop)]
    plugins::manage::plugins_enable(app, id, enabled) async,
    #[cfg(desktop)]
    plugins::manage::plugins_review(app, id) async,
    #[cfg(desktop)]
    plugins::manage::plugins_allow(app, id) async,
    #[cfg(desktop)]
    plugins::manage::plugins_remove(app, id) async,
    #[cfg(desktop)]
    plugins::manage::plugins_stage_git(app, installer, repository, reference, folder) async,
    #[cfg(desktop)]
    plugins::manage::plugins_stage_folder(app, folder) async,
    #[cfg(desktop)]
    plugins::manage::plugins_check_update(app, installer, id) async,
    #[cfg(desktop)]
    plugins::manage::plugins_stage_update(app, installer, id) async,
    #[cfg(desktop)]
    plugins::manage::plugins_confirm(app, stage) async,
    #[cfg(desktop)]
    plugins::manage::plugins_cancel(installer, stage),
    #[cfg(desktop)]
    plugins::manage::plugins_open_folder(app),
    start::build_capabilities(capabilities),
    report::report_collect(fleet, machine, origin, period) async,
    report::report_send(fleet, draft, text) async,
    report::report_issue(manifest, reference) async,
    report::report_issue_text(manifest, reference),
}
