//! What holds each GPU's VRAM: its biggest apps, largest first, what the
//! others hold together, and what none of the processes listed accounts
//! for, from the app table's VRAM ([`AppTable::vram`]).
//!
//! An app is one row, its processes together, as in the app trees. The
//! list is of the processes the GPU's [`ProcessVramSource`] can see (only
//! this user's, from the DRM clients), so what is left of the card's used
//! VRAM is the rest's: other users' processes, the display server when it
//! runs as another user, and the kernel and driver's own.

use rinchmon_probe::gpu::ProcessVramSource;

use super::{GpuValues, Items, set_str};
use crate::apptable::{AppTable, RowId, Twin};

/// How many apps a GPU's card names.
pub const SHOWN: usize = 4;

/// One app holding VRAM on a GPU.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VramUser {
    /// Its row's identity.
    pub id: RowId,
    /// Its name.
    pub label: String,
    /// What tells it apart from another app of the same name.
    pub twin: Twin,
    /// Its resident VRAM on the GPU, in bytes; `None` when a part of it is
    /// not reported.
    pub bytes: Option<u64>,
}

impl Clone for VramUser {
    fn clone(&self) -> Self {
        let mut user = Self::default();
        user.clone_from(self);
        user
    }

    /// Copies into the label `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.id = source.id;
        self.label.clone_from(&source.label);
        self.twin = source.twin;
        self.bytes = source.bytes;
    }
}

/// What holds a GPU's VRAM.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VramUsers {
    /// Where its processes' VRAM is read from; `None` when it is not
    /// (its driver reports none, or it is asleep), and then the rest says
    /// nothing.
    pub source: Option<ProcessVramSource>,
    /// The apps holding the most, largest first, at most [`SHOWN`]; one
    /// whose figure is not known comes after those whose figures are.
    pub top: Vec<VramUser>,
    /// How many other apps hold some.
    pub others: u32,
    /// What they hold together; `None` when a part is not reported.
    pub rest: Option<u64>,
    /// What of the card's used VRAM none of the apps accounts for; `None`
    /// when not known: the card's use or an app's is not, or the apps'
    /// sum is more than the card's (a buffer shared between processes is
    /// counted in each).
    pub unaccounted: Option<u64>,
}

impl Clone for VramUsers {
    fn clone(&self) -> Self {
        let mut users = Self::default();
        users.clone_from(self);
        users
    }

    /// Copies into the buffers `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.source = source.source;
        self.top.clone_from(&source.top);
        self.others = source.others;
        self.rest = source.rest;
        self.unaccounted = source.unaccounted;
    }
}

/// Whether `a` ranks before `b`: more bytes first, a known figure before
/// one that is not.
fn before(a: Option<u64>, b: Option<u64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a > b,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// Two parts of a figure together: not known if either is not.
fn add(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    Some(a?.saturating_add(b?))
}

/// Writes what holds each GPU's VRAM from `apps`, the sample's app table.
/// Each GPU's [`VramUsers::source`] is already written.
pub(super) fn fill(gpus: &mut Items<GpuValues>, apps: &AppTable) {
    for gpu in &mut gpus.list {
        let used = gpu.values.vram.ok().map(|(used, _)| used);
        users(&mut gpu.values.users, &gpu.head.key, used, apps);
    }
}

/// Writes into `into` what holds the VRAM of the GPU whose card is
/// `card`, `used` of it in use, from `apps`.
fn users(into: &mut VramUsers, card: &str, used: Option<u64>, apps: &AppTable) {
    // The biggest apps' rows and figures, largest first.
    let mut top: [(u32, Option<u64>); SHOWN] = [(0, None); SHOWN];
    let mut ranked = 0;
    into.others = 0;
    into.rest = Some(0);
    let mut all = Some(0);
    if into.source.is_some() {
        for (at, _) in apps.apps() {
            let Some((_, bytes)) = apps.vram(at).find(|&(on, _)| on == card) else {
                continue;
            };
            all = add(all, bytes);
            let place = top[..ranked]
                .iter()
                .position(|&(_, kept)| before(bytes, kept))
                .unwrap_or(ranked);
            if place == SHOWN {
                into.others += 1;
                into.rest = add(into.rest, bytes);
                continue;
            }
            if ranked == SHOWN {
                let (_, dropped) = top[SHOWN - 1];
                into.others += 1;
                into.rest = add(into.rest, dropped);
            } else {
                ranked += 1;
            }
            top.copy_within(place..ranked - 1, place + 1);
            top[place] = (at, bytes);
        }
    }
    into.unaccounted = used
        .zip(all)
        .and_then(|(used, all)| used.checked_sub(all))
        .filter(|_| into.source.is_some());
    into.top.truncate(ranked);
    for (place, &(at, bytes)) in top[..ranked].iter().enumerate() {
        if place == into.top.len() {
            into.top.push(VramUser::default());
        }
        let shown = &mut into.top[place];
        let row = apps.row(at).copied().unwrap_or_default();
        shown.id = row.id;
        set_str(&mut shown.label, apps.text(row.label));
        shown.twin = row.twin;
        shown.bytes = bytes;
    }
}

#[cfg(test)]
#[path = "vram_users_tests.rs"]
mod tests;
