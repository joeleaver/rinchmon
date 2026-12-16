//! What an interface is, from its `/sys/class/net` entry: its kind, its
//! identity and its state, read when it appears and on each sample.

use std::path::{Path, PathBuf};

use crate::error::Unavailable;
use crate::handle::Handle;
use crate::identity::Identity;
use crate::place::DeviceTree;
use crate::sysfs;

use super::NetStat;

/// The hardware type `/sys/class/net/<if>/type` gives a loopback device
/// (`ARPHRD_LOOPBACK`).
const ARPHRD_LOOPBACK: u32 = 772;

/// What a field read on each sample holds before the first sample.
const NOT_READ: Unavailable = Unavailable::Unreadable(std::io::ErrorKind::NotFound);

/// What sort of interface it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetKind {
    /// The loopback interface.
    Loopback,
    /// Backed by hardware: an Ethernet port, a wireless card, a USB
    /// adapter.
    Physical,
    /// Made in software: a bridge, a veth pair, a tunnel, a VPN, a VLAN.
    /// Its traffic usually crosses a physical interface too, where it is
    /// counted again.
    Virtual,
}

/// An interface's operational state (RFC 2863), from
/// `/sys/class/net/<if>/operstate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperState {
    /// Passing traffic.
    Up,
    /// Not passing traffic: no carrier, or switched off.
    Down,
    /// Waiting for something outside it (802.1X authentication, say).
    Dormant,
    /// Down because a device below it is.
    LowerLayerDown,
    /// Missing a component (hardware removed).
    NotPresent,
    /// In a test mode.
    Testing,
    /// The driver does not say. The loopback interface and many virtual
    /// ones always report this.
    Unknown,
}

