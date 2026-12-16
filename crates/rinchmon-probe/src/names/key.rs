//! How a name says which device it means, and finding that device again.

use std::fmt::{self, Write as _};

use crate::disk::{Disk, DiskKind};
use crate::gpu::Gpu;
use crate::identity::{Carried, Identity};
use crate::net::{Interface, NetKind};

/// Which device a name means, by the strongest id the device had when the
/// name was made.
///
/// Strongest first: an id the device carries (`wwid`, `serial`, `mac`),
/// which follows it anywhere; its place (`dev`, its positions on its
/// buses; `pci`, a GPU's slot), which survives reboots and renames; and last the kernel's
/// name for it (`name`), only for a device with nothing better.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeviceKey {
    /// A disk's world wide identifier.
    Wwid(String),
    /// A disk's serial number, and its model when it reports one.
    Serial {
        /// The serial number.
        serial: String,
        /// The model.
        model: Option<String>,
    },
    /// An interface's permanent hardware address.
    Mac(String),
    /// The device's place: its positions on its buses, such as
    /// `pci-0000:00:17.0/ata-2/scsi-0:0:0` ([`place`](crate::place) says
    /// how it is built).
    Dev(String),
    /// A GPU's PCI slot (`0000:03:00.0`).
    Pci(String),
    /// The kernel's name for the device (`loop0`, `wg0`).
    Name(String),
}

/// A device present now, as names see it: the ids it offers, and what sort
/// of device it is, for a selector's filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Present<'a> {
    /// The id it carries, when it could be read.
    pub carried: Option<&'a Carried>,
    /// Its place, when it has one and it could be read.
    pub place: Option<&'a str>,
    /// Its PCI slot, for a GPU that is on PCI.
    pub pci_slot: Option<&'a str>,
    /// The kernel's name for it now.
    pub name: &'a str,
    /// What sort of device it is.
    pub kind: Kind,
}

/// What sort of device a present one is, as a selector's filter asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A whole disk backed by hardware.
    WholeDisk,
    /// A partition, or a disk the kernel makes in software.
    OtherDisk,
    /// An interface backed by hardware.
    PhysicalInterface,
    /// A virtual interface, or loopback.
    OtherInterface,
    /// A GPU.
    Gpu,
    /// A disk or interface whose sort could not be read.
    Unknown,
}

impl<'a> Present<'a> {
    /// A disk as names see it.
    #[must_use]
    pub fn disk(disk: &'a Disk) -> Self {
        let kind = match disk.kind {
            Ok(DiskKind::Disk) => Kind::WholeDisk,
            Ok(DiskKind::Partition | DiskKind::Virtual) => Kind::OtherDisk,
            Err(_) => Kind::Unknown,
        };
        Self::of(&disk.identity, None, &disk.stat.name, kind)
    }

    /// An interface as names see it.
    #[must_use]
    pub fn interface(interface: &'a Interface) -> Self {
        let kind = match interface.kind {
            Ok(NetKind::Physical) => Kind::PhysicalInterface,
            Ok(NetKind::Virtual | NetKind::Loopback) => Kind::OtherInterface,
            Err(_) => Kind::Unknown,
        };
        Self::of(&interface.identity, None, &interface.stat.name, kind)
    }

    /// A GPU as names see it: by its PCI slot, or else its card's name.
    #[must_use]
    pub fn gpu(gpu: &'a Gpu) -> Self {
        let slot = gpu.pci_slot().ok().flatten();
        Self::of(&Identity::NONE, slot, gpu.card(), Kind::Gpu)
    }

    fn of(identity: &'a Identity, pci_slot: Option<&'a str>, name: &'a str, kind: Kind) -> Self {
        Self {
            carried: identity
                .carried
                .as_ref()
                .and_then(|carried| carried.as_ref().ok()),
            place: identity
                .place
                .as_ref()
                .and_then(|place| place.as_deref().ok()),
            pci_slot,
            name,
            kind,
        }
    }

    /// The key a name made now would save it by: the strongest id it has.
    #[must_use]
    pub fn key(&self) -> DeviceKey {
        if let Some(carried) = self.carried {
            return match carried {
                Carried::Wwid(wwid) => DeviceKey::Wwid(wwid.clone()),
                Carried::Serial { model, serial } => DeviceKey::Serial {
                    serial: serial.clone(),
                    model: model.clone(),
                },
                Carried::Mac(mac) => DeviceKey::Mac(mac.clone()),
            };
        }
        if let Some(place) = self.place {
            DeviceKey::Dev(place.to_owned())
        } else if let Some(slot) = self.pci_slot {
            DeviceKey::Pci(slot.to_owned())
        } else {
            DeviceKey::Name(self.name.to_owned())
        }
    }
}

