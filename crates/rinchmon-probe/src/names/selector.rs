//! Selectors: a quantity for each device of a class that a filter admits.

use super::{Class, DeviceKey, Kind, Present, Quantity, SensorName};

/// Which of a class's devices a selector takes, from what the kernel says
/// each one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filter {
    /// Every device of the class.
    All,
    /// Whole disks backed by hardware: no partitions, and no devices the
    /// kernel makes in software (loop, device mapper, md RAID, zram), whose
    /// I/O is counted again on the disks under them. What today's Disks
    /// card lists.
    WholeDisks,
    /// Interfaces backed by hardware: no loopback, bridges, tunnels or VPNs,
    /// whose traffic crosses a physical interface too.
    Physical,
}

impl Filter {
    /// Every filter.
    pub const ALL: [Self; 3] = [Self::All, Self::WholeDisks, Self::Physical];

    /// How a layout writes it.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::WholeDisks => "whole-disk",
            Self::Physical => "physical",
        }
    }

    /// The filter a layout writes as `id`.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|filter| filter.id() == id)
    }

    /// Whether it can narrow devices of `class`.
    #[must_use]
    pub const fn fits(self, class: Class) -> bool {
        match self {
            Self::All => true,
            Self::WholeDisks => matches!(class, Class::Disk),
            Self::Physical => matches!(class, Class::Net),
        }
    }

    /// Whether it takes a device of `kind`. A device whose sort could not
    /// be read is taken only by [`Filter::All`].
    #[must_use]
    pub const fn admits(self, kind: Kind) -> bool {
        match self {
            Self::All => true,
            Self::WholeDisks => matches!(kind, Kind::WholeDisk),
            Self::Physical => matches!(kind, Kind::PhysicalInterface),
        }
    }
}

/// A quantity for each device of its class that its filter admits, but
/// the ones the user unticked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Selector {
    quantity: Quantity,
    filter: Filter,
    excluded: Vec<DeviceKey>,
}

impl Selector {
    /// The selector `name` (which must have `*` for its device) narrowed by
    /// `filter`, leaving out the devices `excluded` names; `None` when
    /// `name` is not a selector or `filter` doesn't fit its class.
    #[must_use]
    pub fn new(name: &SensorName, filter: Filter, excluded: Vec<DeviceKey>) -> Option<Self> {
        (name.is_selector() && filter.fits(name.class())).then(|| Self {
            quantity: name.quantity(),
            filter,
            excluded,
        })
    }

    /// What it follows of each device.
    #[must_use]
    pub const fn quantity(&self) -> Quantity {
        self.quantity
    }

    /// Its filter.
    #[must_use]
    pub const fn filter(&self) -> Filter {
        self.filter
    }

    /// The devices it leaves out.
    #[must_use]
    pub fn excluded(&self) -> &[DeviceKey] {
        &self.excluded
    }

    /// Whether it takes `device`, one of its class.
    #[must_use]
    pub fn selects(&self, device: &Present<'_>) -> bool {
        self.filter.admits(device.kind) && !self.excluded.iter().any(|key| key.matches(device))
    }

    /// The indices of the `devices` it takes, in their order. Allocates
    /// nothing, so a selector can be expanded again whenever its class's
    /// devices change.
    pub fn expand<'a, 'b>(
        &'a self,
        devices: impl IntoIterator<Item = Present<'b>> + 'a,
    ) -> impl Iterator<Item = usize> + 'a {
        devices
            .into_iter()
            .enumerate()
            .filter(|(_, device)| self.selects(device))
            .map(|(index, _)| index)
    }
}
