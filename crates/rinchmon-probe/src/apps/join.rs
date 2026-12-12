//! Joining the units of one launch into one app.
//!
//! systemd names the units a desktop starts apps in
//! `app[-<launcher>]-<ApplicationID>[@<RANDOM>].service` and
//! `app[-<launcher>]-<ApplicationID>-<RANDOM>.scope` (systemd's "Desktop
//! Environment Integration", <https://systemd.io/DESKTOP_ENVIRONMENTS/>).
//! Some apps move part of themselves into a unit of their own after they
//! start. Chromium does, in `SetSystemdScopeUnitNameForXdgPortal`
//! (`components/dbus/xdg/systemd.cc`): so that xdg-desktop-portal can tell
//! which app it is from its unit, the browser process asks systemd for a
//! transient scope named `app-<app id>-<pid>.scope` with only its own pid
//! in it. The zygotes, GPU process and renderers it started before that,
//! and their crash handlers, stay in the unit it was launched in, under the
//! launcher's id (`app-google\x2dchrome@….service`, beside
//! `app-com.google.Chrome-<pid>.scope`). Electron apps carry the same code.
//! Later Chromium moves its children into the scope too (commit
//! `436f4a77eb87`, 2026-11), which leaves nothing to join.
//!
//! So two app units are one launch when a process in one has its parent in
//! the other, and both are named the same from their desktop entries. The
//! name keeps apart an app that another opened, such as an editor opened
//! from a file manager, which its launcher puts in a unit of its own under
//! its own name. Once joined, the units stay one app while either has a
//! process: the process that joined them may end, or be reparented, without
//! the app coming apart. The app first seen hosts the other, so the app
//! that was already showing keeps its place and history; when both are
//! first seen together, the one first in order of pid hosts.
//!
//! An app that opens a window of its own in a new unit (a launcher that
//! gives each window its own scope) is joined the same way: it is the
//! same app, of the same name.

use super::app::{App, AppKind};
use super::group::UnitKind;
use super::tracker::AppTracker;
use crate::process::Process;

impl AppTracker {
    /// Joins each app unit that a process in another app unit of the same
    /// name started a process in to that one: the units of one launch.
    /// Run after each process is in its own unit's app.
    pub(super) fn join_launches(&mut self, processes: &[Box<Process>]) {
        for index in 0..processes.len() {
            let ppid = processes[index].stat().ppid;
            if ppid <= 1 {
                continue;
            }
            let Ok(parent) = processes.binary_search_by_key(&ppid, |process| process.pid()) else {
                continue;
            };
            let (app, host) = (self.resolved[index], self.resolved[parent]);
            if app != host && self.one_launch(app, host) {
                // The app first seen, which comes first, hosts the other.
                self.join(app.max(host), app.min(host));
            }
        }
    }

    /// Whether the apps `a` and `b` can be one launch: both apps started
    /// from a launcher, named the same by their desktop entries. A name
    /// made from an id when no entry is found (`Editor` from
    /// `org.a.Editor` and from `com.b.Editor`) says nothing of the app.
    fn one_launch(&self, a: usize, b: usize) -> bool {
        let (a, b) = (&self.apps[a], &self.apps[b]);
        let launched = |app: &App| app.kind == AppKind::Unit(UnitKind::App) && app.named_by_entry;
        launched(a) && launched(b) && a.name == b.name
    }

    /// Moves the app `joined`'s units and processes into the app `host`,
    /// leaving `joined` with neither, to be dropped.
    fn join(&mut self, joined: usize, host: usize) {
        let units = std::mem::take(&mut self.apps[joined].units);
        for unit in &units {
            if let Some(slot) = self.by_cgroup.get_mut(unit.path.as_str()) {
                *slot = host;
            }
        }
        self.apps[host].units.extend(units);
        self.apps[joined].seen = false;
        for app in &mut self.resolved {
            if *app == joined {
                *app = host;
            }
        }
    }
}

#[cfg(test)]
#[path = "join_tests.rs"]
mod tests;
