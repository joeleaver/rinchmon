//! What small multiples draw: a small line per device, on one scale shared
//! by all of them or each on its own.

use std::fmt;

use crate::graph::{Scale, Unit, line_peak, write_line_path};
use crate::history::History;

use super::options::{Columns, MultiplesOptions, MultiplesScale};

/// Small multiples' drawing, from the rings of their sensors that keep one
/// ([`Rings::run`](crate::custom::Rings::run)), in their order: the
/// `which`th tile's line is the `which`th ring, and a tile past the cap
/// has none. Allocates nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiplesModel {
    /// Their options.
    pub options: MultiplesOptions,
    /// How their values are written: their first sensor's unit.
    pub unit: Unit,
}

impl MultiplesModel {
    /// The top of tile `which`'s scale: a round number above the highest
    /// value of every tile when the scale is shared, so they compare
    /// fairly, or of its own otherwise.
    #[must_use]
    pub fn top(self, run: &[History<f64>], which: usize) -> f64 {
        let peak = match self.options.scale {
            MultiplesScale::Shared => line_peak(run),
            MultiplesScale::Own => run
                .get(which)
                .map_or(0.0, |history| line_peak(std::slice::from_ref(history))),
        };
        Scale::Auto.top(peak, self.unit)
    }

    /// Writes tile `which`'s line as a path `d`, from 0 to `top`; nothing
    /// for a tile with no ring in `run`.
    ///
    /// # Errors
    ///
    /// Only what `out` returns.
    pub fn write_tile(
        self,
        out: &mut impl fmt::Write,
        run: &[History<f64>],
        which: usize,
        top: f64,
        stride: usize,
    ) -> fmt::Result {
        match run.get(which) {
            Some(history) => write_line_path(out, history, 0.0, top, stride),
            None => Ok(()),
        }
    }

    /// The tiles' grid columns, as a style: as many as fit, each at least
    /// `min` pixels wide, or the number the options give.
    #[must_use]
    pub fn columns(self, min: u32) -> String {
        match self.options.columns {
            Columns::Fit => {
                format!("grid-template-columns: repeat(auto-fill, minmax({min}px, 1fr))")
            }
            Columns::Count(count) => {
                format!("grid-template-columns: repeat({count}, minmax(0, 1fr))")
            }
        }
    }
}
