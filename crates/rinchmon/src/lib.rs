//! rinchmon: a Linux system monitor built on rinch.
//!
//! The window ([`app`]) shows graphs ([`graph`]) of statistics kept in
//! fixed-size histories ([`history`]). Until the probe's collectors are wired
//! in, the samples come from a made-up source ([`demo`]).

pub mod app;
pub mod demo;
pub mod graph;
pub mod history;
