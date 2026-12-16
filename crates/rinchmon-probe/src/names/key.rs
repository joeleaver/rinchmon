//! How a name says which device it means, and finding that device again.

use std::fmt::{self, Write as _};

use crate::disk::{Disk, DiskKind};
use crate::error::Unavailable;
use crate::gpu::Gpu;
use crate::identity::{Carried, Identity};
use crate::net::{Interface, NetKind};
use crate::partition::Partition;

/// Which device a name means, by the strongest id the device had when the
/// name was made.
///
/// Strongest first: an id the device carries (`wwid`, `serial`, `mac`),
/// which follows it anywhere; its place (`dev`, its positions on its
/// buses; `pci`, a GPU's slot), which survives reboots and renames; and
/// last the kernel's name for it (`name`). Each device is saved by the
/// strongest of its keys that no other present device has
/// ([`Identity::tier`]): two identical USB sticks in two ports by their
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
    /// probe then marks it [`shared`](Identity::shared), so neither is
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
    /// ([`Partition::number`]), such as `wwid=eui.0025385b71b0a1c2,part=1`.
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

/// A device present now, as names see it: the ids it offers, and what sort
/// of device it is, for a selector's filter. A partition offers its disk's
/// ids and name, with its own number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Present<'a> {
    /// The id it carries, when it could be read and no other present
    /// device carries it ([`Identity::unique_carried`]).
    pub carried: Option<&'a Carried>,
    /// Its place, when it has one, it could be read and no other present
    /// device is there ([`Identity::unique_place`]).
    pub place: Option<&'a str>,
    /// Its PCI slot, for a GPU that is on PCI.
    pub pci_slot: Option<&'a str>,
    /// The kernel's name for it now; for a partition, its disk's.
    pub name: &'a str,
    /// For a partition, its number on its disk.
    pub partition: Option<u32>,
    /// Whether nothing may name it. Either its strongest key is not
    /// known: its sort (a disk's or interface's) or a GPU's PCI slot or
    /// `device` link could not be read, its carried id could not be, or
    /// its place could not be and it carries no id of its own. Or it is a
    /// disk backed by hardware with neither a unique carried id nor a
    /// unique place, or a partition of such a disk, or one whose disk or
    /// number is not known, or a GPU backed by a device with no PCI slot. It is then saved by no key and found by none,
    /// though a selector (`disk:*/busy`) still takes it in.
    pub keyless: bool,
    /// What sort of device it is.
    pub kind: Kind,
}

/// What sort of device a present one is, as a selector's filter asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A whole disk backed by hardware.
    WholeDisk,
    /// A partition, a disk the kernel makes in software, or one it hides
    /// (a multipath path).
    OtherDisk,
    /// An interface backed by hardware.
    PhysicalInterface,
    /// A virtual interface, or loopback.
    OtherInterface,
    /// A GPU.
    Gpu,
    /// A disk or interface whose sort could not be read: it is
    /// [`keyless`](Present::keyless).
    Unknown,
}

impl<'a> Present<'a> {
    /// A disk as names see it. A whole disk is one the probe calls
    /// [`DiskKind::Disk`], which takes in an eMMC's boot areas
    /// (`mmcblk0boot0`): each is a block device of its own, with its own
    /// I/O, as the Disks card shows them. One whose sort could not be
    /// read has no key: what it is, and so which of its keys it is saved
    /// by, is not known.
    #[must_use]
    pub fn disk(disk: &'a Disk) -> Self {
        let kind = match disk.kind {
            Ok(DiskKind::Disk) => Kind::WholeDisk,
            Ok(DiskKind::Partition | DiskKind::Virtual | DiskKind::Hidden) => Kind::OtherDisk,
            Err(_) => Kind::Unknown,
        };
        match &disk.partition {
            Some(partition) => Self::partition(partition, &disk.stat.name, kind),
            None => Self::whole_disk(&disk.identity, disk.kind, &disk.stat.name, kind),
        }
    }

    /// A whole disk, `name`, of the sort `sort`, by `identity`. Its name
    /// is a key only when no device backs it ([`DiskKind::Virtual`]: no
    /// `device` link, `device_add_class_symlinks` in `drivers/base/
    /// core.c`), since the kernel makes it under the name it was made
    /// with (`loop0`, `zram0`, `md0`, `dm-0`, `nbd0`). One backed by
    /// hardware, a hidden multipath path among them, is named as it is
    /// found: with neither a unique carried id nor a unique place it has
    /// no key. So too one whose sort could not be read.
    fn whole_disk(
        identity: &'a Identity,
        sort: Result<DiskKind, Unavailable>,
        name: &'a str,
        kind: Kind,
    ) -> Self {
        let mut present = Self::of(identity, None, name, kind);
        let named = present.carried.is_none() && present.place.is_none();
        if named && sort != Ok(DiskKind::Virtual) {
            present.keyless = true;
        }
        present
    }

