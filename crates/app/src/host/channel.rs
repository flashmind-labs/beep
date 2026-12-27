//! A stream of values to one caller, named by an argument of its command.

use crate::error::Result;
use bytes::Bytes;
use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};
use std::{marker::PhantomData, sync::Arc};

/// One value on a channel.
pub enum Body {
    Json(Box<RawValue>),
    Raw(Bytes),
}

type Deliver = Arc<dyn Fn(Body) -> Result<()> + Send + Sync>;
type Ready = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

/// A channel that takes `T`. A stream of raw bytes is a `Channel<Body>` sending
/// `Body::Raw`: `Channel<Bytes>` would send them as a JSON array of numbers.
pub struct Channel<T> {
    send: Deliver,
    ready: Option<Ready>,
    takes: PhantomData<fn(T)>,
}

/// Makes the channel an argument such as `__CHANNEL__:7` names, `None` for a
/// value that names none.
pub type ChannelMaker = Arc<dyn Fn(&str) -> Option<Channel<Body>> + Send + Sync>;

impl<T> Clone for Channel<T> {
    fn clone(&self) -> Self {
        Self {
            send: self.send.clone(),
            ready: self.ready.clone(),
            takes: PhantomData,
        }
    }
}

impl<T> Channel<T> {
    pub fn new(send: impl Fn(Body) -> Result<()> + Send + Sync + 'static) -> Self {
        Self {
            send: Arc::new(send),
            ready: None,
            takes: PhantomData,
        }
    }

    /// The same channel, for a host that knows when its reader has fallen behind: `ready`
    /// resolves once it can take more.
    pub fn ready_when(
        self,
        ready: impl Fn() -> BoxFuture<'static, ()> + Send + Sync + 'static,
    ) -> Self {
        Self {
            ready: Some(Arc::new(ready)),
            ..self
        }
    }

    /// Resolves once the reader can take more: at once, unless the host can tell. A stream
    /// with no end of its own, such as a terminal's, waits for it before it reads more.
    pub async fn ready(&self) {
        if let Some(ready) = &self.ready {
            ready().await;
        }
    }

    /// The same channel, taking `U`.
    pub(super) fn retype<U>(self) -> Channel<U> {
        Channel {
            send: self.send,
            ready: self.ready,
            takes: PhantomData,
        }
    }
}

impl<T: Serialize> Channel<T> {
    pub fn send(&self, value: T) -> Result<()> {
        let json = to_raw_value(&value).map_err(anyhow::Error::from)?;
        (self.send)(Body::Json(json))
    }
}

/// A stream of bytes, or of bytes and JSON mixed. `Body` is not `Serialize`, so this
/// does not overlap the channels above.
impl Channel<Body> {
    pub fn send(&self, body: Body) -> Result<()> {
        (self.send)(body)
    }
}
