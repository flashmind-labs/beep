//! A stream of values to one caller, named by an argument of its command.

use crate::error::Result;
use bytes::Bytes;
use serde_json::Value;
use std::{marker::PhantomData, sync::Arc};

/// One value on a channel.
pub enum Body {
    Json(Value),
    Raw(Bytes),
}

impl From<Value> for Body {
    fn from(value: Value) -> Self {
        Self::Json(value)
    }
}

impl From<Bytes> for Body {
    fn from(bytes: Bytes) -> Self {
        Self::Raw(bytes)
    }
}

type Deliver = Arc<dyn Fn(Body) -> Result<()> + Send + Sync>;

/// A channel that takes `T`.
pub struct Channel<T> {
    send: Deliver,
    takes: PhantomData<fn(T)>,
}

/// Makes the channel an argument such as `__CHANNEL__:7` names, `None` for a
/// value that names none.
pub type ChannelMaker = Arc<dyn Fn(&str) -> Option<Channel<Body>> + Send + Sync>;

impl<T> Clone for Channel<T> {
    fn clone(&self) -> Self {
        Self {
            send: self.send.clone(),
            takes: PhantomData,
        }
    }
}

impl<T> Channel<T> {
    pub fn new(send: impl Fn(Body) -> Result<()> + Send + Sync + 'static) -> Self {
        Self {
            send: Arc::new(send),
            takes: PhantomData,
        }
    }

    /// The same channel, taking `U`.
    pub(super) fn retype<U>(self) -> Channel<U> {
        Channel {
            send: self.send,
            takes: PhantomData,
        }
    }
}

impl<T: Into<Body>> Channel<T> {
    pub fn send(&self, value: T) -> Result<()> {
        (self.send)(Into::<Body>::into(value))
    }
}
