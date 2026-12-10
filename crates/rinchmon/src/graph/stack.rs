//! How a stacked graph's bands sit on each other: [`Stack`].

use super::geometry::present;
use crate::history::History;

/// A stacked graph's histories, the first at the bottom, and which of them
/// the machine had at each sample.
///
/// A series the machine did not have at a sample is left out of the stack
/// there: it is not drawn, and the bands above sit on those below it. That
/// is not a missing sample. A series the machine has but could not read is
/// a gap, and the bands above it are gaps too, since where they sit is not
/// known.
#[derive(Debug, Clone, Copy)]
pub struct Stack<'a> {
    /// The histories, bottom first.
    pub series: &'a [History<f64>],
    /// Which series the machine had at each sample, as bits in series
    /// order; `None` for a graph that always has all of them.
    pub had: Option<&'a History<u8>>,
}

impl<'a> Stack<'a> {
    /// A stack of `series` the machine always has.
    #[must_use]
    pub fn of(series: &'a [History<f64>]) -> Self {
        Self { series, had: None }
    }

    /// A stack of `series`, which the machine had as `had` says.
    #[must_use]
    pub fn had(series: &'a [History<f64>], had: Option<&'a History<u8>>) -> Self {
        Self { series, had }
    }

    /// Whether the machine had series `which` at the `index`th sample. A
    /// sample `had` does not cover counts as had.
    #[must_use]
    pub fn has(self, which: usize, index: usize) -> bool {
        self.had
            .and_then(|had| had.get(index))
            .is_none_or(|bits| bits & (1 << which) != 0)
    }

    /// The bottom and top of series `which`'s band at the `index`th sample.
    /// A value below 0 counts as 0.
    ///
    /// `None` where the machine did not have this series, and, a gap, where
    /// it or one under it that the machine had has no sample: without it,
    /// where this band sits is not known.
    ///
    /// # Panics
    ///
    /// If `which` is not a series index.
    #[must_use]
    pub fn band(self, which: usize, index: usize) -> Option<(f64, f64)> {
        if !self.has(which, index) {
            return None;
        }
        let mut bottom = 0.0;
        for (under, history) in self.series[..which].iter().enumerate() {
            if self.has(under, index) {
                bottom += history.get(index).and_then(present)?.max(0.0);
            }
        }
        let height = self.series[which].get(index).and_then(present)?.max(0.0);
        Some((bottom, bottom + height))
    }

    /// The highest top of any band at any sample: what the graph's
    /// automatic scale must reach. A band that is a gap ends the stack
    /// there; one the machine did not have is passed over.
    #[must_use]
    pub fn peak(self) -> f64 {
        let len = self.series.first().map_or(0, History::len);
        (0..len)
            .map(|index| {
                let mut height = 0.0;
                for (which, history) in self.series.iter().enumerate() {
                    if !self.has(which, index) {
                        continue;
                    }
                    match history.get(index).and_then(present) {
                        Some(value) => height += value.max(0.0),
                        None => break,
                    }
                }
                height
            })
            .fold(0.0, f64::max)
    }
}