impl OperState {
    /// Parses the contents of an `operstate` file.
    fn parse(text: &str) -> Option<Self> {
        Some(match text.trim() {
            "up" => Self::Up,
            "down" => Self::Down,
            "dormant" => Self::Dormant,
            "lowerlayerdown" => Self::LowerLayerDown,
            "notpresent" => Self::NotPresent,
            "testing" => Self::Testing,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}

/// A network interface: what it is, its state, and its counters.
///
/// What comes from its own `/sys/class/net` entry can fail on its own (the
/// interface went away since `/proc/net/dev` was read, say): such a field
/// is an [`Unavailable`], and its line of `/proc/net/dev` and its other
/// fields are as usual. Its kind is read when it appears, and again when
/// its index changes, and kept in between even when that read failed:
/// reading it again on every sample would allocate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    /// Its line of `/proc/net/dev`.
    pub stat: NetStat,
    /// What sort of interface it is, found when it appeared.
    pub kind: Result<NetKind, Unavailable>,
    /// The kernel's index for it at the last sample. An interface deleted
    /// and made again under the same name (a VPN's `tun0` reconnecting)
    /// gets a new index and restarts its counters, so pair two samples by
    /// name and index before taking rates, and take none across a sample
    /// whose index is unavailable.
    pub ifindex: Result<u32, Unavailable>,
    /// Its state at the last sample.
    pub state: Result<OperState, Unavailable>,
    /// Its link speed at the last sample, in megabits a second, from
    /// `/sys/class/net/<if>/speed`. `None` when the driver reports none:
    /// the interface is not [up](Self::is_up) (it is not read then), its
    /// driver does not say (loopback, wireless), or the link is down or its
    /// speed unknown. A virtual interface's driver may report a nominal
    /// speed: veth says 10 000, and a bridge its fastest port's speed, or
    /// -1 with no ports.
    pub link_speed: Option<Result<u32, Unavailable>>,
    /// What tells it apart from every other interface, found when it
    /// appeared: for a physical interface, its permanent address and its
    /// place in the device tree, and which of them another interface
    /// present has too: it is told apart by the strongest one of its own
    /// ([`Identity::tier`]). A virtual one, or loopback, has neither, and
    /// is told apart by its name.
    pub identity: Identity,
    /// The probe's handle for it, given when it appeared, and again when
    /// it was made again under the same name: what follows it while it
    /// stays.
    pub handle: Handle,
    /// The index its kind was found under, once one has been read.
    described_as: Option<u32>,
}

impl Interface {
    /// Whether it can pass traffic: its state is [`OperState::Up`], or
    /// [`OperState::Unknown`], which drivers that track no state (loopback,
    /// many virtual interfaces) report while they are up.
    #[must_use]
    pub fn is_up(&self) -> bool {
        matches!(self.state, Ok(OperState::Up | OperState::Unknown))
    }

    /// What an interface is, from its `/sys/class/net` entry: loopback by
    /// its hardware type, physical when it links to the hardware as
    /// `device`, virtual otherwise; and, when physical, its identity.
    pub(super) fn describe(dir: &Path, stat: NetStat, tree: &DeviceTree, buf: &mut String) -> Self {
        let kind = sysfs::read_value::<u32>(&dir.join("type"), buf).and_then(|hardware_type| {
            if hardware_type == ARPHRD_LOOPBACK {
                Ok(NetKind::Loopback)
            } else if sysfs::has_device_link(&dir.join("device"))? {
                Ok(NetKind::Physical)
            } else {
                Ok(NetKind::Virtual)
            }
        });
        let identity = if kind == Ok(NetKind::Physical) {
            Identity::of_interface(dir, tree, buf)
        } else {
            Identity::default()
        };
        Self {
            stat,
            kind,
            identity,
            handle: Handle::next(),
            ifindex: Err(NOT_READ),
            state: Err(NOT_READ),
            link_speed: None,
            described_as: None,
        }
    }
}

/// Where an interface's attributes are.
#[derive(Debug)]
pub(super) struct NetPaths {
    dir: PathBuf,
    ifindex: PathBuf,
    operstate: PathBuf,
    speed: PathBuf,
}

impl NetPaths {
    pub(super) fn new(dir: PathBuf) -> Self {
        Self {
            ifindex: dir.join("ifindex"),
            operstate: dir.join("operstate"),
            speed: dir.join("speed"),
            dir,
        }
    }
}

impl Interface {
    /// Reads the interface's index and state now, and while it is up, its
    /// link speed. An interface whose index changed was made again under
    /// the same name: it is described again, and this says so.
    pub(super) fn sample(&mut self, paths: &NetPaths, tree: &DeviceTree, buf: &mut String) -> bool {
        let mut described = false;
        let ifindex = sysfs::read_value::<u32>(&paths.ifindex, buf);
        if let Ok(index) = ifindex {
            if self
                .described_as
                .is_some_and(|described| described != index)
            {
                let stat = std::mem::take(&mut self.stat);
                *self = Interface::describe(&paths.dir, stat, tree, buf);
                described = true;
            }
            self.described_as = Some(index);
        }
        self.ifindex = ifindex;
        self.state = sysfs::read_attr(&paths.operstate, buf)
            .and_then(|()| OperState::parse(buf).ok_or(Unavailable::Malformed { line: 1 }));
        // A link that is not up has no speed to give, so it is not asked.
        // Each read takes the networking lock (trying, never waiting) and
        // asks the driver; that is accepted once a second per interface,
        // since a speed can change without the state changing (a bridge
        // gaining a faster port, or a link renegotiating between samples).
        self.link_speed = if self.is_up() {
            link_speed(sysfs::read_attr(&paths.speed, buf).map(|()| buf.as_str()))
        } else {
            None
        };
        described
    }
}

/// A link speed from what reading `speed` gave: the file's contents, or
/// why it could not be read.
///
/// The kernel refuses the read with `EINVAL` when the driver cannot report
/// a speed (loopback, wireless) or the interface is not running, and
/// writes `-1` when the link is down or its speed unknown: both are `None`.
pub(super) fn link_speed(read: Result<&str, Unavailable>) -> Option<Result<u32, Unavailable>> {
    match read {
        Ok(text) => match text.trim().parse::<i64>() {
            Ok(speed) if speed < 0 => None,
            Ok(speed) => Some(u32::try_from(speed).map_err(|_| Unavailable::Malformed { line: 1 })),
            Err(_) => Some(Err(Unavailable::Malformed { line: 1 })),
        },
        Err(Unavailable::Unreadable(std::io::ErrorKind::InvalidInput)) => None,
        Err(error) => Some(Err(error)),
    }
}
