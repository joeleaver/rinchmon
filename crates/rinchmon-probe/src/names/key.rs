//! How a name says which device it means, and finding that device again.

use std::fmt::{self, Write as _};

use crate::identity::Carried;

use super::Present;

/// Which device a name means, by the strongest id the device had when the
/// name was made.
///
/// Strongest first: an id the device carries (`wwid`, `serial`, `mac`),
/// which follows it anywhere; its place (`dev`, its positions on its
/// buses; `pci`, a GPU's slot), which survives reboots and renames; and
/// last the kernel's name for it (`name`). Each device is saved by the
/// strongest of its keys that no other present device has
/// ([`Identity::tier`](crate::identity::Identity::tier)): two identical USB sticks in two ports by their
/// places.
///
/// A name is a key only where it says which device it is:
///
/// - a disk no device backs, one with no `device` link (zram, loop, nbd,
///   md, device mapper): the kernel makes it in software, under the name
///   it was made with;
/// - an interface with no id or place of its own: made in software
///   (`wg0`), or sharing both with another (`mon0` made on `wlp2s0`).
///   Its name is the admin's or udev's predictable one, not the order
///   devices are found in;
/// - a GPU no device backs, one with no `device` link (vkms): a driver
///   makes it in software, and its card's name (`card0`) is the only one
///   it has.
///
/// A GPU backed by a device with no PCI slot (a system on a chip's v3d
/// and vc4, a USB display adapter) has no key: its card's number follows
/// the order drivers load in, and two such cards can swap from one boot
/// to the next. A disk backed by hardware with neither a unique carried id nor a
/// unique place (SAS without a `wwid`, Xen's and Hyper-V's disks, a place
/// two disks share) has no key at all: its name (`sda`) follows the order
/// disks are found in, and a key by it could mean another drive on the
/// next boot. A partition is its disk's key and its number on that disk
/// (`,part=1`), never its own kernel name, and has no key when its disk
/// has none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeviceKey {
    /// A disk's world wide identifier.
    Wwid(String),
    /// A disk's serial number, and its model when it reports one. Cheap
    /// identical USB sticks can report the same serial and model: the
    /// probe then marks it [`shared`](crate::identity::Identity::shared), so neither is
    /// saved by it (each is by its place), and a key already saved by it
    /// finds neither ([`DeviceKey::find`]): picking one would be a guess.
    Serial {
        /// The serial number.
        serial: String,
        /// The model.
        model: Option<String>,
    },
    /// An interface's permanent hardware address.
    Mac(MacAddress),
    /// The device's place: its positions on its buses, such as
    /// `pci-0000:00:17.0/ata-2/scsi-0:0:0` ([`place`](crate::place) says
    /// how it is built).
    Dev(String),
    /// A GPU's PCI slot (`0000:03:00.0`).
    Pci(String),
    /// The kernel's name for the device (`loop0`, `wg0`, `card0`): only
    /// for a disk or GPU no device backs, or an interface.
    Name(String),
    /// A partition: the key of the disk it is on, and its number there
    /// ([`Partition::number`](crate::partition::Partition::number)), such as `wwid=eui.0025385b71b0a1c2,part=1`.
    Partition {
        /// The disk's key, which is never a partition's.
        disk: Box<DeviceKey>,
        /// Its number on the disk, from 1.
        number: u32,
    },
}

/// A permanent hardware address, in lowercase whatever case it was given
/// in, so that keys equal as [`DeviceKey::matches`] sees them are equal
/// as values and hash alike.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MacAddress(String);

impl MacAddress {
    /// The address `address`, in lowercase.
    #[must_use]
    pub fn new(address: &str) -> Self {
        Self(address.to_ascii_lowercase())
    }

    /// The address, in lowercase.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl DeviceKey {
    /// Whether `device` is the one this key means: by the same kind of id
    /// alone, never another. A key saved by a drive's `wwid` never falls
    /// back to whatever has its old name now, since that could be another
    /// drive. A key by name matches only a device with nothing better, so
    /// that a name the kernel gives to a different device (`sda` on the
    /// next boot) is not taken for it. A partition's key matches only a
    /// partition of that number on the disk its key means, so never the
    /// disk itself or another disk's partition; a disk's key never
    /// matches a partition. A [`keyless`](Present::keyless) device is
    /// matched by nothing.
    #[must_use]
    pub fn matches(&self, device: &Present<'_>) -> bool {
        if device.keyless {
            return false;
        }
        match (self, device.partition) {
            (Self::Partition { disk, number }, Some(theirs)) => {
                *number == theirs && disk.matches_whole(device)
            }
            (Self::Partition { .. }, None) | (_, Some(_)) => false,
            (_, None) => self.matches_whole(device),
        }
    }

