//! The frames of `/socket`: MessagePack arrays whose first element is the kind. A JSON value
//! travels as the text it already is, in a string; bytes travel as `bin`.

use anyhow::{Context, Result, bail};
use beep_app::{Body, Reply};
use rmp::{Marker, decode, encode};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::watch;

/// What the page sends. Holds arguments, so it has no `Debug`.
pub(super) enum FromPage {
    /// `[0, id, name, args]`
    Call { id: u64, name: String, args: String },
    /// `[1, shown]`
    Shown(bool),
    /// `[2, seq]`: received up to `seq`.
    Ack(u64),
    /// `[3, label, seq]`: the first frame, `label` `None` for a new page.
    Hello {
        label: Option<String>,
        received: u64,
    },
    /// `[4]`: is the connection alive? Answered with `[6]`.
    Ping,
    /// `[5]`: the page unloads.
    Leave,
}

fn string(bytes: &mut &[u8]) -> Result<String> {
    let (text, rest) =
        decode::read_str_from_slice(*bytes).map_err(|_| anyhow::anyhow!("not a string"))?;
    *bytes = rest;

    Ok(text.to_owned())
}

pub(super) fn read(mut bytes: &[u8]) -> Result<FromPage> {
    let bytes = &mut bytes;
    let length = decode::read_array_len(bytes).context("not an array")?;
    let kind: u64 = decode::read_int(bytes).context("no kind")?;

    Ok(match (kind, length) {
        (0, 4) => FromPage::Call {
            id: decode::read_int(bytes).context("no call id")?,
            name: string(bytes)?,
            args: string(bytes)?,
        },
        (4, 1) => FromPage::Ping,
        (5, 1) => FromPage::Leave,
        (1, 2) => FromPage::Shown(decode::read_bool(bytes).context("no flag")?),
        (2, 2) => FromPage::Ack(decode::read_int(bytes).context("no seq")?),
        (3, 3) => {
            let label = if bytes.first() == Some(&Marker::Null.to_u8()) {
                decode::read_nil(bytes).context("no label")?;
                None
            } else {
                Some(string(bytes)?)
            };

            FromPage::Hello {
                label,
                received: decode::read_int(bytes).context("no seq")?,
            }
        }
        _ => bail!("an unknown frame"),
    })
}

/// The bytes of one channel that its page has not received, and that its reader waits on.
pub(super) type Unreceived = Arc<watch::Sender<usize>>;

/// What the backend sends a page, before it has a place in the page's sequence.
pub(super) enum Out {
    Result {
        id: u64,
        reply: Result<Reply, Value>,
    },
    /// A value on the channel the page numbered `id`; `channel` tells apart two uses of it.
    Message {
        channel: u64,
        id: u64,
        body: Body,
        /// Counts the channel's bytes the page has not received.
        unreceived: Unreceived,
    },
    /// The backend dropped the channel.
    End { channel: u64, id: u64 },
    Event {
        event: &'static str,
        payload: String,
    },
}

/// A frame of `items` elements, its kind and `seq` written. Writing to a `Vec` cannot fail.
fn open(items: u32, kind: u64, seq: u64) -> Vec<u8> {
    let mut frame = Vec::new();
    let _ = encode::write_array_len(&mut frame, items);
    let _ = encode::write_uint(&mut frame, kind);
    let _ = encode::write_uint(&mut frame, seq);
    frame
}

fn number(frame: &mut Vec<u8>, value: u64) {
    let _ = encode::write_uint(frame, value);
}

fn text(frame: &mut Vec<u8>, value: &str) {
    let _ = encode::write_str(frame, value);
}

fn bytes(frame: &mut Vec<u8>, value: &[u8]) {
    let _ = encode::write_bin(frame, value);
}

/// `[0, seq, id, value]` or `[1, seq, id, error]`.
pub(super) fn result(seq: u64, id: u64, reply: Result<Reply, Value>) -> Vec<u8> {
    let kind = u64::from(reply.is_err());
    let mut frame = open(4, kind, seq);
    number(&mut frame, id);
    match reply {
        Ok(Reply::Json(json)) => text(&mut frame, json.get()),
        Ok(Reply::Raw(raw)) => bytes(&mut frame, &raw),
        Err(error) => text(&mut frame, &error.to_string()),
    }
    frame
}

/// `[2, seq, channel, index, value]`
pub(super) fn message(seq: u64, id: u64, index: u64, body: &Body) -> Vec<u8> {
    let mut frame = open(5, 2, seq);
    number(&mut frame, id);
    number(&mut frame, index);
    match body {
        Body::Json(json) => text(&mut frame, json.get()),
        Body::Raw(raw) => bytes(&mut frame, raw),
    }
    frame
}

/// `[3, seq, channel, count]`
pub(super) fn end(seq: u64, id: u64, count: u64) -> Vec<u8> {
    let mut frame = open(4, 3, seq);
    number(&mut frame, id);
    number(&mut frame, count);
    frame
}

/// `[4, seq, event, payload]`
pub(super) fn event(seq: u64, event: &str, payload: &str) -> Vec<u8> {
    let mut frame = open(4, 4, seq);
    text(&mut frame, event);
    text(&mut frame, payload);
    frame
}

/// `[5, label, resumed, last_id]`
pub(super) fn welcome(label: &str, resumed: bool, last_id: u64) -> Vec<u8> {
    let mut frame = Vec::new();
    let _ = encode::write_array_len(&mut frame, 4);
    let _ = encode::write_uint(&mut frame, 5);
    text(&mut frame, label);
    let _ = encode::write_bool(&mut frame, resumed);
    number(&mut frame, last_id);
    frame
}

/// `[6]`, the answer to a ping. It has no place in the page's sequence.
pub(super) fn pong() -> Vec<u8> {
    let mut frame = Vec::new();
    let _ = encode::write_array_len(&mut frame, 1);
    let _ = encode::write_uint(&mut frame, 6);
    frame
}

/// `[7, seq, last, bytes]`: a part of a frame too large to go at once. The page sees each
/// arrive, so a slow link is never taken for a dead one.
pub(super) fn piece(seq: u64, last: bool, part: &[u8]) -> Vec<u8> {
    let mut frame = open(4, 7, seq);
    let _ = encode::write_bool(&mut frame, last);
    bytes(&mut frame, part);
    frame
}
