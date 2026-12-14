//! Device classification for inventories, separate from signed membership roles.

use crate::{DeviceKind, DeviceStatus, Mesh};

/// A member as machine inventories describe it. Phones and companions do not
/// host sessions or files.
#[derive(Clone, Debug, strum::Display, strum::IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum Device {
    Node(DeviceStatus),
    Desktop(DeviceStatus),
    Phone(DeviceStatus),
    Companion(DeviceStatus),
}

impl AsRef<DeviceStatus> for Device {
    fn as_ref(&self) -> &DeviceStatus {
        match self {
            Self::Node(status)
            | Self::Desktop(status)
            | Self::Phone(status)
            | Self::Companion(status) => status,
        }
    }
}

impl From<Device> for DeviceStatus {
    fn from(device: Device) -> Self {
        match device {
            Device::Node(status)
            | Device::Desktop(status)
            | Device::Phone(status)
            | Device::Companion(status) => status,
        }
    }
}

impl Mesh {
    /// Every member, classified without changing the signed membership record.
    pub fn inventory(&self) -> Vec<Device> {
        self.machines()
            .into_iter()
            .map(|status| {
                if self.is_observer(status.device.id) && !self.is_desktop_observer(status.device.id)
                {
                    match status.device.kind {
                        DeviceKind::Node => Device::Companion(status),
                        DeviceKind::Desktop => Device::Phone(status),
                    }
                } else {
                    match status.device.kind {
                        DeviceKind::Node => Device::Node(status),
                        DeviceKind::Desktop => Device::Desktop(status),
                    }
                }
            })
            .collect()
    }
}
