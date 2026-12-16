//! Stable names for what is sampled, as layouts save them:
//! `class:device/quantity`.
//!
//! ```text
//! disk:wwid=eui.0025385b71b0a1c2/read-rate   a drive, by the id it carries
//! disk:dev=pci-0000:00:14.0/usbv2-2.3:1.0/scsi-0:0:0/busy   a drive with no id, by its place
//! disk:wwid=eui.0025385b71b0a1c2,part=1/busy   a partition, by its disk and its number
//! net:mac=a0:36:9f:12:34:56/rx-rate           an interface, by its permanent address
//! net:name=wg0/rx-rate                        a virtual interface, by its name
//! gpu:pci=0000:03:00.0/vram-used              a GPU, by its PCI slot
//! disk:total/read-rate                        the sum over the class's devices
//! disk:*/busy                                 a selector: this for each disk
//! ```
//!
//! The device is named by the strongest id it has ([`DeviceKey`]), and a
//! saved name finds its device again only by that same kind of id, never
//! by a guess ([`DeviceKey::matches`]). Every rule is in terms the kernel
//! defines, so a name works the same on any Linux system.
//!
//! A *selector* puts `*` for the device: "this quantity for each device of
//! the class", narrowed by a [`Filter`] and by devices the user unticked.
//! It follows devices as they come and go, and is what makes a layout
//! portable between machines.

mod key;
#[cfg(test)]
mod key_gpu_tests;
#[cfg(test)]
mod key_keyless_tests;
#[cfg(test)]
mod key_partition_tests;
#[cfg(test)]
mod key_tests;
mod present;
mod quantity;
mod selector;
#[cfg(test)]
mod selector_tests;
#[cfg(test)]
mod tests;

use std::fmt;
use std::str::FromStr;

pub use key::{DeviceKey, MacAddress};
pub use present::{Kind, Present};
pub use quantity::{Class, Quantity};
pub use selector::{Filter, Selector};

/// Which of a class's devices a name means.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Device {
    /// One device, by its key.
    One(DeviceKey),
    /// Each device: the name is a selector.
    Each,
    /// The sum over the devices of the class that are backed by hardware,
    /// as its [`Class::totals`] filter takes them: the whole disks, not
    /// partitions or the devices the kernel makes in software (loop, device
    /// mapper, md RAID, zram), whose I/O the disks under them count again;
    /// the physical interfaces, not loopback, bridges, tunnels or VPNs,
    /// whose traffic crosses a physical interface too. A device whose sort
    /// could not be read is left out. These are what the Disks and Network
    /// cards total.
    Total,
}

/// The stable name of a sensor, or of a selector over a class's devices.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SensorName {
    device: Device,
    quantity: Quantity,
}

/// Why a name could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    /// It is not `class:device/quantity`.
    #[error("not of the form class:device/quantity")]
    Form,
    /// Its class is not one this build knows.
    #[error("no such class of device")]
    Class,
    /// Its device is not a key this build knows (`wwid=`, `dev=`, …), `*`
    /// or `total`.
    #[error("no such device key")]
    Device,
    /// Its class reports no such quantity.
    #[error("no such quantity for this class")]
    Quantity,
    /// It names a total of a quantity that doesn't add up across devices.
    #[error("this quantity has no total")]
    NoTotal,
}

impl SensorName {
    /// The name of `quantity` of `device`, or `None` for a total of a
    /// quantity that has none.
    #[must_use]
    pub fn new(device: Device, quantity: Quantity) -> Option<Self> {
        let total_ok = device != Device::Total || quantity.has_total();
        total_ok.then_some(Self { device, quantity })
    }

    /// Its class of device.
    #[must_use]
    pub const fn class(&self) -> Class {
        self.quantity.class()
    }

    /// The device it names.
    #[must_use]
    pub const fn device(&self) -> &Device {
        &self.device
    }

    /// What it follows.
    #[must_use]
    pub const fn quantity(&self) -> Quantity {
        self.quantity
    }

    /// Whether it is a selector, `*` for the device.
    #[must_use]
    pub fn is_selector(&self) -> bool {
        self.device == Device::Each
    }
}

impl fmt::Display for SensorName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.class().id())?;
        match &self.device {
            Device::One(key) => write!(f, ":{key}")?,
            Device::Each => f.write_str(":*")?,
            Device::Total => f.write_str(":total")?,
        }
        write!(f, "/{}", self.quantity.id())
    }
}

impl FromStr for SensorName {
    type Err = NameError;

    /// Reads a name as [`Display`](fmt::Display) writes it. The class ends
    /// at the first `:`, and the quantity follows the last `/`, so a
    /// device's place may hold `/`.
    fn from_str(text: &str) -> Result<Self, NameError> {
        let (class, rest) = text.split_once(':').ok_or(NameError::Form)?;
        let (device, quantity) = rest.rsplit_once('/').ok_or(NameError::Form)?;
        let class = Class::from_id(class).ok_or(NameError::Class)?;
        let quantity = Quantity::of(class, quantity).ok_or(NameError::Quantity)?;
        let device = match device {
            "*" => Device::Each,
            "total" => Device::Total,
            key => Device::One(DeviceKey::parse(key).ok_or(NameError::Device)?),
        };
        Self::new(device, quantity).ok_or(NameError::NoTotal)
    }
}
