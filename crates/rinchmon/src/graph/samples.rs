//! The samples a graph draws: one [`History`] per series, pushed together.

use crate::history::History;

/// One history per series of a graph, all of the same capacity and length.
///
/// Every series gets a value at every sample, so the histories stay in step:
/// the `i`th sample of one is from the same moment as the `i`th of another.
#[derive(Debug, PartialEq)]
pub struct Samples {
    /// One history per series, in the graph's series order.
    series: Box<[History<f64>]>,
}

/// [`Samples::push`] was given a different number of values than there are
/// series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a sample has {given} values for {expected} series")]
pub struct WidthMismatch {
    /// How many series the samples hold.
    pub expected: usize,
    /// How many values were given.
    pub given: usize,
}

impl Samples {
    /// Room for the last `capacity` samples of `series` series.
    ///
    /// Everything is allocated here; pushing allocates nothing.
    #[must_use]
    pub fn new(series: usize, capacity: usize) -> Self {
        Self {
            series: (0..series).map(|_| History::new(capacity)).collect(),
        }
    }

    /// Appends one value per series, dropping the oldest sample when full.
    ///
    /// # Errors
    ///
    /// [`WidthMismatch`] when `values` does not hold one value per series;
    /// nothing is pushed then.
    pub fn push(&mut self, values: &[f64]) -> Result<(), WidthMismatch> {
        if values.len() != self.series.len() {
            return Err(WidthMismatch {
                expected: self.series.len(),
                given: values.len(),
            });
        }
        for (history, &value) in self.series.iter_mut().zip(values) {
            history.push(value);
        }
        Ok(())
    }

    /// Appends a missing sample to every series, drawn as a gap.
    pub fn push_gap(&mut self) {
        for history in &mut self.series {
            history.push(f64::NAN);
        }
    }

    /// Empties every series, keeping their rings.
    pub fn clear(&mut self) {
        for history in &mut self.series {
            history.clear();
        }
    }

    /// Brings this copy of `source` up to date, copying only the samples
    /// pushed since: see [`History::catch_up`].
    pub fn catch_up(&mut self, source: &Self) {
        if self.series.len() == source.series.len() {
            for (copy, history) in self.series.iter_mut().zip(&source.series) {
                copy.catch_up(history);
            }
        } else {
            self.clone_from(source);
        }
    }

    /// The histories, one per series.
    #[must_use]
    pub fn series(&self) -> &[History<f64>] {
        &self.series
    }

    /// How many samples each series can hold.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.series.first().map_or(1, History::capacity)
    }

    /// How many samples each series holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.series.first().map_or(0, History::len)
    }

    /// Whether nothing has been pushed yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Clone for Samples {
    fn clone(&self) -> Self {
        Self {
            series: self.series.clone(),
        }
    }

    /// Copies `source` into these histories, allocating nothing when they
    /// have as many series of the same size.
    fn clone_from(&mut self, source: &Self) {
        self.series.clone_from(&source.series);
    }
}

impl Default for Samples {
    /// No series, room for one sample.
    fn default() -> Self {
        Self::new(0, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::{Samples, WidthMismatch};

    #[test]
    fn values_go_to_their_series_in_step() {
        let mut samples = Samples::new(2, 3);
        assert!(samples.is_empty());
        samples.push(&[1.0, 10.0]).unwrap();
        samples.push(&[2.0, 20.0]).unwrap();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples.capacity(), 3);
        let series = samples.series();
        assert_eq!(series[0].iter().collect::<Vec<_>>(), [1.0, 2.0]);
        assert_eq!(series[1].iter().collect::<Vec<_>>(), [10.0, 20.0]);
    }

    #[test]
    fn a_gap_is_missing_in_every_series() {
        let mut samples = Samples::new(2, 3);
        samples.push(&[1.0, 10.0]).unwrap();
        samples.push_gap();
        assert_eq!(samples.len(), 2);
        assert!(
            samples
                .series()
                .iter()
                .all(|s| s.latest().unwrap().is_nan())
        );
    }

    #[test]
    fn a_sample_of_the_wrong_width_pushes_nothing() {
        let mut samples = Samples::new(2, 3);
        assert_eq!(
            samples.push(&[1.0]),
            Err(WidthMismatch {
                expected: 2,
                given: 1
            })
        );
        assert!(samples.is_empty());
    }
}
