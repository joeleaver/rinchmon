//! One column of a history ring ([`Points`](super::Points)): a value per
//! point, stored only once there is something to store.
//!
//! A column whose points have all been unknown holds nothing. One that may
//! stand for a run ([`push`](Column::push) is told when) holds nothing
//! either while its points are unknown up to some point and one value from
//! there on, as a kernel thread's memory and threads are. The first point
//! that breaks that allocates the column, once, filled with what the
//! points before it were.

/// A value a column holds: compared exactly, bit for bit, so a stored
/// value reads back as it was given.
pub(super) trait Value: Copy {
    /// What a point not known holds.
    const UNKNOWN: Self;

    /// Whether `self` and `other` are the same, bit for bit.
    fn same(self, other: Self) -> bool;
}

impl Value for [f32; 2] {
    const UNKNOWN: Self = [f32::NAN; 2];

    fn same(self, other: Self) -> bool {
        self[0].to_bits() == other[0].to_bits() && self[1].to_bits() == other[1].to_bits()
    }
}

impl Value for u32 {
    /// A count is always known; a point before a ring's first has none.
    const UNKNOWN: Self = 0;

    fn same(self, other: Self) -> bool {
        self == other
    }
}

/// Where a ring is: how many points it holds, of how many it can, and how
/// many it has been given in all. The point given `n`th (from 0) is in slot
/// `n % size`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place {
    pub(super) size: usize,
    pub(super) len: usize,
    pub(super) pushed: u64,
}

impl Place {
    /// The slot of the point given `index`th.
    pub(super) fn slot(self, index: u64) -> usize {
        usize::try_from(index % self.size as u64).unwrap_or(0)
    }
}

/// One column of a ring.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Column<T> {
    /// Every point so far unknown.
    Unknown,
    /// Points before the one given `from`th unknown, `value` from it on.
    Same { value: T, from: u64 },
    /// A value per slot.
    Stored(Box<[T]>),
}

impl<T: Value> Column<T> {
    /// The value of the point given `index`th, in its slot.
    pub(super) fn at(&self, index: u64, slot: usize) -> T {
        match self {
            Self::Unknown => T::UNKNOWN,
            Self::Same { value, from } => {
                if index >= *from {
                    *value
                } else {
                    T::UNKNOWN
                }
            }
            Self::Stored(values) => values[slot],
        }
    }

    /// Stores the column now, for a ring that has no points yet, when it
    /// holds nothing: the process has a value to give it.
    pub(super) fn store(&mut self, spares: &mut Vec<Box<[T]>>, size: usize) {
        if matches!(self, Self::Unknown) {
            *self = Self::Stored(column(spares, size, T::UNKNOWN));
        }
    }

    /// Sets the point given `place.pushed`th, in its slot, to `value`.
    /// `run` says whether the column may stand for a run of one value
    /// rather than be stored: a known value is otherwise the first it
    /// stores.
    pub(super) fn push(&mut self, value: T, place: Place, spares: &mut Vec<Box<[T]>>, run: bool) {
        let index = place.pushed;
        match self {
            Self::Unknown if value.same(T::UNKNOWN) => {}
            Self::Unknown if run => {
                *self = Self::Same { value, from: index };
            }
            Self::Same { value: same, .. } if value.same(*same) => {}
            Self::Unknown | Self::Same { .. } => {
                let mut values = column(spares, place.size, T::UNKNOWN);
                let held = u64::try_from(place.len).unwrap_or(u64::MAX);
                for earlier in index.saturating_sub(held)..index {
                    values[place.slot(earlier)] = self.at(earlier, 0);
                }
                values[place.slot(index)] = value;
                *self = Self::Stored(values);
            }
            Self::Stored(values) => values[place.slot(index)] = value,
        }
    }

    /// The bytes it holds on the heap.
    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Stored(values) => size_of_val(&**values),
            _ => 0,
        }
    }

    /// Gives its storage back to `spares`.
    pub(super) fn release(self, spares: &mut Vec<Box<[T]>>) {
        if let Self::Stored(values) = self {
            spares.push(values);
        }
    }
}

/// A column of `size` values, each `fill`: a spare one when there is one.
pub(super) fn column<T: Copy>(spares: &mut Vec<Box<[T]>>, size: usize, fill: T) -> Box<[T]> {
    match spares.pop() {
        Some(mut column) => {
            column.fill(fill);
            column
        }
        None => vec![fill; size].into_boxed_slice(),
    }
}
