//! The widgets a custom card holds, as a layout file defines them, and
//! what each shows of the readings and rings it reads.
//!
//! A widget has a type, its sensors (names, any of them a selector, `*`
//! for the device) and options of its type (design §1.2):
//!
//! - [`Kind::Graph`]: 1–8 sensors over time, as lines, filled areas or
//!   stacked bands.
//! - [`Kind::Multiples`]: a small line per device of its selectors, in a
//!   grid, on one shared scale or each on its own.
//! - [`Kind::Ranked`]: a bar per device of its selectors, busiest on top.
//! - [`Kind::Text`]: 1–20 `label  value` lines.
//!
//! A widget of a type, or with an option, this build doesn't know is
//! [`Kind::Unsupported`], and shows so: the file keeps it as it was.
//!
//! What a widget shows is worked out here, apart from the window, from
//! the frame's [`Readings`](crate::custom::Readings) and the store's
//! [`Rings`](crate::custom::Rings): the window draws it, and the tests
//! check it. A widget declares its sensors once, when the layout is laid
//! out ([`Widget::declare`]), and is given a [`Bound`] that reads them by
//! [`WantId`] on every sample, never by name. Reading allocates nothing.

mod graph;
#[cfg(test)]
mod graph_tests;
mod label;
#[cfg(test)]
mod label_tests;
mod multiples;
mod options;
mod parse;
#[cfg(test)]
mod parse_tests;
mod ranked;
#[cfg(test)]
mod ranked_tests;
#[cfg(test)]
mod test_support;

use rinchmon_probe::names::{Quantity, Selector, SensorName};

use crate::custom::{Keep, Readings, SeenAs, Sensor, Want, WantId, Wanted};

pub use graph::{GraphModel, PALETTE, colour, write_began};
pub use label::{Described, Presence, Reading, caption, describe, noun, unit};
pub use multiples::MultiplesModel;
pub use options::{Columns, GraphOptions, GraphScale, Height, MultiplesOptions, MultiplesScale};
pub use options::{Order, RankedOptions, ShowName, Style};
pub use parse::widget;
pub use ranked::RankedModel;

/// The most sensors a graph names.
pub const MAX_GRAPHED: usize = 8;

/// The most sensors a text widget names.
pub const MAX_LINES: usize = 20;

/// One of a widget's sensors, as the file names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Named {
    /// One sensor: a device by its key, or a class's total. How the device
    /// was last seen, when the file says, is shown while it is missing.
    One {
        /// Its name.
        name: SensorName,
        /// How its device was last seen, from the file's `seen`.
        seen: Option<SeenAs>,
    },
    /// Each device of a class that the selector takes.
    Each(Selector),
}

impl Named {
    /// What it follows.
    #[must_use]
    pub fn quantity(&self) -> Quantity {
        match self {
            Self::One { name, .. } => name.quantity(),
            Self::Each(selector) => selector.quantity(),
        }
    }

    /// The want that asks for it, keeping `keep`.
    fn want(&self, keep: Keep) -> Want {
        match self {
            Self::One { name, seen } => {
                let want = Want::name(name.clone(), keep);
                match seen {
                    Some(seen) => want.last_seen_as(seen.clone()),
                    None => want,
                }
            }
            Self::Each(selector) => Want::selector(selector.clone(), keep),
        }
    }
}

/// What a widget is, with its type's options.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Its sensors over time.
    Graph(GraphOptions),
    /// A small line per device.
    Multiples(MultiplesOptions),
    /// A bar per device, sorted.
    Ranked(RankedOptions),
    /// A line of label and value per sensor.
    Text,
    /// A widget this build can't show: why, to show in its place.
    Unsupported(Unsupported),
}

/// Why a widget can't be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsupported {
    /// It is of a type, names a sensor, or has an option or value, that
    /// this build doesn't know: one from a later rinchmon.
    ByThisVersion,
    /// What the file says of it can't be a widget: why.
    Invalid(String),
}

/// A widget: its type and options, and its sensors.
#[derive(Debug, Clone, PartialEq)]
pub struct Widget {
    /// Its type and options.
    pub kind: Kind,
    /// Its sensors, in the file's order.
    pub sensors: Vec<Named>,
}

impl Widget {
    /// How much of its sensors it shows: a graph's and small multiples'
    /// history, the others' latest value. `None` for a widget that can't
    /// be shown, which wants nothing.
    #[must_use]
    pub fn keep(&self) -> Option<Keep> {
        match self.kind {
            Kind::Graph(_) | Kind::Multiples(_) => Some(Keep::History),
            Kind::Ranked(_) | Kind::Text => Some(Keep::Latest),
            Kind::Unsupported(_) => None,
        }
    }

    /// Adds its sensors to `wanted`, one want each and one after another,
    /// and says what reads them back once `wanted` was set as `version`
    /// ([`SharedWanted::set`](crate::custom::SharedWanted::set)).
    pub fn declare(&self, wanted: &mut Wanted) -> Declared {
        let ids = match self.keep() {
            Some(keep) => self
                .sensors
                .iter()
                .map(|named| wanted.push(named.want(keep)))
                .collect(),
            None => Box::default(),
        };
        Declared { ids }
    }
}

/// A widget's wants in a wanted set not yet set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declared {
    ids: Box<[WantId]>,
}

impl Declared {
    /// What reads them from the readings of the set as `version`.
    #[must_use]
    pub fn bound(self, version: u64) -> Bound {
        Bound {
            version,
            ids: self.ids,
        }
    }
}

/// The sensor at `index` in `readings`, while they are of `generation`:
/// a widget's row reads its value so, and none once its sensors were
/// resolved again.
#[must_use]
pub fn sensor_at(readings: &Readings, generation: u64, index: usize) -> Option<Sensor<'_>> {
    (readings.generation() == generation)
        .then(|| readings.sensor(index))
        .flatten()
}

/// What reads a widget's sensors from the readings resolved from the set
/// it declared them in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bound {
    /// The set's version.
    version: u64,
    /// Its wants, one per sensor it names.
    ids: Box<[WantId]>,
}

impl Bound {
    /// Its sensors in `readings`, want by want: none until the readings
    /// are of its set. Allocates nothing.
    pub fn sensors<'a>(&'a self, readings: &'a Readings) -> impl Iterator<Item = Sensor<'a>> + 'a {
        let ids: &[WantId] = if readings.version() == self.version {
            &self.ids
        } else {
            &[]
        };
        ids.iter().flat_map(move |&id| readings.of(id))
    }

    /// Whether `readings` are of its set.
    #[must_use]
    pub fn current(&self, readings: &Readings) -> bool {
        readings.version() == self.version
    }
}
