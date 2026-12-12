//! Processes grouped into apps the way people think of them, each app a
//! tree of its processes, with the app's cgroup and history.
//!
//! An [`AppTracker`] takes each sample of a
//! [`ProcessReader`](crate::process::ProcessReader) and groups it:
//!
//! - A process in a systemd unit is in that unit's app. The user's apps are
//!   the units in `user@<uid>.service/app.slice`; the desktop's services,
//!   login sessions and the system's services are apps of their own kinds
//!   ([`UnitKind`]). An app that split one launch across two units (as
//!   Chromium does) is one app of both ([`Unit`]).
//! - A process in a `systemd-run` scope (`run-*.scope`), or in no unit at
//!   all, is in its parent's app. One with no parent but the first process
//!   heads an app of its own: on a system without systemd's user cgroups,
//!   apps are grouped by parent process.
//! - Kernel threads are one app, [`AppKind::Kernel`].
//!
//! Inside an app, each process is linked to its parent ([`Node`]), and each
//! subtree's use is added up ([`Totals`]). Each app keeps fixed-size rings
//! of its history ([`History`]), reused for a new app when one goes away.

mod app;
mod cgroup;
mod desktop;
mod group;
mod history;
mod join;
mod naming;
mod tracker;
mod tree;

pub use app::{App, AppKind, Unit};
pub use cgroup::{
    CgroupCpu, CgroupMemory, CgroupReads, CgroupStats, cgroup2_mount, parse_cpu_stat,
    parse_memory_stat,
};
pub use desktop::{desktop_dirs, entry_name, lookup_name};
pub use group::{Grouping, UnitKind, grouping};
pub use history::{History, Ring};
pub use naming::{Label, desktop_id, fallback_name, kernel_tag, label, program, unit_name};
pub use tracker::AppTracker;
pub use tree::{Node, Totals};
