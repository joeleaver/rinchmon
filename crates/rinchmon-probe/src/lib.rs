//! Reads Linux system and process statistics from `/proc` and `/sys`.
//!
//! This crate has no UI and no async runtime, so the rinchmon app and
//! deskrinch's panel widgets can share it. Each collector owns the buffers it
//! reads into and reuses them on every sample: once the system is steady, a
//! sample allocates nothing. Every collector reads through a [`Source`],
//! which tests root at a directory of captured kernel files.
//!
//! Counters since boot become rates through a function of two samples and
//! the time between them, such as [`cpu::CpuTimes::usage_since`] and
//! [`vmstat::VmStat::rates_since`].
//!
//! The [`process`] module reads every process (what it runs, where, its
//! CPU, waiting and memory), and [`apps`] groups them into the apps a
//! person knows (by systemd unit, else by the process heading them), with
//! each app's tree, cgroup accounting and history. The sampler does not
//! read them yet: what to read how often is the app's to choose.
//!
//! The [`sampler`] reads every collector together on a thread of its own,
//! once a second by default, takes the rates against the sample before, and
//! hands each sample to a callback.

pub mod act;
pub mod apps;
mod chip_parent;
pub mod cpu;
pub mod cpu_online;
pub mod detail;
pub mod disk;
mod error;
mod file;
pub mod gpu;
pub mod handle;
pub mod host;
mod hwmon;
mod hwmon_limit;
pub mod identity;
pub mod load;
pub mod load_figures;
pub mod memory;
mod mountinfo;
pub mod mounts;
pub mod names;
pub mod net;
mod parse;
pub mod partition;
pub mod place;
pub mod pressure;
pub mod process;
mod rate;
pub mod room;
pub mod sampler;
pub mod sensors;
mod source;
pub mod swap;
mod sysfs;
#[cfg(test)]
mod test_support;
pub mod thermal;
pub mod vmstat;
pub mod zram;

pub use error::{ParseError, ProbeError, Unavailable};
pub use source::Source;
