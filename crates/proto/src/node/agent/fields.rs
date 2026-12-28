//! Walking the compact encoding of a session's source, which `FieldPatch`
//! changes. It works on the bytes, so fields a newer node added survive.

use super::FieldPatch;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, de::IgnoredAny};

/// The next value of `rest`, still encoded.
pub fn value<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8]> {
    let from = *rest;
    IgnoredAny::deserialize(&mut rmp_serde::Deserializer::new(&mut *rest))
        .context("reading an encoded field")?;
    from.get(..from.len() - rest.len())
        .context("an encoded field is cut short")
}

/// An encoded enum's variant and its payload.
pub fn variant(mut bytes: &[u8]) -> Result<(&[u8], &[u8])> {
    let len = rmp::decode::read_map_len(&mut bytes).context("reading the variant")?;
    ensure!(len == 1, "not a variant");
    let name = value(&mut bytes)?;
    Ok((name, bytes))
}

/// The fields of an encoded struct.
pub fn items(mut bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let len = rmp::decode::read_array_len(&mut bytes).context("reading the fields")?;
    (0..len).map(|_| value(&mut bytes)).collect()
}

/// The encoded source a `SessionUpdate` frame holds: that of a snapshot, a
/// delta, or a patch that sends it whole.
pub fn source_in(frame: &[u8]) -> Result<Option<&[u8]>> {
    // A variant with no payload is a string.
    let mut marker = frame;

    if rmp::decode::read_map_len(&mut marker).is_err() {
        return Ok(None);
    }

    let (name, payload) = variant(frame)?;
    let (name, _) = rmp::decode::read_str_from_slice(name)
        .map_err(|_| anyhow::anyhow!("reading the variant's name"))?;

    if !matches!(name, "Snapshot" | "Delta" | "Patch") {
        return Ok(None);
    }

    let mut rest = payload;
    let len = rmp::decode::read_array_len(&mut rest).context("reading the update")?;
    ensure!(len > 0, "an update with no fields");
    let source = value(&mut rest)?;

    Ok((source != [rmp::Marker::Null.to_u8()]).then_some(source))
}

fn array(items: &[Vec<u8>]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    rmp::encode::write_array_len(&mut out, u32::try_from(items.len())?)
        .context("encoding the fields")?;
    out.extend(items.iter().flatten());
    Ok(out)
}

fn owned(bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    Ok(items(bytes)?.into_iter().map(<[u8]>::to_vec).collect())
}

fn set(fields: &mut [Vec<u8>], at: u16, value: Vec<u8>) -> Result<()> {
    let field = fields
        .get_mut(usize::from(at))
        .context("a patched field is not there")?;
    *field = value;
    Ok(())
}

/// `source`, an encoded `SessionSource`, with `patches` made to it.
pub fn apply(source: &[u8], patches: &[FieldPatch]) -> Result<Vec<u8>> {
    let (name, payload) = variant(source)?;
    let mut fields = owned(payload)?;

    for patch in patches {
        let mut one = patch.value.as_slice();
        value(&mut one)?;
        ensure!(one.is_empty(), "a patched field holds more than one value");

        match patch.path[..] {
            [at] => set(&mut fields, at, patch.value.clone())?,
            [at, sub] => {
                let field = fields
                    .get(usize::from(at))
                    .context("a patched field is not there")?;
                let mut inner = owned(field)?;
                set(&mut inner, sub, patch.value.clone())?;
                set(&mut fields, at, array(&inner)?)?;
            }
            _ => bail!("a patched field's path has {} steps", patch.path.len()),
        }
    }

    let mut out = Vec::new();
    rmp::encode::write_map_len(&mut out, 1).context("encoding the variant")?;
    out.extend_from_slice(name);
    out.extend(array(&fields)?);
    Ok(out)
}
