//! One command as a window called it, and what it answers.

use super::{App, Channel, ChannelMaker, State, View};
use crate::error::{DesktopError, Result};
use bytes::Bytes;
use heck::ToLowerCamelCase;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, value::RawValue};

pub struct Call {
    pub app: App,
    pub view: View,
    pub args: Map<String, Value>,
    pub channels: ChannelMaker,
}

pub enum Reply {
    Json(Box<RawValue>),
    Raw(Bytes),
}

/// Bytes a command answers as they are, not as JSON.
pub(crate) struct Raw(pub Bytes);

/// What a command's parameter is read from.
pub trait FromCall: Sized {
    /// The parameter `name` of `call`'s command.
    fn from_call(call: &Call, name: &str) -> Result<Self>;

    /// The type of the state it is read from, when `app` holds none.
    fn unmanaged(_app: &App) -> Option<&'static str> {
        None
    }
}

impl FromCall for App {
    fn from_call(call: &Call, _: &str) -> Result<Self> {
        Ok(call.app.clone())
    }
}

impl FromCall for View {
    fn from_call(call: &Call, _: &str) -> Result<Self> {
        Ok(call.view.clone())
    }
}

impl<T: Send + Sync + 'static> FromCall for State<T> {
    fn unmanaged(app: &App) -> Option<&'static str> {
        app.try_state::<T>()
            .is_none()
            .then(std::any::type_name::<T>)
    }

    fn from_call(call: &Call, name: &str) -> Result<Self> {
        call.app.try_state().ok_or_else(|| {
            DesktopError::Other(anyhow::anyhow!(
                "no {} is managed for `{name}`",
                std::any::type_name::<T>()
            ))
        })
    }
}

impl<T> FromCall for Channel<T> {
    fn from_call(call: &Call, name: &str) -> Result<Self> {
        let id: String = FromCall::from_call(call, name)?;

        (call.channels)(&id)
            .map(Channel::retype)
            .ok_or_else(|| DesktopError::BadRequest(format!("`{id}` names no channel")))
    }
}

/// An argument, under its camel case name. A missing one reads as `null`.
impl<T: DeserializeOwned> FromCall for T {
    fn from_call(call: &Call, name: &str) -> Result<Self> {
        let key = name.to_lower_camel_case();

        T::deserialize(call.args.get(&key).unwrap_or(&Value::Null))
            .map_err(|e| DesktopError::BadRequest(format!("invalid argument `{key}`: {e}")))
    }
}