impl DeviceKey {
    /// Whether `device` is the one this key means: by the same kind of id
    /// alone, never another. A key saved by a drive's `wwid` never falls
    /// back to whatever has its old name now, since that could be another
    /// drive. A key by name matches only a device with nothing better, so
    /// that a name the kernel gives to a different device (`sda` on the
    /// next boot) is not taken for it.
    #[must_use]
    pub fn matches(&self, device: &Present<'_>) -> bool {
        match (self, device.carried) {
            (Self::Wwid(wwid), Some(Carried::Wwid(theirs))) => wwid == theirs,
            (Self::Mac(mac), Some(Carried::Mac(theirs))) => mac.eq_ignore_ascii_case(theirs),
            (
                Self::Serial { serial, model },
                Some(Carried::Serial {
                    serial: their_serial,
                    model: their_model,
                }),
            ) => serial == their_serial && model == their_model,
            (Self::Dev(place), _) => device.place == Some(place.as_str()),
            (Self::Pci(slot), _) => device.pci_slot == Some(slot.as_str()),
            (Self::Name(name), None) => {
                device.place.is_none() && device.pci_slot.is_none() && device.name == name
            }
            _ => false,
        }
    }

    /// The first of `devices` this key means, by its index.
    pub fn find<'a>(&self, devices: impl IntoIterator<Item = Present<'a>>) -> Option<usize> {
        devices.into_iter().position(|device| self.matches(&device))
    }

    /// Reads a key as a name writes it, between the class's `:` and the
    /// quantity's `/`: `kind=value`, and a serial's `,model=value`.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (kind, rest) = text.split_once('=')?;
        if kind == "serial" {
            let (serial, model) = match rest.split_once(",model=") {
                Some((serial, model)) => (serial, Some(unescape(model)?)),
                None => (rest, None),
            };
            let serial = unescape(serial)?;
            return (!serial.is_empty()).then_some(Self::Serial { serial, model });
        }
        let value = unescape(rest)?;
        if value.is_empty() {
            return None;
        }
        Some(match kind {
            "wwid" => Self::Wwid(value),
            "mac" => Self::Mac(value),
            "dev" => Self::Dev(value),
            "pci" => Self::Pci(value),
            "name" => Self::Name(value),
            _ => return None,
        })
    }
}

impl fmt::Display for DeviceKey {
    /// As a name writes it: `wwid=eui.0025385b71b0a1c2`,
    /// `serial=0x1a2b3c4d,model=SC32G`, `dev=pci-0000:00:1f.6`, and a
    /// `t10.` wwid, which holds spaces, as `wwid=t10.ATA%20%20%20%20%20WDC…`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, value) = match self {
            Self::Wwid(value) => ("wwid", value),
            Self::Serial { serial, model } => {
                f.write_str("serial=")?;
                escape(f, serial)?;
                if let Some(model) = model {
                    f.write_str(",model=")?;
                    escape(f, model)?;
                }
                return Ok(());
            }
            Self::Mac(value) => ("mac", value),
            Self::Dev(value) => ("dev", value),
            Self::Pci(value) => ("pci", value),
            Self::Name(value) => ("name", value),
        };
        f.write_str(kind)?;
        f.write_char('=')?;
        escape(f, value)
    }
}

/// Writes `value` with `%`, `,`, spaces and control characters as `%XX`,
/// so a value never ends early, keeps every space (a SCSI `t10.` wwid pads
/// its vendor and model with runs of them) and reads back as it was. A `/` stays: a name's
/// quantity follows its last `/`, and quantities have none.
fn escape(f: &mut fmt::Formatter<'_>, value: &str) -> fmt::Result {
    for c in value.chars() {
        if c == '%' || c == ',' || c == ' ' || c.is_ascii_control() {
            write!(f, "%{:02X}", u32::from(c))?;
        } else {
            f.write_char(c)?;
        }
    }
    Ok(())
}

/// Reads back what [`escape`] wrote; `None` for a `%` not followed by two
/// hex digits, or a value holding a `,` as itself.
fn unescape(text: &str) -> Option<String> {
    let mut value = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                let high = chars.next()?.to_digit(16)?;
                let low = chars.next()?.to_digit(16)?;
                value.push(char::from_u32(high * 16 + low)?);
            }
            ',' => return None,
            c => value.push(c),
        }
    }
    Some(value)
}
