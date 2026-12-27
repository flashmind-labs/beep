//! Mobile simulators, emulators, and physical devices discovered across mesh nodes (`device/1`).

use anyhow::{Result, anyhow, bail};
use beep_mesh::PeerClient;
use beep_proto::node::device::{
    self, Button, Device, DeviceId, DeviceState, Frame, Input, MAX_SIDE, Platform, Reply, Request,
    TouchPhase,
};
use serde::{Deserialize, Serialize};
use std::{fmt, time::Duration};
use tokio::time::timeout;

pub(crate) const DEVICE_LIST_TIMEOUT: Duration = Duration::from_secs(10);
const DEVICE_POWER_TIMEOUT: Duration = Duration::from_secs(60);
const DEVICE_SHOT_TIMEOUT: Duration = Duration::from_secs(15);
const DEVICE_INPUT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_FRAME_SIDE: u32 = 1280;
const SWIPE_STEPS: u32 = 8;

/// Category of mobile target hosted on a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeviceKind {
    IosSimulator,
    AndroidEmulator,
    PhysicalDevice,
}

/// UI-ready summary of a simulator, emulator, or USB/ADB device on a mesh machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSummary {
    pub id: String,
    pub name: String,
    pub machine_id: String,
    pub machine_name: String,
    pub kind: DeviceKind,
    pub booted: bool,
    pub os_version: Option<String>,
}

/// Captured screen frame for a device viewer pane.
///
/// `png_bytes` holds the encoded frame image bytes (PNG or node JPEG stream payload).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceScreenFrame {
    pub device_id: String,
    pub width: u32,
    pub height: u32,
    pub png_bytes: Vec<u8>,
}

impl fmt::Debug for DeviceScreenFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceScreenFrame")
            .field("device_id", &self.device_id)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.png_bytes.len())
            .finish()
    }
}

/// Interactive power, capture, touch, or hardware-button action targeting a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeviceAction {
    Boot,
    Shutdown,
    Screenshot,
    Tap { x: f32, y: f32 },
    Swipe { x1: f32, y1: f32, x2: f32, y2: f32 },
    Text(String),
    PressHome,
    PressBack,
}

/// Valid 1x1 dark-slate RGBA PNG used for deterministic offline preview screenshots.
pub(crate) fn sample_preview_png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0x60,
        0x64, 0x62, 0x00, 0x00, 0x00, 0x0E, 0x00, 0x07, 0x5E, 0x2B, 0x19, 0x45, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

/// Converts a wire `beep_proto::node::device::Device` into a [`DeviceSummary`].
pub(crate) fn summary_from_wire(
    device: Device,
    machine_id: &str,
    machine_name: &str,
) -> DeviceSummary {
    let kind = if device.phone {
        DeviceKind::PhysicalDevice
    } else {
        match device.platform {
            Platform::Ios => DeviceKind::IosSimulator,
            Platform::Android => DeviceKind::AndroidEmulator,
        }
    };
    let booted = device.phone || device.state == DeviceState::On;
    let os_version = device
        .os
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    DeviceSummary {
        id: device.id.0,
        name: device.name,
        machine_id: machine_id.to_owned(),
        machine_name: machine_name.to_owned(),
        kind,
        booted,
        os_version,
    }
}

pub(crate) fn frame_from_wire(device_id: String, frame: Frame) -> DeviceScreenFrame {
    DeviceScreenFrame {
        device_id,
        width: frame.width,
        height: frame.height,
        png_bytes: frame.jpeg,
    }
}

/// Validates and normalizes a touch coordinate into `[0.0, 1.0]`.
///
/// Accepts unit fractions (`0.0..=1.0`) directly, or pixel coordinates (`> 1.0`) when the
/// current screen dimension `extent` is known.
pub(crate) fn normalize_coord(label: &str, coord: f32, extent: Option<u32>) -> Result<f32> {
    if !coord.is_finite() || coord < 0.0 {
        bail!("Invalid device coordinate {label}={coord}");
    }
    if coord <= 1.0 {
        return Ok(coord);
    }
    if let Some(ext) = extent.filter(|&e| e > 0) {
        return Ok((coord / (ext as f32)).clamp(0.0, 1.0));
    }
    bail!(
        "Device coordinate {label}={coord} exceeds 1.0 without a known screen dimension; pass unit fractions in 0.0..=1.0"
    )
}

