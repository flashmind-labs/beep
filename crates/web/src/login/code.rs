//! The authenticator app's secret: its codes, and the address and picture that add it.

use anyhow::{Context, Result};
use qrcode::{QrCode, render::svg};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use totp_rs::{Builder, Totp};

const SECRET_BYTES: usize = 20;
/// The seconds a code belongs to, and how many steps around now one is taken.
const STEP: u64 = 30;
const SKEW: u64 = 1;

/// The step of `time`.
pub(super) fn step_at(time: u64) -> u64 {
    time / STEP
}

/// Whether `step` lies further ahead of `time` than any code taken then could.
pub(super) fn ahead(step: u64, time: u64) -> bool {
    step > step_at(time) + SKEW
}

/// What a person adds to their authenticator app.
pub struct Enrollment {
    /// The `otpauth://` address.
    pub uri: SecretString,
    /// The address as a QR code.
    pub svg: SecretString,
}

pub(super) fn new_secret() -> SecretSlice<u8> {
    rand::random::<[u8; SECRET_BYTES]>().to_vec().into()
}

fn totp(secret: &SecretSlice<u8>) -> Result<Totp> {
    Builder::new()
        .with_secret(secret.expose_secret().to_vec())
        .with_issuer(Some("Beep"))
        .with_account_name("owner")
        .build()
        .context("reading the authenticator secret")
}

pub(super) fn enrollment(secret: &SecretSlice<u8>) -> Result<Enrollment> {
    let uri = totp(secret)?.to_url().context("making the address")?;
    let svg = QrCode::new(&uri)
        .context("making the QR code")?
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .build();

    Ok(Enrollment {
        uri: uri.into(),
        svg: svg.into(),
    })
}

/// The time step `code` belongs to, `None` when it is not a code at `time`.
pub(super) fn step(secret: &SecretSlice<u8>, code: &str, time: u64) -> Result<Option<u64>> {
    Ok(totp(secret)?.check(code.trim(), time))
}

/// The code an app shows at `time`, for tests.
pub fn at(secret: &[u8], time: u64) -> Result<String> {
    Ok(totp(&secret.to_vec().into())?.generate(time).to_string())
}
