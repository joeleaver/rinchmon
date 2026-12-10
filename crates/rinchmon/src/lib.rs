//! rinchmon: a Linux system monitor built on rinch.
//!
//! The window ([`app`]) shows the [`overview`]: graphs ([`graph`]) of what
//! the probe's sampler reads, kept in fixed-size histories ([`history`]).

pub mod app;
pub mod graph;
pub mod history;
pub mod overview;
