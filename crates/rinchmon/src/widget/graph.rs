//! What a graph widget draws: its sensors' rings as lines, areas or
//! stacked bands, on a scale, with a mark where a sensor's line began on
//! a new device.

use std::fmt;

use crate::custom::{Began, Sensor};
use crate::graph::{
    Colour, Scale, Stack, Unit, VIEW_HEIGHT, line_peak, write_line_path, write_stacked_area_path,
    write_stacked_top_path, x_of,
};
use crate::history::History;

use super::options::{GraphOptions, GraphScale, Style};

/// The colours a graph's lines are drawn in, its first sensor's first:
/// as many as a graph names ([`MAX_GRAPHED`](super::MAX_GRAPHED)), from
/// the stylesheet's, no two the same in either scheme.
pub const PALETTE: [Colour; super::MAX_GRAPHED] = [
    Colour::IoRead,
    Colour::IoWrite,
    Colour::MemCache,
    Colour::LoadIo,
    Colour::Gpu,
    Colour::MemKernel,
    Colour::MemZram,
    Colour::TempOther,
];

/// The colour of a graph's `which`th line.
#[must_use]
pub const fn colour(which: usize) -> Colour {
    PALETTE[which % PALETTE.len()]
}

/// A graph widget's drawing, from the rings of its sensors that keep one
/// ([`Rings::run`](crate::custom::Rings::run)), in their order: the
/// `which`th sensor's line is the `which`th ring, and a sensor past the
/// cap has none. Everything here writes into a [`fmt::Write`] and
/// allocates nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphModel {
    /// Its options.
    pub options: GraphOptions,
    /// How its values are written: its first sensor's unit.
    pub unit: Unit,
}

impl GraphModel {
    /// The bottom and top of the scale for `run`.
    ///
    /// A filled area or a band stands on 0, so an area or stacked graph's
    /// scale starts at 0 even when a fixed scale gives another bottom: only
    /// lines are drawn from a fixed scale's bottom. An automatic scale
    /// tops out at a round number above the highest line, or the highest
    /// top of the stack.
    #[must_use]
    pub fn scale(self, run: &[History<f64>]) -> (f64, f64) {
        let auto = || {
            let peak = match self.options.style {
                Style::Stacked => Stack::of(run).peak(),
                Style::Line | Style::Area => line_peak(run),
            };
            (0.0, Scale::Auto.top(peak, self.unit))
        };
        let (floor, top) = match self.options.scale {
            GraphScale::Fixed { min, max } => (min, max),
            GraphScale::Range if self.unit == Unit::Percent => (0.0, 100.0),
            GraphScale::Range | GraphScale::Auto => auto(),
        };
        match self.options.style {
            Style::Line => (floor, top),
            Style::Area | Style::Stacked => (0.0, top),
        }
    }

    /// Writes series `which`'s line as a path `d`, or the top edge of its
    /// band; nothing for a series with no ring in `run`.
    ///
    /// # Errors
    ///
    /// Only what `out` returns.
    pub fn write_edge(
        self,
        out: &mut impl fmt::Write,
        run: &[History<f64>],
        which: usize,
        (floor, top): (f64, f64),
        stride: usize,
    ) -> fmt::Result {
        let Some(history) = run.get(which) else {
            return Ok(());
        };
        match self.options.style {
            Style::Line | Style::Area => write_line_path(out, history, floor, top, stride),
            Style::Stacked => write_stacked_top_path(out, Stack::of(run), which, top, stride),
        }
    }

    /// Writes series `which`'s filled area or band as a path `d`; nothing
    /// for a line, or a series with no ring in `run`.
    ///
    /// # Errors
    ///
    /// Only what `out` returns.
    pub fn write_fill(
        self,
        out: &mut impl fmt::Write,
        run: &[History<f64>],
        which: usize,
        top: f64,
        stride: usize,
    ) -> fmt::Result {
        let Some(history) = run.get(which) else {
            return Ok(());
        };
        match self.options.style {
            Style::Line => Ok(()),
            Style::Area => {
                let alone = Stack::of(std::slice::from_ref(history));
                write_stacked_area_path(out, alone, 0, top, stride)
            }
            Style::Stacked => write_stacked_area_path(out, Stack::of(run), which, top, stride),
        }
    }
}

/// Writes, as a path `d`, the upright line that marks where `sensor`'s
/// ring began on a new device ([`Began::NewDevice`]): at its first sample,
/// while `history`, its ring, still holds it. Nothing otherwise, and
/// nothing for a ring that began with its sensor.
///
/// # Errors
///
/// Only what `out` returns.
pub fn write_began(
    out: &mut impl fmt::Write,
    sensor: Sensor<'_>,
    history: &History<f64>,
) -> fmt::Result {
    let holds_first = history.pushed() == history.len() as u64;
    if sensor.began() != Began::NewDevice || history.is_empty() || !holds_first {
        return Ok(());
    }
    let x = x_of(history.capacity(), history.len(), 0);
    write!(out, "M{x},0 L{x},{VIEW_HEIGHT}")
}