    /// Whether `device` has this key, but shares it with another present
    /// device, so that the key finds neither ([`find`](Self::find)): a
    /// place `mon0` shares with `wlp2s0`, a serial two identical sticks
    /// report. A key by a PCI slot or a name is never shared.
    #[must_use]
    pub fn shares(&self, device: &Present<'_>) -> bool {
        match (self, device.partition) {
            (Self::Partition { disk, number }, Some(theirs)) => {
                *number == theirs && disk.shares_whole(device)
            }
            (Self::Partition { .. }, None) | (_, Some(_)) => false,
            (_, None) => self.shares_whole(device),
        }
    }

    /// Whether `device` shares this key, a whole device's.
    fn shares_whole(&self, device: &Present<'_>) -> bool {
        match (self, device.shared_carried) {
            (Self::Wwid(wwid), Some(Carried::Wwid(theirs))) => wwid == theirs,
            (Self::Mac(mac), Some(Carried::Mac(theirs))) => {
                mac.as_str().eq_ignore_ascii_case(theirs)
            }
            (
                Self::Serial { serial, model },
                Some(Carried::Serial {
                    serial: their_serial,
                    model: their_model,
                }),
            ) => serial == their_serial && model == their_model,
            (Self::Dev(place), _) => device.shared_place == Some(place.as_str()),
            _ => false,
        }
    }

    /// Whether this key, a whole device's, means `device`'s ids.
    fn matches_whole(&self, device: &Present<'_>) -> bool {
        match (self, device.carried) {
            (Self::Wwid(wwid), Some(Carried::Wwid(theirs))) => wwid == theirs,
            (Self::Mac(mac), Some(Carried::Mac(theirs))) => {
                mac.as_str().eq_ignore_ascii_case(theirs)
            }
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

    /// The one of `devices` this key means, by its index: `None` when
    /// none is, or more than one is, since picking one of two would be a
    /// guess. The probe sets aside an id or place two present devices
    /// share ([`Identity::shared`](crate::identity::Identity::shared)), so a key made from either finds
    /// neither, and each is found by its next key instead.
    pub fn find<'a>(&self, devices: impl IntoIterator<Item = Present<'a>>) -> Option<usize> {
        let mut found = None;
        for (at, device) in devices.into_iter().enumerate() {
            if self.matches(&device) {
                if found.is_some() {
                    return None;
                }
                found = Some(at);
            }
        }
        found
    }

    /// Reads a key as a name writes it, between the class's `:` and the
    /// quantity's `/`: `kind=value`, a serial's `,model=value`, and a
    /// partition's `,part=number` after its disk's key. A value never
    /// holds a `,` (it is escaped), so the last `,` before `part=` is
    /// where a partition's number starts. What [`Display`](fmt::Display)
    /// writes reads back as the same key; `None` for text that is no key.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if let Some((disk, digits)) = text
            .rsplit_once(',')
            .and_then(|(disk, part)| Some((disk, part.strip_prefix("part=")?)))
        {
            // Only the number as it is written: no sign, no leading zero.
            let number: u32 = digits.parse().ok()?;
            if number == 0 || number.to_string() != digits {
                return None;
            }
            return Some(Self::Partition {
                disk: Box::new(Self::parse_whole(disk)?),
                number,
            });
        }
        Self::parse_whole(text)
    }

    /// Reads a whole device's key: `kind=value`, and a serial's
    /// `,model=value`.
    fn parse_whole(text: &str) -> Option<Self> {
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
            "mac" => Self::Mac(MacAddress::new(&value)),
            "dev" => Self::Dev(value),
            "pci" => Self::Pci(value),
            "name" => Self::Name(value),
            _ => return None,
        })
    }
}

impl fmt::Display for DeviceKey {
    /// As a name writes it: `wwid=eui.0025385b71b0a1c2`,
    /// `serial=0x1a2b3c4d,model=SC32G`, `dev=pci-0000:00:1f.6`, a
    /// `t10.` wwid, which holds spaces, as `wwid=t10.ATA%20%20%20%20%20WDC…`,
    /// and a partition as `wwid=eui.0025385b71b0a1c2,part=1`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, value) = match self {
            Self::Partition { disk, number } => return write!(f, "{disk},part={number}"),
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
            Self::Mac(value) => ("mac", &value.0),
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
