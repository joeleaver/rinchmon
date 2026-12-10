//! rinchmon: a Linux system monitor built on rinch.
//!
//! The window ([`app`]) shows the [`overview`]: graphs ([`graph`]) of what
//! the probe's sampler reads, kept in fixed-size histories ([`history`]).

pub mod app;
pub mod graph;
pub mod history;
pub mod overview;

/// rinchmon's stylesheet: every colour, size and spacing of the window as a
/// custom property on `:root`, and the rules of its classes. The overview
/// puts it in the page; a restyle changes `style.css` alone.
pub const STYLESHEET: &str = include_str!("style.css");
