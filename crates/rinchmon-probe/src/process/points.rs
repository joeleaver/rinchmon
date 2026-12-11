//! One process's history ring, kept as columns ([`Column`]): its CPU
//! always, and its memory, storage I/O and threads once it has something
//! to put in them.
//!
//! Much of what a history could hold is never known, or never moves.
//! Another user's process has its memory and I/O unreadable without
//! privilege, and a kernel thread its I/O; their columns stay unknown and
//! take nothing. A kernel thread has no memory of its own (no address
//! space: its memory reads as none once read) and is one task, so its
//! memory and threads stand for a run of one value; its ring is its CPU
//! alone, and its I/O when that can be read (by root or a tracer). A ring
//! reads back exactly what it was given either way: a column is stored as
//! soon as a point breaks what it stood for.
//!
//! A process's columns are taken when its ring is, for what it already
//! has values for, or at the first point that needs them: once in its
//! life, not as it runs. They come from [`Spares`], where a ring's columns
//! go back when its process ends, so a process that starts as another ends
//! takes that one's storage.

use super::Process;
use super::column::{Column, Place, column};

/// One point of a process's history. A value not known is NaN.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// The CPU it used, in threads' worth (1.0 is one thread's worth over
    /// the whole span), on average over the span.
    pub using: f32,
    /// Its proportional memory (PSS) in bytes, as last read by the end of
    /// the span; NaN until it is first read, the resident figure that
    /// stands in for it until then not being comparable.
    pub ram: f32,
    /// Its proportional swap (`SwapPss`) in bytes, likewise.
    pub swap: f32,
    /// Bytes it caused to be read from storage a second, on average over
    /// the span; NaN when its I/O could not be read at both ends (another
    /// user's process, a kernel thread, or one that started within it).
    pub read: f32,
    /// Bytes it caused to be written to storage a second, likewise.
    pub write: f32,
    /// Its threads at the end of the span.
    pub threads: u32,
}

impl Default for Point {
    /// Nothing known.
    fn default() -> Self {
        Self {
            using: f32::NAN,
            ram: f32::NAN,
            swap: f32::NAN,
            read: f32::NAN,
            write: f32::NAN,
            threads: 0,
        }
    }
}

/// Columns of rings whose processes ended, kept for the next to start. All
/// are as long as the rings of the histories that keep them.
#[derive(Debug, Default)]
pub(super) struct Spares {
    using: Vec<Box<[f32]>>,
    /// Memory (RAM and swap) and I/O (read and written) columns alike.
    pairs: Vec<Box<[[f32; 2]]>>,
    threads: Vec<Box<[u32]>>,
}

impl Spares {
    /// How many CPU columns are kept: one a ring.
    pub(super) fn rings(&self) -> usize {
        self.using.len()
    }

    /// Frees all but `most` of each kind of column.
    pub(super) fn truncate(&mut self, most: usize) {
        self.using.truncate(most);
        self.pairs.truncate(most);
        self.threads.truncate(most);
    }
}

/// The last points of one process, oldest dropped first. Two are equal
/// when they hold the same points and could hold as many, however their
/// columns keep them.
#[derive(Debug, Clone)]
pub struct Points {
    using: Box<[f32]>,
    /// RAM and swap.
    memory: Column<[f32; 2]>,
    /// Bytes read and written a second.
    io: Column<[f32; 2]>,
    threads: Column<u32>,
    /// Whether it is a kernel thread's, whose memory (none) and threads
    /// (one) stand for a run rather than being stored.
    kernel: bool,
    /// Points given in all; the next goes in slot `pushed % capacity`.
    pushed: u64,
    len: usize,
}

impl PartialEq for Points {
    fn eq(&self, other: &Self) -> bool {
        self.capacity() == other.capacity() && self.iter().eq(other.iter())
    }
}

impl Points {
    /// A ring with no storage, which allocates nothing: a process's until
    /// it is given one ([`taken`](Self::taken)).
    pub(super) fn unallocated() -> Self {
        Self {
            using: Box::default(),
            memory: Column::Unknown,
            io: Column::Unknown,
            threads: Column::Unknown,
            kernel: false,
            pushed: 0,
            len: 0,
        }
    }

    /// An empty ring of `capacity` points (at least one) for `process`,
    /// its columns taken from `spares` when there are some. Those the
    /// process already has values for are taken now, so its first point
    /// need not take them: its memory once read, its I/O once readable,
    /// and its threads, unless it is a kernel thread.
    pub(super) fn taken(capacity: usize, process: &Process, spares: &mut Spares) -> Self {
        let size = capacity.max(1);
        let kernel = process.stat().kernel_thread;
        let mut points = Self {
            using: column(&mut spares.using, size, f32::NAN),
            kernel,
            ..Self::unallocated()
        };
        if process.proportional() && !kernel {
            points.memory.store(&mut spares.pairs, size);
        }
        if process.io().is_ok() {
            points.io.store(&mut spares.pairs, size);
        }
        if !kernel {
            points.threads.store(&mut spares.threads, size);
        }
        points
    }

    /// Gives its columns back to `spares`.
    pub(super) fn release(self, spares: &mut Spares) {
        if !self.using.is_empty() {
            spares.using.push(self.using);
        }
        self.memory.release(&mut spares.pairs);
        self.io.release(&mut spares.pairs);
        self.threads.release(&mut spares.threads);
    }

    /// Adds `point`, dropping the oldest when full; a column it is the
    /// first to need is taken from `spares`.
    pub(super) fn push(&mut self, point: Point, spares: &mut Spares) {
        let place = Place {
            size: self.using.len(),
            len: self.len,
            pushed: self.pushed,
        };
        self.using[place.slot(self.pushed)] = point.using;
        let run = self.kernel;
        let memory = [point.ram, point.swap];
        self.memory.push(memory, place, &mut spares.pairs, run);
        let io = [point.read, point.write];
        self.io.push(io, place, &mut spares.pairs, false);
        self.threads
            .push(point.threads, place, &mut spares.threads, run);
        self.pushed += 1;
        self.len = (self.len + 1).min(place.size);
    }

    /// How many points it can hold.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.using.len()
    }

    /// How many points it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The bytes its columns take on the heap.
    #[must_use]
    pub fn bytes(&self) -> usize {
        size_of_val(&*self.using) + self.memory.bytes() + self.io.bytes() + self.threads.bytes()
    }

    /// The point given `index`th.
    fn at(&self, index: u64) -> Point {
        let place = Place {
            size: self.using.len(),
            len: self.len,
            pushed: self.pushed,
        };
        let slot = place.slot(index);
        let [ram, swap] = self.memory.at(index, slot);
        let [read, write] = self.io.at(index, slot);
        Point {
            using: self.using[slot],
            ram,
            swap,
            read,
            write,
            threads: self.threads.at(index, slot),
        }
    }

    /// The points, oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Point> + ExactSizeIterator {
        let oldest = self.pushed - self.len as u64;
        (0..self.len).map(move |index| self.at(oldest + index as u64))
    }
}

#[cfg(test)]
#[path = "points_tests.rs"]
mod tests;
