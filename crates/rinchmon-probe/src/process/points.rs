//! One process's history ring, kept as columns ([`Column`]): its CPU,
//! memory, storage I/O and threads, each stored only once it has more than
//! one value to hold.
//!
//! Much of what a history could hold is never known, or never moves.
//! Another user's process has its memory and I/O unreadable without
//! privilege, and a kernel thread its I/O; their columns stay unknown and
//! take nothing. A column whose points are unknown up to some point and
//! one value from there on stands for that run rather than being stored:
//! a process that sleeps uses no CPU and reads and writes nothing, point
//! after point; one with a single thread keeps it; a kernel thread has no
//! memory of its own (no address space: its memory reads as none once
//! read). On a desktop most processes sleep, so most rings store little or
//! nothing. A ring reads back exactly what it was given either way: a
//! column is stored as soon as a point breaks the run it stood for.
//!
//! A column is taken at the first point that breaks its run: once in its
//! process's life, not on every point. Columns come from [`Spares`], where
//! a ring's columns go back when its process ends, so a process that
//! starts as another ends takes that one's storage.

use super::column::{Column, Place};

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
    /// How many columns are kept, of every kind.
    pub(super) fn columns(&self) -> usize {
        self.using.len() + self.pairs.len() + self.threads.len()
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
    /// The CPU used.
    using: Column<f32>,
    /// RAM and swap.
    memory: Column<[f32; 2]>,
    /// Bytes read and written a second.
    io: Column<[f32; 2]>,
    threads: Column<u32>,
    /// How many points it holds at most; 0 for a ring not given yet.
    size: usize,
    /// Points given in all; the next goes in slot `pushed % size`.
    pushed: u64,
    len: usize,
}

impl PartialEq for Points {
    fn eq(&self, other: &Self) -> bool {
        self.capacity() == other.capacity() && self.iter().eq(other.iter())
    }
}

impl Points {
    /// A ring that holds no points and can hold none: a process's until it
    /// is given one ([`new`](Self::new)). It allocates nothing.
    pub(super) fn unallocated() -> Self {
        Self::new(0)
    }

    /// An empty ring of `capacity` points. It allocates nothing: a column
    /// is taken at the first point that needs it ([`push`](Self::push)).
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            using: Column::Unknown,
            memory: Column::Unknown,
            io: Column::Unknown,
            threads: Column::Unknown,
            size: capacity,
            pushed: 0,
            len: 0,
        }
    }

    /// Gives its columns back to `spares`.
    pub(super) fn release(self, spares: &mut Spares) {
        self.using.release(&mut spares.using);
        self.memory.release(&mut spares.pairs);
        self.io.release(&mut spares.pairs);
        self.threads.release(&mut spares.threads);
    }

    /// Adds `point`, dropping the oldest when full; a column it is the
    /// first to need is taken from `spares`. Not for a ring that can hold
    /// none.
    pub(super) fn push(&mut self, point: Point, spares: &mut Spares) {
        debug_assert!(self.size > 0, "pushed to a ring that holds nothing");
        let place = self.place();
        self.using.push(point.using, place, &mut spares.using);
        let memory = [point.ram, point.swap];
        self.memory.push(memory, place, &mut spares.pairs);
        let io = [point.read, point.write];
        self.io.push(io, place, &mut spares.pairs);
        self.threads.push(point.threads, place, &mut spares.threads);
        self.pushed += 1;
        self.len = (self.len + 1).min(place.size);
    }

    /// Where the ring is.
    fn place(&self) -> Place {
        Place {
            size: self.size,
            len: self.len,
            pushed: self.pushed,
        }
    }

    /// How many points it can hold.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.size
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
        self.using.bytes() + self.memory.bytes() + self.io.bytes() + self.threads.bytes()
    }

    /// How many of its columns are stored.
    pub(super) fn columns(&self) -> usize {
        usize::from(self.using.bytes() > 0)
            + usize::from(self.memory.bytes() > 0)
            + usize::from(self.io.bytes() > 0)
            + usize::from(self.threads.bytes() > 0)
    }

    /// The point given `index`th.
    fn at(&self, index: u64) -> Point {
        let slot = self.place().slot(index);
        let [ram, swap] = self.memory.at(index, slot);
        let [read, write] = self.io.at(index, slot);
        Point {
            using: self.using.at(index, slot),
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