    /// A partition, `name`, as names see it: its disk's ids and name, and
    /// its number, with the key its disk has
    /// ([`whole_disk`](Self::whole_disk)): none when its disk has none.
    fn partition(partition: &'a Partition, name: &'a str, kind: Kind) -> Self {
        let number = partition.number.as_ref().ok().copied();
        let (Some(number), Some(disk)) = (number, partition.disk.as_ref()) else {
            return Self {
                keyless: true,
                ..Self::of(&Identity::NONE, None, name, kind)
            };
        };
        let mut present = Self::whole_disk(&disk.identity, disk.kind, &disk.name, kind);
        present.partition = Some(number);
        present
    }

    /// An interface as names see it. One whose sort could not be read has
    /// no key, never its name: were it physical, its permanent address or
    /// place would be its key once the read works.
    #[must_use]
    pub fn interface(interface: &'a Interface) -> Self {
        let kind = match interface.kind {
            Ok(NetKind::Physical) => Kind::PhysicalInterface,
            Ok(NetKind::Virtual | NetKind::Loopback) => Kind::OtherInterface,
            Err(_) => Kind::Unknown,
        };
        let mut present = Self::of(&interface.identity, None, &interface.stat.name, kind);
        if interface.kind.is_err() {
            present.keyless = true;
        }
        present
    }

    /// A GPU as names see it: by its PCI slot, or, when no device backs
    /// it, its card's name.
    ///
    /// A GPU has a slot ([`Gpu::pci_slot`]) when its device is on PCI,
    /// or is a virtio device carried by a PCI function (virtio-gpu in a
    /// virtual machine), whose slot it then has. One with no `device` link
    /// ([`Gpu::has_device`]) is made by a driver in software (vkms), so
    /// its card's name is its key, as a disk's is for one no device backs.
    /// One backed by a device on another bus (a system on a chip's v3d
    /// and vc4, a USB display adapter, virtio-gpu on virtio-mmio) has no
    /// key: its card's number follows the order drivers load in, so two
    /// such cards can swap, and a USB adapter's nearest PCI ancestor is
    /// its USB controller, which every adapter on it shares. When its
    /// `device` link, `device/uevent` or the links that say its bus could
    /// not be read, its slot is not known and it has no key either: its
    /// slot would be its key once the read works.
    #[must_use]
    pub fn gpu(gpu: &'a Gpu) -> Self {
        let (slot, keyless) = match (gpu.pci_slot(), gpu.has_device()) {
            (Ok(Some(slot)), _) => (Some(slot), false),
            (Ok(None), Ok(false)) => (None, false),
            (Ok(None), Ok(true)) | (Err(_), _) | (_, Err(_)) => (None, true),
        };
        Self {
            keyless,
            ..Self::of(&Identity::NONE, slot, gpu.card(), Kind::Gpu)
        }
    }

    /// A device by `identity`: an id or place another present device
    /// has is none, so it falls to the next ([`Identity::tier`]). One that
    /// could not be read leaves it keyless when nothing stronger tells it
    /// apart: a carried id that failed, or a place that failed on a device
    /// with no carried id of its own, since a weaker key would not be the
    /// one it is saved by once the read works. A failed read is only a
    /// real error: a device with no `device` link is made in software, and
    /// has no place to fail.
    fn of(identity: &'a Identity, pci_slot: Option<&'a str>, name: &'a str, kind: Kind) -> Self {
        let carried = identity.unique_carried();
        let unread = matches!(identity.carried, Some(Err(_)))
            || (carried.is_none() && matches!(identity.place, Some(Err(_))));
        Self {
            carried,
            place: identity.unique_place(),
            pci_slot,
            name,
            partition: None,
            keyless: unread,
            kind,
        }
    }

    /// The key a name made now would save it by: the strongest id it has,
    /// and for a partition its number; `None` when it is
    /// [`keyless`](Self::keyless).
    #[must_use]
    pub fn key(&self) -> Option<DeviceKey> {
        if self.keyless {
            return None;
        }
        let key = if let Some(carried) = self.carried {
            match carried {
                Carried::Wwid(wwid) => DeviceKey::Wwid(wwid.clone()),
                Carried::Serial { model, serial } => DeviceKey::Serial {
                    serial: serial.clone(),
                    model: model.clone(),
                },
                Carried::Mac(mac) => DeviceKey::Mac(MacAddress::new(mac)),
            }
        } else if let Some(place) = self.place {
            DeviceKey::Dev(place.to_owned())
        } else if let Some(slot) = self.pci_slot {
            DeviceKey::Pci(slot.to_owned())
        } else {
            DeviceKey::Name(self.name.to_owned())
        };
        Some(match self.partition {
            Some(number) => DeviceKey::Partition {
                disk: Box::new(key),
                number,
            },
            None => key,
        })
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
    /// share ([`Identity::shared`]), so a key made from either finds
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
    /// where a partition's number starts.
    pub(super) fn parse(text: &str) -> Option<Self> {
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
