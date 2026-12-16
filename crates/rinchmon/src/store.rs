//! The window's histories: one fixed-size ring per series the graphs draw,
//! filled from each [`Frame`] exactly once.
//!
//! Every ring is made when the store is, at the capacity the settings ask
//! for ([`Settings::capacity`](crate::settings::Settings::capacity)), and
//! never grows. Only a GPU coming or going makes or drops a ring. A value
//! that could not be read is pushed as a gap, so every ring stays in step
//! with the samples.

use std::time::SystemTime;

use crate::biggest::Biggest;
use crate::custom::Rings;
use crate::frame::{Device, Frame, bytes};
use crate::graph::Samples;
use crate::history::History;
use crate::process_graphs::ProcessGraphs;

/// The Load graph's series, stacked in this order: threads using a CPU,
/// waiting for one, and blocked on I/O.
pub const LOAD_SERIES: usize = 3;
/// The Memory graph's series, stacked in this order: programs, zram's
/// store, the cache, free RAM, and swap in use, so that swap sits above the
/// RAM there is.
pub const MEMORY_SERIES: usize = 5;
/// The zram-store series of the Memory graph.
pub const MEMORY_ZRAM: usize = 1;
/// The free-RAM series of the Memory graph, which is stacked but not drawn.
pub const MEMORY_FREE: usize = 3;
/// The swap series of the Memory graph.
pub const MEMORY_SWAP: usize = 4;

/// One GPU's history.
#[derive(Debug, PartialEq)]
pub struct GpuHistory {
    /// Its card (`card1`).
    pub key: String,
    /// How busy it was, in percent.
    pub busy: History<f64>,
}

/// Every history the window draws.
#[derive(Debug, PartialEq)]
pub struct Store {
    /// Threads using a CPU, waiting for one, and blocked on I/O.
    pub load: Samples,
    /// Memory, in bytes: see [`MEMORY_SERIES`].
    pub memory: Samples,
    /// The share of time some task stalled on CPU, memory and I/O, in
    /// percent.
    pub pressure: Samples,
    /// Bytes read and written a second, every whole disk together.
    pub disks: Samples,
    /// Bytes received and sent a second, every physical interface together.
    pub net: Samples,
    /// The hottest CPU, GPU, drive, memory and other temperatures, in
    /// degrees Celsius ([`Device::ALL`]'s order).
    pub temperatures: Samples,
    /// Each GPU's, in the frame's order.
    pub gpus: Vec<GpuHistory>,
    /// The frame generation of the GPU list the rings were made for.
    gpus_generation: Option<u64>,
    /// When the latest frame was recorded.
    pub latest: Option<SystemTime>,
    /// Which memory series the machine had at each sample, as bits in
    /// series order: no zram store without zram, nothing swapped out
    /// without swap.
    pub memory_had: History<u8>,
    /// Which kinds of device had a line in the Temperatures graph at each
    /// sample ([`Frame::sensed`]), as bits in series order.
    pub temperatures_had: History<u8>,
    /// The biggest apps at each sample, for the Load and Memory readouts.
    pub biggest: Biggest,
    /// The history of the process whose detail view is open.
    pub process: ProcessGraphs,
    /// The histories of the series the custom cards' widgets graph.
    pub custom: Rings,
}

impl Clone for GpuHistory {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            busy: self.busy.clone(),
        }
    }

    /// Copies `source` into this history's buffers.
    fn clone_from(&mut self, source: &Self) {
        self.key.clone_from(&source.key);
        self.busy.clone_from(&source.busy);
    }
}

impl GpuHistory {
    /// Brings this copy of `source` up to date: only the samples pushed
    /// since are copied, when it is a copy of the same GPU's ring.
    fn catch_up(&mut self, source: &Self) {
        self.key.clone_from(&source.key);
        self.busy.catch_up(&source.busy);
    }
}

impl Clone for Store {
    fn clone(&self) -> Self {
        let mut store = Self::new(self.capacity());
        store.clone_from(self);
        store
    }

    /// Copies `source` into this store's buffers: once the GPUs are the
    /// same and the capacity is, this allocates nothing.
    fn clone_from(&mut self, source: &Self) {
        self.load.clone_from(&source.load);
        self.memory.clone_from(&source.memory);
        self.pressure.clone_from(&source.pressure);
        self.disks.clone_from(&source.disks);
        self.net.clone_from(&source.net);
        self.temperatures.clone_from(&source.temperatures);
        self.gpus.clone_from(&source.gpus);
        self.gpus_generation = source.gpus_generation;
        self.latest = source.latest;
        self.memory_had.clone_from(&source.memory_had);
        self.temperatures_had.clone_from(&source.temperatures_had);
        self.biggest.clone_from(&source.biggest);
        self.process.clone_from(&source.process);
        self.custom.clone_from(&source.custom);
    }
}

