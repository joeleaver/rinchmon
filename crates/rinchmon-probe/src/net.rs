//! Network interfaces from `/proc/net/dev`, described through
//! `/sys/class/net`: traffic counters, kind and state, and from two
//! samples, rates.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{ParseError, ProbeError, Unavailable};
use crate::handle::Handle;
use crate::identity::{Identity, mark_shared};
use crate::place::DeviceTree;
use crate::rate::per_second;
use crate::source::Source;
use crate::sysfs;

/// The hardware type `/sys/class/net/<if>/type` gives a loopback device
/// (`ARPHRD_LOOPBACK`).
const ARPHRD_LOOPBACK: u32 = 772;

/// What a field read on each sample holds before the first sample.
const NOT_READ: Unavailable = Unavailable::Unreadable(std::io::ErrorKind::NotFound);

/// An interface's traffic counters since it appeared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetCounters {
    /// Bytes received.
    pub rx_bytes: u64,
    /// Packets received.
    pub rx_packets: u64,
    /// Receive errors.
    pub rx_errors: u64,
    /// Received packets dropped.
    pub rx_drops: u64,
    /// Bytes sent.
    pub tx_bytes: u64,
    /// Packets sent.
    pub tx_packets: u64,
    /// Send errors.
    pub tx_errors: u64,
    /// Packets dropped instead of sent.
    pub tx_drops: u64,
}

impl NetCounters {
    /// The traffic between `earlier` and `self`, taken `interval` apart.
    ///
    /// A counter that went backwards (the interface was made again under
    /// the same name) is read as no traffic, and with no time between the
    /// two every rate is zero.
    #[must_use]
    pub fn rates_since(&self, earlier: &NetCounters, interval: Duration) -> NetRates {
        NetRates {
            rx_bytes_per_sec: per_second(self.rx_bytes, earlier.rx_bytes, interval),
            tx_bytes_per_sec: per_second(self.tx_bytes, earlier.tx_bytes, interval),
            rx_packets_per_sec: per_second(self.rx_packets, earlier.rx_packets, interval),
            tx_packets_per_sec: per_second(self.tx_packets, earlier.tx_packets, interval),
            errors: self.rx_errors.saturating_sub(earlier.rx_errors)
                + self.tx_errors.saturating_sub(earlier.tx_errors),
            drops: self.rx_drops.saturating_sub(earlier.rx_drops)
                + self.tx_drops.saturating_sub(earlier.tx_drops),
        }
    }
}

/// An interface's traffic over an interval.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NetRates {
    /// Bytes received a second.
    pub rx_bytes_per_sec: f64,
    /// Bytes sent a second.
    pub tx_bytes_per_sec: f64,
    /// Packets received a second.
    pub rx_packets_per_sec: f64,
    /// Packets sent a second.
    pub tx_packets_per_sec: f64,
    /// Errors, receiving and sending, during the interval.
    pub errors: u64,
    /// Packets dropped, receiving and sending, during the interval.
    pub drops: u64,
}

/// One line of `/proc/net/dev`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetStat {
    /// The interface's name (`eno1`, `wlp10s0`, `lo`).
    pub name: String,
    /// Its counters.
    pub counters: NetCounters,
}

/// Parses `/proc/net/dev` into `into`, reusing its entries and their names.
/// The first two lines are the kernel's header.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when an interface's line has no `:`
/// after its name, or fewer than its sixteen counters.
pub fn parse_net_dev(text: &str, into: &mut Vec<NetStat>) -> Result<(), ParseError> {
    let mut count = 0;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        // The kernel writes two header lines first. A name may hold `|`, so
        // they are skipped by position, not by their look.
        if index < 2 || line.trim().is_empty() {
            continue;
        }
        let (name, counters) = line
            .split_once(':')
            .ok_or_else(|| ParseError::new(number, "no `:` after the interface name"))?;
        let name = name.trim();
        let counters = parse_counters(counters.split_ascii_whitespace(), number)?;
        if let Some(entry) = into.get_mut(count) {
            if entry.name != name {
                entry.name.clear();
                entry.name.push_str(name);
            }
            entry.counters = counters;
        } else {
            into.push(NetStat {
                name: name.to_owned(),
                counters,
            });
        }
        count += 1;
    }
    into.truncate(count);
    Ok(())
}

