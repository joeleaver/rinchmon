//! Network interfaces from `/proc/net/dev`, described through
//! `/sys/class/net`: traffic counters, kind and state, and from two
//! samples, rates.
//!
//! - the lines of `/proc/net/dev` ([`NetStat`], [`parse_net_dev`]) and
//!   the rates between two samples ([`NetRates`]);
//! - what each interface is ([`Interface`]: its kind, identity, state and
//!   link speed);
//! - the [`NetReader`], which reads them all on each sample and keeps what
//!   it found of each interface while it stays.

mod counters;
mod interface;
mod reader;

pub use counters::{NetCounters, NetRates, NetStat, parse_net_dev};
pub use interface::{Interface, NetKind, OperState};
pub use reader::NetReader;

#[cfg(test)]
mod tests;
