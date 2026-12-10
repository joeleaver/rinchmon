//! Reads Linux system and process statistics from `/proc` and `/sys`.
//!
//! This crate has no UI and no async runtime, so the rinchmon app and
//! deskrinch's panel widgets can share it. Each collector owns the buffers it
//! reads into and reuses them on every sample: once the system is steady, a
//! sample allocates nothing. Every collector reads through a [`Source`],
//! which tests root at a directory of captured kernel files.

pub mod cpu;
pub mod disk;
mod error;
pub mod gpu;
mod hwmon;
pub mod net;
mod rate;
pub mod sensors;
mod source;
mod sysfs;

pub use error::{ParseError, ProbeError};
pub use source::Source;