fn parse_counters<'a>(
    mut fields: impl Iterator<Item = &'a str>,
    line: usize,
) -> Result<NetCounters, ParseError> {
    let mut next = |name: &str| {
        let field = fields
            .next()
            .ok_or_else(|| ParseError::new(line, format!("`{name}` is missing")))?;
        field
            .parse::<u64>()
            .map_err(|_| ParseError::new(line, format!("`{name}` is not a count: {field:?}")))
    };
    let rx_bytes = next("receive bytes")?;
    let rx_packets = next("receive packets")?;
    let rx_errors = next("receive errors")?;
    let rx_drops = next("receive drops")?;
    for name in [
        "receive fifo",
        "receive frame",
        "receive compressed",
        "multicast",
    ] {
        next(name)?;
    }
    let tx_bytes = next("transmit bytes")?;
    let tx_packets = next("transmit packets")?;
    let tx_errors = next("transmit errors")?;
    let tx_drops = next("transmit drops")?;
    for name in [
        "transmit fifo",
        "collisions",
        "carrier",
        "transmit compressed",
    ] {
        next(name)?;
    }
    Ok(NetCounters {
        rx_bytes,
        rx_packets,
        rx_errors,
        rx_drops,
        tx_bytes,
        tx_packets,
        tx_errors,
        tx_drops,
    })
}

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
    fn describe(dir: &Path, stat: NetStat, tree: &DeviceTree, buf: &mut String) -> Self {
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
struct NetPaths {
    dir: PathBuf,
    ifindex: PathBuf,
    operstate: PathBuf,
    speed: PathBuf,
}

impl NetPaths {
    fn new(dir: PathBuf) -> Self {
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
    fn sample(&mut self, paths: &NetPaths, tree: &DeviceTree, buf: &mut String) -> bool {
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
fn link_speed(read: Result<&str, Unavailable>) -> Option<Result<u32, Unavailable>> {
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

/// Reads `/proc/net/dev` again on each [`sample`](Self::sample), with each
/// interface's kind and state.
///
/// An interface's kind is looked up when it first appears, and again when
/// its index changes (it was made again under the same name); its index and
/// state are read on every sample. While the set of interfaces stays the same, a
/// sample reuses every buffer and allocates nothing.
#[derive(Debug)]
pub struct NetReader {
    path: PathBuf,
    class_dir: PathBuf,
    tree: DeviceTree,
    buf: String,
    stats: Vec<NetStat>,
    interfaces: Vec<Interface>,
    /// Each interface's attributes, in the same order as `interfaces`.
    paths: Vec<NetPaths>,
    /// How many times the list has changed: see [`generation`](Self::generation).
    generation: u64,
}

impl NetReader {
    /// A reader of `source`'s `proc/net/dev` and `sys/class/net`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            path: source.proc_path("net/dev"),
            class_dir: source.sys_path("class/net"),
            tree: DeviceTree::new(source.sys_path("devices")),
            buf: String::new(),
            stats: Vec::new(),
            interfaces: Vec::new(),
            paths: Vec::new(),
            generation: 0,
        }
    }

    /// How many times the list of interfaces has changed: one came or
    /// went, or one was made again under its name (a new index) and
    /// described again. While it stays the same, each interface is at the
    /// same place in the list and is the same one it was.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The interfaces, as the last [`sample`](Self::sample) left them.
    #[must_use]
    pub fn interfaces(&self) -> &[Interface] {
        &self.interfaces
    }

    /// Reads every interface now, in the order the kernel lists them.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when `/proc/net/dev` cannot be read, and
    /// [`ProbeError::Parse`] when it is not what the kernel writes. An
    /// interface whose index or state cannot be read or parsed has it
    /// [`Unavailable`]; the rest are read as usual.
    pub fn sample(&mut self) -> Result<&[Interface], ProbeError> {
        Source::read_into(&self.path, &mut self.buf)?;
        parse_net_dev(&self.buf, &mut self.stats).map_err(|source| ProbeError::Parse {
            path: self.path.clone(),
            source,
        })?;
        let unchanged = self.interfaces.len() == self.stats.len()
            && self
                .interfaces
                .iter()
                .zip(&self.stats)
                .all(|(interface, stat)| interface.stat.name == stat.name);
        let mut described = !unchanged;
        if unchanged {
            for (interface, stat) in self.interfaces.iter_mut().zip(&self.stats) {
                interface.stat.counters = stat.counters;
            }
        } else {
            self.rebuild();
        }
        for (interface, paths) in self.interfaces.iter_mut().zip(&self.paths) {
            described |= interface.sample(paths, &self.tree, &mut self.buf);
        }
        if described {
            self.generation += 1;
            mark_shared(&mut self.interfaces, |i| &i.identity, |i| &mut i.identity);
        }
        Ok(&self.interfaces)
    }

    /// Lines the interfaces up with those just parsed, keeping what is
    /// known of interfaces still present and describing new ones.
    fn rebuild(&mut self) {
        let mut known = std::mem::take(&mut self.interfaces);
        let mut known_paths = std::mem::take(&mut self.paths);
        for stat in &self.stats {
            if let Some(at) = known.iter().position(|i| i.stat.name == stat.name) {
                let mut interface = known.swap_remove(at);
                interface.stat.counters = stat.counters;
                self.interfaces.push(interface);
                self.paths.push(known_paths.swap_remove(at));
            } else {
                let dir = self.class_dir.join(&stat.name);
                self.interfaces.push(Interface::describe(
                    &dir,
                    stat.clone(),
                    &self.tree,
                    &mut self.buf,
                ));
                self.paths.push(NetPaths::new(dir));
            }
        }
    }
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;