/// Translates an interactive [`DeviceAction`] into wire `device/1` [`Input`] events.
pub(crate) fn inputs_for_action(
    action: DeviceAction,
    frame_dims: Option<(u32, u32)>,
) -> Result<Vec<Input>> {
    let (w, h) = match frame_dims {
        Some((width, height)) => (Some(width), Some(height)),
        None => (None, None),
    };

    match action {
        DeviceAction::Tap { x, y } => {
            let nx = normalize_coord("x", x, w)?;
            let ny = normalize_coord("y", y, h)?;
            Ok(vec![
                Input::Touch {
                    phase: TouchPhase::Down,
                    x: nx,
                    y: ny,
                },
                Input::Touch {
                    phase: TouchPhase::Up,
                    x: nx,
                    y: ny,
                },
            ])
        }
        DeviceAction::Swipe { x1, y1, x2, y2 } => {
            let nx1 = normalize_coord("x1", x1, w)?;
            let ny1 = normalize_coord("y1", y1, h)?;
            let nx2 = normalize_coord("x2", x2, w)?;
            let ny2 = normalize_coord("y2", y2, h)?;

            let mut seq = Vec::with_capacity((SWIPE_STEPS as usize) + 2);
            seq.push(Input::Touch {
                phase: TouchPhase::Down,
                x: nx1,
                y: ny1,
            });
            for step in 1..=SWIPE_STEPS {
                let t = (step as f32) / ((SWIPE_STEPS + 1) as f32);
                seq.push(Input::Touch {
                    phase: TouchPhase::Move,
                    x: nx1 + (nx2 - nx1) * t,
                    y: ny1 + (ny2 - ny1) * t,
                });
            }
            seq.push(Input::Touch {
                phase: TouchPhase::Up,
                x: nx2,
                y: ny2,
            });
            Ok(seq)
        }
        DeviceAction::Text(text) => {
            if text.is_empty() || text.len() > device::MAX_TEXT {
                bail!("Device text must contain 1 to {} bytes", device::MAX_TEXT);
            }
            Ok(vec![Input::Text { text }])
        }
        DeviceAction::PressHome => Ok(vec![Input::Button {
            button: Button::Home,
        }]),
        DeviceAction::PressBack => Ok(vec![Input::Button {
            button: Button::Back,
        }]),
        DeviceAction::Boot | DeviceAction::Shutdown | DeviceAction::Screenshot => Ok(Vec::new()),
    }
}

