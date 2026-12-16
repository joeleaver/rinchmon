//! An interface's traffic: the lines of `/proc/net/dev`, and the rates
//! between two of them.

use std::time::Duration;

use crate::error::ParseError;
use crate::rate::per_second;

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
