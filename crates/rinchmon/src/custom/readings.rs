//! The wanted sensors' latest values, kept in the frame: resolved when the
//! wanted set or a list of devices changes, and read by slot on every
//! sample.

use std::ops::Range;

use rinchmon_probe::names::{DeviceKey, Quantity};
use rinchmon_probe::sampler::Sample;

use crate::frame::{GpuValues, Items};

use super::layout::{Began, Entry, Kept, Layout, OverCap, Slot};
use super::read::read;
use super::resolve::{class_index, resolve};
use super::{Collision, SeenAs, WantId, Wanted};

/// The latest value of every sensor the wanted set names, and what each
/// is: where its device is, or that it is not present.
///
/// The sampler resolves the set the window gave its
/// [`SharedWanted`](super::SharedWanted) on the next sample, and again
/// only when a list of devices it names changes
/// ([`Generations`](rinchmon_probe::sampler::Generations)); on every
/// sample it copies each sensor's number into its entry by its slot. A
/// steady sample compares no name, looks nothing up and allocates nothing.
#[derive(Debug, Default, PartialEq)]
pub struct Readings {
    /// A set asked for and not resolved yet, with its version.
    pending: Option<(Wanted, u64)>,
    /// The set the layout was resolved from.
    resolved: Wanted,
    /// Its version.
    version: u64,
    /// Which classes it names, by [`class_index`].
    uses: [bool; 3],
    /// The generation of each class's list it was resolved against;
    /// `None` when the list could not be read then.
    lists: [Option<u64>; 3],
    /// Whether each class's list could be read at the last sample.
    listed: [bool; 3],
    /// Where each sensor's number is.
    layout: Layout,
    /// Each sensor's latest value, `NaN` when it could not be read.
    values: Box<[f64]>,
}

impl Clone for Readings {
    fn clone(&self) -> Self {
        let mut readings = Self::default();
        readings.clone_from(self);
        readings
    }

    /// Copies the values into the table `self` has, and the layout only
    /// when it is another: a steady copy allocates nothing.
    fn clone_from(&mut self, source: &Self) {
        if self.layout.generation != source.layout.generation {
            self.layout = source.layout.clone();
            self.resolved = source.resolved.clone();
        }
        // None but between asking for a set and the next sample.
        self.pending.clone_from(&source.pending);
        self.version = source.version;
        self.uses = source.uses;
        self.lists = source.lists;
        self.listed = source.listed;
        self.values.clone_from(&source.values);
    }
}

impl Readings {
    /// Asks for `wanted`, of version `version`, from the next sample on.
    pub(crate) fn want(&mut self, wanted: &Wanted, version: u64) {
        self.pending = Some((wanted.clone(), version));
    }

    /// Brings the values up to `sample`, resolving the set again first
    /// when it was changed or a list of devices it names did. `gpus` are
    /// the frame's GPUs, filled from the same sample.
    pub(crate) fn fill(&mut self, sample: &Sample<'_>, gpus: &Items<GpuValues>) {
        let generations = sample.generations;
        let lists = [
            sample.disks.is_ok().then_some(generations.disks),
            sample.interfaces.is_ok().then_some(generations.interfaces),
            sample.gpus.is_ok().then_some(generations.gpus),
        ];
        // A list that could not be read keeps what was resolved: its
        // values are gaps until it is read again.
        let moved = (0..lists.len())
            .any(|at| self.uses[at] && lists[at].is_some() && lists[at] != self.lists[at]);
        let relaid = match self.pending.take() {
            Some((wanted, version)) => {
                self.relayout(wanted, sample);
                self.version = version;
                true
            }
            None if moved => {
                self.relayout(self.resolved.clone(), sample);
                true
            }
            None => false,
        };
        if relaid {
            self.lists = lists;
        }
        self.listed = lists.map(|list| list.is_some());
        for (entry, value) in self.layout.sensors.iter().zip(self.values.iter_mut()) {
            *value = read(entry.slot, sample, gpus);
        }
    }

    /// Resolves `wanted` against `sample`, in place of the layout there.
    fn relayout(&mut self, wanted: Wanted, sample: &Sample<'_>) {
        self.layout = resolve(&wanted, &self.resolved, &self.layout, sample);
        self.uses = [false; 3];
        for want in wanted.wants() {
            self.uses[class_index(want.quantity().class())] = true;
        }
        self.values = vec![f64::NAN; self.layout.sensors.len()].into_boxed_slice();
        self.resolved = wanted;
    }

    /// The sensors of `want`, of the set resolved: one for a name, one for
    /// each device a selector takes (none when it takes none).
    pub fn of(&self, want: WantId) -> impl ExactSizeIterator<Item = Sensor<'_>> + '_ {
        let span = self
            .layout
            .spans
            .get(want.index())
            .copied()
            .unwrap_or_default();
        (span.start..span.start + span.len).map(move |at| Sensor { readings: self, at })
    }

    /// Every sensor, want by want.
    pub fn sensors(&self) -> impl ExactSizeIterator<Item = Sensor<'_>> + '_ {
        let all: Range<usize> = 0..self.layout.sensors.len();
        all.map(move |at| Sensor { readings: self, at })
    }

