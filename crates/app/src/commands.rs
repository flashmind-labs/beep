//! The commands a window can call, by name.

use crate::{
    error::DesktopError,
    fleet,
    host::{Call, FromCall, Reply},
    store,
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
}

#[cfg(test)]
#[path = "tests/commands.rs"]
mod tests;
