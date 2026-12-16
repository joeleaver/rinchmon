//! What the widgets want: a list of sensor names and selectors, each kept
//! as its latest value alone or with a history.

use rinchmon_probe::names::{Quantity, Selector, SensorName};

/// How much of a sensor a widget shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keep {
    /// Only its latest value: a figure, a dial, a bar.
    Latest,
    /// Its latest value and a ring of the run's history: a graph, a
    /// sparkline, small multiples.
    History,
}

/// How a device that is not present now was last seen: what to show for
/// it in place of its values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SeenAs {
    /// The kernel's name for it (`nvme0n1`, `eno1`, `card1`).
    pub name: String,
    /// What the hardware or driver calls it: a disk's model, a GPU's
    /// marketing name or else its driver. Empty when there is none.
    pub label: String,
}

/// Which sensors a want means.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum What {
    /// One name: a device by its key, a class's total, or (`*`) each device
    /// of the class.
    Name(SensorName),
    /// Each device of a class that a selector takes.
    Selector(Selector),
}

/// One thing a widget shows: a sensor, or a selector's sensors, one per
/// device it takes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Want {
    what: What,
    keep: Keep,
    seen_as: Option<SeenAs>,
}

impl Want {
    /// The sensor `name` names. A selector's name (`disk:*/busy`) means
    /// that quantity of each device of the class.
    #[must_use]
    pub fn name(name: SensorName, keep: Keep) -> Self {
        Self {
            what: What::Name(name),
            keep,
            seen_as: None,
        }
    }

    /// The sensors `selector` takes, one per device.
    #[must_use]
    pub fn selector(selector: Selector, keep: Keep) -> Self {
        Self {
            what: What::Selector(selector),
            keep,
            seen_as: None,
        }
    }

    /// The same, saying how its device was last seen, for a name of one
    /// device: shown for it while no present device has its key, until it
    /// is seen in this run.
    #[must_use]
    pub fn last_seen_as(mut self, seen_as: SeenAs) -> Self {
        self.seen_as = Some(seen_as);
        self
    }

    /// What it follows of each device.
    #[must_use]
    pub fn quantity(&self) -> Quantity {
        match &self.what {
            What::Name(name) => name.quantity(),
            What::Selector(selector) => selector.quantity(),
        }
    }

    /// How much of it is kept.
    #[must_use]
    pub const fn keep(&self) -> Keep {
        self.keep
    }

    /// Which sensors it means.
    pub(super) const fn what(&self) -> &What {
        &self.what
    }

    /// How its device was last seen, as the layout saved it.
    pub(super) const fn seen_as(&self) -> Option<&SeenAs> {
        self.seen_as.as_ref()
    }
}

/// A want's place in its [`Wanted`]: what a widget reads its sensors by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WantId(usize);

impl WantId {
    /// Its place in the list.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Everything a layout's widgets want, in the order they declared it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    wants: Vec<Want>,
}

impl Wanted {
    /// Nothing wanted.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `want`; what its sensors are read by.
    pub fn push(&mut self, want: Want) -> WantId {
        let id = WantId(self.wants.len());
        self.wants.push(want);
        id
    }

    /// Every want, in order: the `n`th is the one [`push`](Self::push)
    /// gave the `n`th id.
    #[must_use]
    pub fn wants(&self) -> &[Want] {
        &self.wants
    }

    /// The want `id` names.
    #[must_use]
    pub fn get(&self, id: WantId) -> Option<&Want> {
        self.wants.get(id.index())
    }

    /// How many wants there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.wants.len()
    }

    /// Whether nothing is wanted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.wants.is_empty()
    }
}
