//! rinchmon: a Linux system monitor built on rinch.
//!
//! The window ([`app`], [`ui`]) shows the overview: a glance strip and a
//! grid of cards. The probe's samples arrive as a [`frame`], are kept in
//! fixed-size histories ([`history`], [`store`]) and drawn as graphs
//! ([`graph`]). Where each card sits on the grid is its [`layout`], and
//! what a custom card's widgets show is found in each sample by
//! [`custom`]. What the user chooses is kept in [`settings`].

pub mod app;
pub mod apptable;
pub mod apptree;
mod atomic_write;
#[cfg(test)]
mod atomic_write_tests;
pub mod biggest;
pub mod card;
pub mod custom;
pub mod frame;
pub mod graph;
pub mod history;
pub mod layout;
pub mod mailbox;
pub mod opened;
pub mod process_graphs;
pub mod settings;
pub mod store;
pub mod ui;
pub mod widget;

/// rinchmon's stylesheet: the design's tokens, a set of custom properties
/// per colour scheme, then the rules of its classes. The window puts it in
/// the page; a restyle changes `style.css` alone.
pub const STYLESHEET: &str = include_str!("style.css");
