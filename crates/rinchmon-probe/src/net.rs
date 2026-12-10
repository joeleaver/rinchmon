//! Network interfaces from `/proc/net/dev`, described through
//! `/sys/class/net`: traffic counters, kind and state, and from two
//! samples, rates.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{ParseError, ProbeError};
use crate::rate::per_second;
use crate::source::Source;
use crate::sysfs;

/// The hardware type `/sys/class/net/<if>/type` gives a loopback device
/// (`ARPHRD_LOOPBACK`).
const ARPHRD_LOOPBACK: u32 = 772;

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    /// Its line of `/proc/net/dev`.
    pub stat: NetStat,
    /// What sort of interface it is.
    pub kind: NetKind,
    /// The kernel's index for it. An interface deleted and made again
    /// under the same name (a VPN's `tun0` reconnecting) gets a new index
    /// and restarts its counters, so pair two samples by name and index
    /// before taking rates. `None` when it could not be read.
    pub ifindex: Option<u32>,
    /// Its state now, or `None` when it could not be read (the interface
    /// went away since `/proc/net/dev` was read).
    pub state: Option<OperState>,
}

impl Interface {
    /// Whether it can pass traffic: its state is [`OperState::Up`], or
    /// [`OperState::Unknown`], which drivers that track no state (loopback,
    /// many virtual interfaces) report while they are up.
    #[must_use]
    pub fn is_up(&self) -> bool {
        matches!(self.state, Some(OperState::Up | OperState::Unknown))
    }

    /// What an interface is, from its `/sys/class/net` entry: loopback by
    /// its hardware type, physical when it links to the hardware as
    /// `device`, virtual otherwise.
    fn describe(dir: &Path, stat: NetStat) -> Self {
        let hardware_type = sysfs::read_text(&dir.join("type")).and_then(|t| t.parse().ok());
        let kind = if hardware_type == Some(ARPHRD_LOOPBACK) {
            NetKind::Loopback
        } else if dir.join("device").exists() {
            NetKind::Physical
        } else {
            NetKind::Virtual
        };
        Self {
            stat,
            kind,
            ifindex: sysfs::read_text(&dir.join("ifindex")).and_then(|i| i.parse().ok()),
            state: None,
        }
    }
}

/// Where an interface's attributes are.
#[derive(Debug)]
struct NetPaths {
    dir: PathBuf,
    ifindex: PathBuf,
    operstate: PathBuf,
}

impl NetPaths {
    fn new(dir: PathBuf) -> Self {
        Self {
            ifindex: dir.join("ifindex"),
            operstate: dir.join("operstate"),
            dir,
        }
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
    buf: String,
    stats: Vec<NetStat>,
    interfaces: Vec<Interface>,
    /// Each interface's attributes, in the same order as `interfaces`.
    paths: Vec<NetPaths>,
}

impl NetReader {
    /// A reader of `source`'s `proc/net/dev` and `sys/class/net`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            path: source.proc_path("net/dev"),
            class_dir: source.sys_path("class/net"),
            buf: String::new(),
            stats: Vec::new(),
            interfaces: Vec::new(),
            paths: Vec::new(),
        }
    }

    /// Reads every interface now, in the order the kernel lists them.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when `/proc/net/dev` cannot be read, and
    /// [`ProbeError::Parse`] when it, or an interface's state, is not what
    /// the kernel writes.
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
        if unchanged {
            for (interface, stat) in self.interfaces.iter_mut().zip(&self.stats) {
                interface.stat.counters = stat.counters;
            }
        } else {
            self.rebuild();
        }
        for (interface, paths) in self.interfaces.iter_mut().zip(&self.paths) {
            let ifindex = sysfs::read_value::<u32>(&paths.ifindex, &mut self.buf)?;
            if ifindex.is_some() && ifindex != interface.ifindex {
                let stat = std::mem::take(&mut interface.stat);
                *interface = Interface::describe(&paths.dir, stat);
                interface.ifindex = ifindex;
            }
            interface.state = if sysfs::read_attr(&paths.operstate, &mut self.buf) {
                Some(
                    OperState::parse(&self.buf).ok_or_else(|| ProbeError::Parse {
                        path: paths.operstate.clone(),
                        source: ParseError::new(1, format!("unknown state {:?}", self.buf.trim())),
                    })?,
                )
            } else {
                None
            };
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
                self.interfaces
                    .push(Interface::describe(&dir, stat.clone()));
                self.paths.push(NetPaths::new(dir));
            }
        }
    }
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;
