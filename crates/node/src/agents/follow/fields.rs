//! The changed fields of a session's details, cut from their compact
//! encoding, so a changed token count does not send the plan again.

use anyhow::{Context, Result};
use beep_proto::node::agent::{FieldPatch, SessionSource};
use serde::{Deserialize, de::IgnoredAny};

/// The position of `state` in `SessionInfo`.
const STATE: usize = 5;

/// The fields of `new` that differ from `old`; `None` when the variant or a
/// field count differs, so only the whole source says it.
pub(super) fn patches(old: &SessionSource, new: &SessionSource) -> Result<Option<Vec<FieldPatch>>> {
    let owned = matches!(new, SessionSource::Owned(_));
    let old = rmp_serde::to_vec(old).context("encoding the session")?;
    let new = rmp_serde::to_vec(new).context("encoding the session")?;
    let (old_variant, old) = variant(&old)?;
    let (new_variant, new) = variant(&new)?;

    if old_variant != new_variant {
        return Ok(None);
    }

    let (old, new) = (items(old)?, items(new)?);

    if old.len() != new.len() {
        return Ok(None);
    }

    let mut patches = Vec::new();

    for (at, (old, new)) in old.into_iter().zip(new).enumerate() {
        if old == new {
            continue;
        }

        let position = u16::try_from(at)?;

        if owned && at == STATE {
            let (old, new) = (items(old)?, items(new)?);

            if old.len() != new.len() {
                return Ok(None);
            }

            for (sub, (old, new)) in old.into_iter().zip(new).enumerate() {
                if old != new {
                    patches.push(FieldPatch {
                        path: vec![position, u16::try_from(sub)?],
                        value: new.to_vec(),
                    });
                }
            }
        } else {
            patches.push(FieldPatch {
                path: vec![position],
                value: new.to_vec(),
            });
        }
    }

    Ok(Some(patches))
}

/// The next value of `rest`, still encoded.
fn value<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8]> {
    let from = *rest;
    IgnoredAny::deserialize(&mut rmp_serde::Deserializer::new(&mut *rest))
        .context("reading an encoded field")?;
    from.get(..from.len() - rest.len())
        .context("an encoded field is cut short")
}

/// An encoded enum's variant and its payload.
fn variant(mut bytes: &[u8]) -> Result<(&[u8], &[u8])> {
    rmp::decode::read_map_len(&mut bytes).context("reading the variant")?;
    let name = value(&mut bytes)?;
    Ok((name, bytes))
}

/// The fields of an encoded struct.
fn items(mut bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let len = rmp::decode::read_array_len(&mut bytes).context("reading the fields")?;
    (0..len).map(|_| value(&mut bytes)).collect()
}
