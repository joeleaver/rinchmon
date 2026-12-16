//! A device present now as names see it: the ids it offers to be saved
//! and found by, and what sort of device it is.

use crate::disk::{Disk, DiskKind};
use crate::error::Unavailable;
use crate::gpu::Gpu;
use crate::identity::{Carried, Identity};
use crate::net::{Interface, NetKind};
use crate::partition::Partition;

use super::{DeviceKey, MacAddress};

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
    /// The id it carries when another present device carries it too
    /// ([`Identity::shared`]): neither is saved or found by it. What tells
    /// a saved name why it finds neither ([`DeviceKey::shares`]).
    pub shared_carried: Option<&'a Carried>,
    /// Its place when another present device is there too: neither is
    /// saved or found by it.
    pub shared_place: Option<&'a str>,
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
        let carried_read = identity
            .carried
            .as_ref()
            .and_then(|read| read.as_ref().ok());
        let place_read = identity
            .place
            .as_ref()
            .and_then(|read| read.as_deref().ok());
        Self {
            carried,
            place: identity.unique_place(),
            shared_carried: carried_read.filter(|_| identity.shared.carried),
            shared_place: place_read.filter(|_| identity.shared.place),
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