/// Queries `device/1` `Request::List` on `client`. Nodes that do not serve `device/1` return an
/// empty list cleanly.
pub(crate) async fn list_machine_devices(
    client: &PeerClient,
    machine_id: &str,
    machine_name: &str,
) -> Vec<DeviceSummary> {
    let ask = async {
        let (_tx, mut rx) = client
            .open_sending(device::PROTOCOL, &Request::List {})
            .await
            .ok()?;
        match rx.recv::<Reply>().await.ok()?? {
            Reply::Devices { devices } => Some(
                devices
                    .into_iter()
                    .map(|dev| summary_from_wire(dev, machine_id, machine_name))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        }
    };

    timeout(DEVICE_LIST_TIMEOUT, ask)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub(crate) async fn follow_screen(
    client: &PeerClient,
    device_id: String,
    frames: &tokio::sync::mpsc::Sender<Result<DeviceScreenFrame>>,
) -> Result<()> {
    let request = Request::Attach {
        id: DeviceId(device_id.clone()),
        max_side: DEFAULT_FRAME_SIDE.min(MAX_SIDE),
    };
    let (_input, mut rx) = client.open_sending(device::PROTOCOL, &request).await?;
    while let Some(reply) = rx.recv::<Reply>().await? {
        match reply {
            Reply::Frame(frame) => {
                if frames
                    .send(Ok(frame_from_wire(device_id.clone(), frame)))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            }
            Reply::Failed { reason } | Reply::Ended { reason } => bail!("{reason}"),
            _ => {}
        }
    }
    bail!("Device stream closed")
}

/// Runs `action` against `device_id` on `client` over `device/1`, returning any captured frame.
pub(crate) async fn execute_live_action(
    client: &PeerClient,
    device_id: &str,
    action: DeviceAction,
) -> Result<Option<DeviceScreenFrame>> {
    let id = DeviceId(device_id.to_owned());

    match action {
        DeviceAction::Boot => {
            call_power(client, Request::Boot { id }).await?;
            Ok(None)
        }
        DeviceAction::Shutdown => {
            call_power(client, Request::Shutdown { id }).await?;
            Ok(None)
        }
        DeviceAction::Screenshot => {
            let frame = capture_frame(client, id).await?;
            Ok(Some(frame_from_wire(device_id.to_owned(), frame)))
        }
        DeviceAction::Tap { .. }
        | DeviceAction::Swipe { .. }
        | DeviceAction::Text(_)
        | DeviceAction::PressHome
        | DeviceAction::PressBack => {
            let max_side = DEFAULT_FRAME_SIDE.min(MAX_SIDE);
            let (mut tx, mut rx) = client
                .open_sending(device::PROTOCOL, &Request::Attach { id, max_side })
                .await?;

            let first_frame = match timeout(DEVICE_SHOT_TIMEOUT, rx.recv::<Reply>()).await {
                Ok(Ok(Some(Reply::Frame(frame)))) => frame,
                Ok(Ok(Some(Reply::Failed { reason } | Reply::Ended { reason }))) => {
                    bail!("{reason}");
                }
                Ok(Ok(Some(other))) => bail!("Unexpected device reply: {other:?}"),
                Ok(Ok(None)) => bail!("Device closed screen stream before sending a frame"),
                Ok(Err(err)) => return Err(err),
                Err(_) => bail!("Timed out attaching to device screen"),
            };

            let inputs = inputs_for_action(action, Some((first_frame.width, first_frame.height)))?;
            for input in inputs {
                timeout(DEVICE_INPUT_TIMEOUT, tx.send(&Request::Input { input }))
                    .await
                    .map_err(|_| anyhow!("Timed out sending input to device"))??;
            }
            timeout(DEVICE_INPUT_TIMEOUT, tx.finish())
                .await
                .map_err(|_| anyhow!("Timed out finishing device input stream"))??;

            let mut latest_frame = first_frame;
            while let Ok(heard) = timeout(DEVICE_INPUT_TIMEOUT, rx.recv::<Reply>()).await {
                match heard {
                    Ok(Some(Reply::Frame(frame))) => latest_frame = frame,
                    Ok(Some(Reply::Failed { reason })) => bail!("{reason}"),
                    Ok(Some(Reply::Ended { .. })) | Ok(None) | Err(_) => break,
                    Ok(Some(_)) => {}
                }
            }

            Ok(Some(frame_from_wire(device_id.to_owned(), latest_frame)))
        }
    }
}

async fn call_power(client: &PeerClient, request: Request) -> Result<()> {
    let (_tx, mut rx) = client.open_sending(device::PROTOCOL, &request).await?;
    match timeout(DEVICE_POWER_TIMEOUT, rx.recv::<Reply>()).await {
        Ok(Ok(Some(Reply::Done {}))) => Ok(()),
        Ok(Ok(Some(Reply::Failed { reason } | Reply::Ended { reason }))) => bail!("{reason}"),
        Ok(Ok(Some(other))) => bail!("Unexpected device power reply: {other:?}"),
        Ok(Ok(None)) => bail!("Device stream closed without confirming power command"),
        Ok(Err(err)) => Err(err),
        Err(_) => bail!("Timed out waiting for device power command"),
    }
}

async fn capture_frame(client: &PeerClient, id: DeviceId) -> Result<Frame> {
    let max_side = DEFAULT_FRAME_SIDE.min(MAX_SIDE);
    let (_tx, mut rx) = client
        .open_sending(device::PROTOCOL, &Request::Attach { id, max_side })
        .await?;
    match timeout(DEVICE_SHOT_TIMEOUT, rx.recv::<Reply>()).await {
        Ok(Ok(Some(Reply::Frame(frame)))) => Ok(frame),
        Ok(Ok(Some(Reply::Failed { reason } | Reply::Ended { reason }))) => bail!("{reason}"),
        Ok(Ok(Some(other))) => bail!("Unexpected screenshot reply: {other:?}"),
        Ok(Ok(None)) => bail!("Device stream closed without returning a screenshot"),
        Ok(Err(err)) => Err(err),
        Err(_) => bail!("Timed out capturing device screenshot"),
    }
}

#[cfg(test)]
#[path = "tests/devices.rs"]
mod tests;
