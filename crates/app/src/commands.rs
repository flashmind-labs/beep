//! The commands a window can call, by name.

use crate::{
    error::DesktopError,
    fleet,
    host::{Call, FromCall, Reply},
    machines, notes, settings, store,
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

/// Defines `known` and `run` over the listed commands: each entry is a path and its
/// parameter names. An entry without `async` runs inline, in the order its caller
/// sent it.
macro_rules! commands {
    ($($($path:ident)::+ ($($arg:ident),*) $($later:ident)?),* $(,)?) => {
        pub fn known(name: &str) -> bool {
            [$(commands!(@name $($path)+)),*].contains(&name)
        }

        /// Runs command `name`, which `known` answers for.
        pub fn run(name: &str, call: Call) -> Ran {
            $(
                if name == commands!(@name $($path)+) {
                    $(
                        let $arg = match FromCall::from_call(&call, stringify!($arg)) {
                            Ok(value) => value,
                            Err(e) => return refused(name, e),
                        };
                    )*
                    return commands!(@run [$($later)?] $($path)::+ ($($arg),*));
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
    fleet::events::mesh_topics(app, window, events, id, topics, paused) async,
    fleet::events::mesh_watch(app, window, fleet, events, id, topics, on_event, since) async,
    fleet::phone::mobile_paired(fleet) async,
    fleet::phone::mobile_pair(fleet, ticket, name) async,
    fleet::phone::mobile_network_changed(fleet) async,
    settings::app::settings(app, prefs),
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
    settings::app::mac_control(app, prefs, machine, fleet),
    settings::app::set_mac_control(app, prefs, machine, fleet, enabled),
    machines::forwards::machine_forward_port(fleet, forwards, machine_id, port) async,
    machines::add::mesh_join(fleet, ticket) async,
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
}

#[cfg(test)]
#[path = "tests/commands.rs"]
mod tests;