impl Store {
    /// Brings this copy of `source` up to date, as the window does on each
    /// ring.
    ///
    /// **A copy must never be pushed to directly.** Only `source` is
    /// recorded into; a sample pushed into the copy would make its rings
    /// disagree with `source`'s about what each holds, and the next catch
    /// up would copy too little.
    ///
    /// Each history copies only the samples pushed since it last caught up
    /// ([`History::catch_up`]), so what a ring costs depends on how many
    /// samples are new, not on how long the histories are. Once the GPUs
    /// are the same and the capacity is, it allocates nothing.
    pub fn catch_up(&mut self, source: &Self) {
        self.load.catch_up(&source.load);
        self.memory.catch_up(&source.memory);
        self.pressure.catch_up(&source.pressure);
        self.disks.catch_up(&source.disks);
        self.net.catch_up(&source.net);
        self.temperatures.catch_up(&source.temperatures);
        // Each GPU's copy is found by its card and moved to the GPU's
        // place, so a GPU that moved as others came or went still copies
        // only the samples since; a copy at a place another GPU took is
        // copied whole, its ring being another run.
        for (at, gpu) in source.gpus.iter().enumerate() {
            if let Some(found) = self.gpus[at.min(self.gpus.len())..]
                .iter()
                .position(|copy| copy.key == gpu.key)
            {
                self.gpus.swap(at, at + found);
            }
            match self.gpus.get_mut(at) {
                Some(copy) => copy.catch_up(gpu),
                None => self.gpus.push(gpu.clone()),
            }
        }
        self.gpus.truncate(source.gpus.len());
        self.gpus_generation = source.gpus_generation;
        self.latest = source.latest;
        self.memory_had.catch_up(&source.memory_had);
        self.temperatures_had.catch_up(&source.temperatures_had);
        self.biggest.catch_up(&source.biggest);
        self.process.catch_up(&source.process);
        self.custom.catch_up(&source.custom);
    }

    /// Empty histories of `capacity` samples each.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            load: Samples::new(LOAD_SERIES, capacity),
            memory: Samples::new(MEMORY_SERIES, capacity),
            pressure: Samples::new(3, capacity),
            disks: Samples::new(2, capacity),
            net: Samples::new(2, capacity),
            temperatures: Samples::new(Device::ALL.len(), capacity),
            gpus: Vec::new(),
            gpus_generation: None,
            latest: None,
            memory_had: History::new(capacity),
            temperatures_had: History::new(capacity),
            biggest: Biggest::new(capacity),
            process: ProcessGraphs::for_samples(capacity),
            custom: Rings::new(capacity),
        }
    }

    /// How many samples each history keeps.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.load.capacity()
    }

    /// Adds `frame`'s values, recorded at `at`, to every history.
    pub fn record(&mut self, frame: &Frame, at: SystemTime) {
        self.latest = Some(at);
        let sensed = frame.sensed();
        let mut memory_had = [true; MEMORY_SERIES];
        memory_had[MEMORY_ZRAM] = frame.has_zram();
        memory_had[MEMORY_SWAP] = frame.has_swap();
        self.memory_had.push(bits(memory_had));
        self.temperatures_had.push(bits(sensed));
        // Each figure on its own: one that cannot be read is a gap in its
        // band alone.
        let load = frame.load();
        let load = [load.using, load.waiting, load.io].map(|reading| reading.unwrap_or(f64::NAN));
        push(&mut self.load, Some(&load));

        let memory = frame.memory_split().map(|split| {
            let swapped = frame.swap_total().map_or(f64::NAN, |(used, _)| bytes(used));
            [
                bytes(split.programs),
                bytes(split.zram),
                bytes(split.cache),
                bytes(split.free),
                swapped,
            ]
        });
        push(&mut self.memory, memory.as_ref().map(<[f64; 5]>::as_slice));

        let pressure = frame.pressure.map(|reading| reading.unwrap_or(f64::NAN));
        push(&mut self.pressure, Some(&pressure));
        let disks = frame.disk_rates().map(|(read, write)| [read, write]);
        push(&mut self.disks, disks.as_ref().map(<[f64; 2]>::as_slice));
        let net = frame.net_rates().map(|(rx, tx)| [rx, tx]);
        push(&mut self.net, net.as_ref().map(<[f64; 2]>::as_slice));
        // Only the kinds with a line: a sensor of no known kind is not
        // drawn beside the known ones.
        let mut hottest = [f64::NAN; Device::ALL.len()];
        for ((slot, reading), line) in hottest.iter_mut().zip(frame.hottest()).zip(sensed) {
            if line {
                *slot = reading.unwrap_or(f64::NAN);
            }
        }
        push(&mut self.temperatures, Some(&hottest));

        self.record_gpus(frame);
        self.biggest.record(&frame.apps);
        self.process.record(&frame.opened, at);
        self.custom.record(&frame.custom);
    }

    /// Adds each GPU's busy share to its ring, first making a ring for a
    /// GPU that came and dropping that of one that went.
    fn record_gpus(&mut self, frame: &Frame) {
        if self.gpus_generation != Some(frame.gpus.generation) {
            self.gpus_generation = Some(frame.gpus.generation);
            let capacity = self.capacity();
            let mut kept = std::mem::take(&mut self.gpus);
            for gpu in &frame.gpus.list {
                let found = kept.iter().position(|history| history.key == gpu.head.key);
                self.gpus.push(match found {
                    Some(at) => kept.swap_remove(at),
                    None => GpuHistory {
                        key: gpu.head.key.clone(),
                        busy: History::new(capacity),
                    },
                });
            }
        }
        for (history, gpu) in self.gpus.iter_mut().zip(&frame.gpus.list) {
            history.busy.push(gpu.values.busy.unwrap_or(f64::NAN));
        }
    }

    /// The history of the GPU of card `key`.
    #[must_use]
    pub fn gpu(&self, key: &str) -> Option<&History<f64>> {
        self.gpus
            .iter()
            .find(|gpu| gpu.key == key)
            .map(|gpu| &gpu.busy)
    }
}

/// Pushes `values`, or a gap where there are none.
pub(crate) fn push(samples: &mut Samples, values: Option<&[f64]>) {
    match values.map(|values| samples.push(values)) {
        Some(Ok(())) => {}
        // Every caller passes as many values as the samples have series.
        Some(Err(_)) | None => samples.push_gap(),
    }
}

/// `flags` as bits, the first the lowest.
fn bits<const N: usize>(flags: [bool; N]) -> u8 {
    flags
        .iter()
        .enumerate()
        .fold(0, |bits, (which, &flag)| bits | (u8::from(flag) << which))
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