    /// The sensor at `index` among every sensor ([`Sensor::index`]), when
    /// there is one: what a widget's row reads its sensor by, sample after
    /// sample, until the set is resolved again ([`Readings::generation`]).
    #[must_use]
    pub fn sensor(&self, index: usize) -> Option<Sensor<'_>> {
        (index < self.layout.sensors.len()).then_some(Sensor {
            readings: self,
            at: index,
        })
    }

    /// The set these were resolved from.
    #[must_use]
    pub fn wanted(&self) -> &Wanted {
        &self.resolved
    }

    /// The version of the set these were resolved from, as
    /// [`SharedWanted::set`](super::SharedWanted::set) gave it: a widget
    /// reads its sensors by their [`WantId`] only once this is the
    /// version it set. 0 before any set was resolved.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Which layout the sensors are in: it moves whenever they are
    /// resolved again, and only then.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.layout.generation
    }

    /// Whether more history-keeping series were wanted than are kept.
    #[must_use]
    pub fn over_cap(&self) -> Option<OverCap> {
        self.layout.over_cap
    }

    /// The layout, for the rings.
    pub(super) fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Each sensor's latest value.
    pub(super) fn values(&self) -> &[f64] {
        &self.values
    }
}

/// Where a sensor's device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State<'a> {
    /// Its device is present, and its value is read from it.
    Present,
    /// It is its class's total. It stays a total while its class cannot
    /// be listed, unlike a device's sensor ([`State::Unlisted`]): its
    /// value is then `NaN`, a gap, since there is nothing to add up.
    Total,
    /// No present device has its key, or none has it alone. How the
    /// device was last seen, when it was in this run or the layout says,
    /// and why a device that has the key is not taken for it.
    NotPresent {
        /// How it was last seen.
        last_seen: Option<&'a SeenAs>,
        /// When a present device has its key but shares it with another,
        /// so neither is told apart by it: which key, and with which
        /// devices ("shares its place with mon0"). `None` when no present
        /// device has the key.
        collision: Option<&'a Collision>,
    },
    /// The devices of its class could not be listed at the last sample,
    /// so it is not known whether its device is present, and its value is
    /// `NaN`. A sensor resolved while the list read keeps its device, its
    /// [key](Sensor::key), how it was [seen](Sensor::seen) and its history
    /// meanwhile, and is told again where its device is once the list
    /// reads; one wanted only since has no key or device yet.
    Unlisted,
}

/// One sensor of the resolved set: its value now, and what it is.
#[derive(Debug, Clone, Copy)]
pub struct Sensor<'a> {
    readings: &'a Readings,
    at: usize,
}

impl<'a> Sensor<'a> {
    fn entry(self) -> &'a Entry {
        &self.readings.layout.sensors[self.at]
    }

    /// Its place among every sensor of the resolved set.
    #[must_use]
    pub fn index(self) -> usize {
        self.at
    }

    /// Its latest value; `NaN` when it could not be read, its device is
    /// not present, or there is no earlier sample to take a rate from.
    #[must_use]
    pub fn value(self) -> f64 {
        self.readings
            .values
            .get(self.at)
            .copied()
            .unwrap_or(f64::NAN)
    }

    /// What it follows.
    #[must_use]
    pub fn quantity(self) -> Quantity {
        match self.entry().slot {
            Slot::Item { quantity, .. }
            | Slot::Total(quantity)
            | Slot::Absent(quantity)
            | Slot::Unlisted(quantity) => quantity,
        }
    }

    /// Where its device is: [`State::Unlisted`] for any sensor but a
    /// total while its class could not be listed at the last sample.
    #[must_use]
    pub fn state(self) -> State<'a> {
        let slot = self.entry().slot;
        let total = matches!(slot, Slot::Total(_));
        if !total && !self.readings.listed[class_index(self.quantity().class())] {
            return State::Unlisted;
        }
        match slot {
            Slot::Item { .. } => State::Present,
            Slot::Total(_) => State::Total,
            Slot::Absent(_) => State::NotPresent {
                last_seen: self.seen(),
                collision: self.readings.layout.collisions[self.at].as_ref(),
            },
            Slot::Unlisted(_) => State::Unlisted,
        }
    }

    /// The key of its device: what a selector's device is unticked by.
    /// `None` for a total, and for a selector resolved while its class
    /// could not be listed and with no device kept from before.
    #[must_use]
    pub fn key(self) -> Option<&'a DeviceKey> {
        self.readings.layout.keys[self.at].as_ref()
    }

    /// How its device is seen now, when it is present, or was last seen.
    #[must_use]
    pub fn seen(self) -> Option<&'a SeenAs> {
        self.readings.layout.seen[self.at].as_ref()
    }

    /// Where its ring began: with the sensor, or where its name found a
    /// new device, which a graph marks at the ring's first sample
    /// ([`Began`]).
    #[must_use]
    pub fn began(self) -> Began {
        self.entry().began
    }

    /// Whether it asked to keep a history but is past the cap
    /// ([`MAX_KEPT`](super::MAX_KEPT)): its widget shows its latest value
    /// alone, and says why ([`Readings::over_cap`]).
    #[must_use]
    pub fn past_cap(self) -> bool {
        matches!(self.kept(), Kept::OverCap)
    }

    /// Whether its history is wanted, and kept, or it is past the cap.
    pub(super) fn kept(self) -> Kept {
        self.entry().kept
    }

    /// What tells it apart from every other sensor.
    pub(super) fn id(self) -> u64 {
        self.entry().id
    }
}
