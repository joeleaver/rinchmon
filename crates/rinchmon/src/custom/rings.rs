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

/// One series' history, and the sensor it is of.
#[derive(Debug, PartialEq)]
struct Ring {
    id: u64,
    history: History<f64>,
}

impl Clone for Ring {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            history: self.history.clone(),
        }
    }

    /// Copies into the ring `self` has.
    fn clone_from(&mut self, source: &Self) {
        self.id = source.id;
        self.history.clone_from(&source.history);
    }
}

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
#[derive(Debug, PartialEq)]
pub struct Rings {
    /// How many samples each ring keeps.
    capacity: usize,
    /// The layout the rings were laid out for.
    generation: u64,
    /// The rings, in the layout's order.
    list: Vec<Ring>,
}

impl Clone for Rings {
    fn clone(&self) -> Self {
        Self {
            capacity: self.capacity,
            generation: self.generation,
            list: self.list.clone(),
        }
    }

    /// Copies into the rings `self` has: each copies into its own buffer.
    fn clone_from(&mut self, source: &Self) {
        self.capacity = source.capacity;
        self.generation = source.generation;
        self.list.clone_from(&source.list);
    }
}

impl Rings {
    /// No rings yet; those made will keep `capacity` samples each.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            generation: 0,
            list: Vec::new(),
        }
    }

    /// How many rings are kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether none is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Pushes each kept series' latest value from `readings`, first laying
    /// the rings out again when its sensors were resolved again.
    pub(crate) fn record(&mut self, readings: &Readings) {
        let layout = readings.layout();
        if self.generation != layout.generation {
            let mut old = std::mem::take(&mut self.list);
            let mut rings = Vec::with_capacity(layout.rings.len());
            for of in &layout.rings {
                let history = match old.iter().position(|ring| ring.id == of.id) {
                    Some(at) => old.swap_remove(at).history,
                    None => History::new(self.capacity),
                };
                rings.push(Ring { id: of.id, history });
            }
            self.list = rings;
            self.generation = layout.generation;
        }
        let values = readings.values();
        for (ring, of) in self.list.iter_mut().zip(&layout.rings) {
            ring.history
                .push(values.get(of.sensor).copied().unwrap_or(f64::NAN));
        }
    }

    /// Brings this copy of `source` up to date, copying only the samples
    /// pushed since. A ring that moved as the layout changed is found by
    /// its sensor, and still copies only what is new.
    pub(crate) fn catch_up(&mut self, source: &Self) {
        self.capacity = source.capacity;
        if self.generation == source.generation && self.list.len() == source.list.len() {
            for (copy, ring) in self.list.iter_mut().zip(&source.list) {
                copy.id = ring.id;
                copy.history.catch_up(&ring.history);
            }
            return;
        }
        let mut old = std::mem::take(&mut self.list);
        let mut rings = Vec::with_capacity(source.list.len());
        for ring in &source.list {
            match old.iter().position(|copy| copy.id == ring.id) {
                Some(at) => {
                    let mut copy = old.swap_remove(at);
                    copy.history.catch_up(&ring.history);
                    rings.push(copy);
                }
                None => rings.push(ring.clone()),
            }
        }
        self.list = rings;
        self.generation = source.generation;
    }

    /// What is kept of `sensor`'s past, a sensor of the readings these
    /// rings were recorded from.
    #[must_use]
    pub fn series(&self, sensor: Sensor<'_>) -> Series<'_> {
        match sensor.kept() {
            Kept::Latest => Series::Latest,
            Kept::OverCap => Series::OverCap,
            Kept::Ring(at) => {
                let id = sensor.id();
                let ring = match self.list.get(at) {
                    Some(ring) if ring.id == id => Some(ring),
                    _ => self.list.iter().find(|ring| ring.id == id),
                };
                ring.map_or(Series::NotYet, |ring| Series::Kept(&ring.history))
            }
        }
    }
}
