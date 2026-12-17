//! The histories of the wanted series that keep one, kept in the store.
//!
//! Each is a [`History`] of the run's capacity, `capacity × 8` bytes,
//! made when its sensor first resolves and dropped when it goes: a sensor
//! that resolves again to an equal want, following the same thing, keeps
//! its ring. They are recorded on the sampler's side and caught up on the
//! window's ([`History::catch_up`]), so a ring costs the window only the
//! samples that are new.
//!
//! A ring is kept by its sensor's id alone, and a sensor keeps its id by
//! what it [follows](super::layout::Follows): its want, or the probe's
//! handle for its device. Never by the device's key: a key's tier moves
//! when another device arrives (a second stick with the same serial, a
//! `mon0` with `wlp2s0`'s address), and a ring kept by key would be lost,
//! or given to another device, then. Keys only match saved names to
//! devices.

use crate::history::History;

use super::layout::Kept;
use super::{Readings, Sensor};

/// What is kept of a sensor's past.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Series<'a> {
    /// Its history, oldest first.
    Kept(&'a History<f64>),
    /// Nothing: its want keeps only the latest value.
    Latest,
    /// Nothing: more series keep a history than are kept
    /// ([`Readings::over_cap`]), and it is past the first
    /// [`MAX_KEPT`](super::MAX_KEPT).
    OverCap,
    /// Nothing yet: no sample of its layout has been recorded.
    NotYet,
}

/// Every wanted series' history.
///
/// The histories are kept side by side, in the layout's order, so the
/// rings of a widget's sensors, which are wanted one after another, are
/// one slice ([`Rings::run`]): a stacked graph stacks them as they are.
#[derive(Debug, PartialEq)]
pub struct Rings {
    /// How many samples each ring keeps.
    capacity: usize,
    /// The layout the rings were laid out for.
    generation: u64,
    /// The id of the sensor each ring is of, in the layout's order.
    ids: Vec<u64>,
    /// The rings, in the same order.
    histories: Vec<History<f64>>,
}

impl Clone for Rings {
    fn clone(&self) -> Self {
        Self {
            capacity: self.capacity,
            generation: self.generation,
            ids: self.ids.clone(),
            histories: self.histories.clone(),
        }
    }

    /// Copies into the rings `self` has: each copies into its own buffer.
    fn clone_from(&mut self, source: &Self) {
        self.capacity = source.capacity;
        self.generation = source.generation;
        self.ids.clone_from(&source.ids);
        self.histories.clone_from(&source.histories);
    }
}

impl Rings {
    /// No rings yet; those made will keep `capacity` samples each.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            generation: 0,
            ids: Vec::new(),
            histories: Vec::new(),
        }
    }

    /// How many samples each ring keeps.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// How many rings are kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.histories.len()
    }

    /// Whether none is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.histories.is_empty()
    }

    /// Pushes each kept series' latest value from `readings`, first laying
    /// the rings out again when its sensors were resolved again.
    pub(crate) fn record(&mut self, readings: &Readings) {
        let layout = readings.layout();
        if self.generation != layout.generation {
            let capacity = self.capacity;
            let ids: Vec<u64> = layout.rings.iter().map(|of| of.id).collect();
            self.relay(ids, |_| History::new(capacity));
            self.generation = layout.generation;
        }
        let values = readings.values();
        for (history, of) in self.histories.iter_mut().zip(&layout.rings) {
            history.push(values.get(of.sensor).copied().unwrap_or(f64::NAN));
        }
    }

    /// Lays the rings out as `ids` says: a ring whose sensor is still
    /// there moves to its new place, with its history, and one that is new
    /// is made by `made`, given its place in `ids`.
    fn relay(&mut self, ids: Vec<u64>, mut made: impl FnMut(usize) -> History<f64>) {
        let mut old_ids = std::mem::take(&mut self.ids);
        let mut old = std::mem::take(&mut self.histories);
        let mut histories = Vec::with_capacity(ids.len());
        for (at, id) in ids.iter().enumerate() {
            let history = match old_ids.iter().position(|old| old == id) {
                Some(found) => {
                    old_ids.swap_remove(found);
                    old.swap_remove(found)
                }
                None => made(at),
            };
            histories.push(history);
        }
        self.ids = ids;
        self.histories = histories;
    }

    /// Brings this copy of `source` up to date, copying only the samples
    /// pushed since. A ring that moved as the layout changed is found by
    /// its sensor, and still copies only what is new.
    pub(crate) fn catch_up(&mut self, source: &Self) {
        self.capacity = source.capacity;
        if self.generation != source.generation || self.ids != source.ids {
            self.relay(source.ids.clone(), |at| source.histories[at].clone());
            self.generation = source.generation;
        }
        for (copy, ring) in self.histories.iter_mut().zip(&source.histories) {
            copy.catch_up(ring);
        }
    }

    /// What is kept of `sensor`'s past, a sensor of the readings these
    /// rings were recorded from.
    #[must_use]
    pub fn series(&self, sensor: Sensor<'_>) -> Series<'_> {
        match sensor.kept() {
            Kept::Latest => Series::Latest,
            Kept::OverCap => Series::OverCap,
            Kept::Ring(at) => match self.ids.get(at) {
                Some(&id) if id == sensor.id() => Series::Kept(&self.histories[at]),
                _ => self
                    .ids
                    .iter()
                    .position(|&id| id == sensor.id())
                    .map_or(Series::NotYet, |at| Series::Kept(&self.histories[at])),
            },
        }
    }

    /// The rings of `sensors`, sensors wanted one after another (a
    /// widget's): those of them that keep a history, as one slice. Rings
    /// are laid out in the order their sensors were wanted, so these are
    /// side by side, and the series past [`MAX_KEPT`](super::MAX_KEPT) are
    /// the last. Empty when none keeps a ring, or the rings were not
    /// recorded from the readings `sensors` are of yet.
    #[must_use]
    pub fn run<'a>(&self, sensors: impl IntoIterator<Item = Sensor<'a>>) -> &[History<f64>] {
        let mut kept: Option<(usize, usize)> = None;
        for sensor in sensors {
            let Kept::Ring(at) = sensor.kept() else {
                continue;
            };
            if self.ids.get(at) != Some(&sensor.id()) {
                return &[];
            }
            kept = match kept {
                None => Some((at, at + 1)),
                Some((start, end)) if at == end => Some((start, end + 1)),
                // Never: a widget's sensors were wanted one after another.
                Some(_) => return &[],
            };
        }
        kept.map_or(&[], |(start, end)| &self.histories[start..end])
    }
}
