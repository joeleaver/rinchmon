//! The cards rinchmon ships, and the default layout: today's screen.
//!
//! A stock card is defined in code and named in a layout only by its id,
//! so an improved stock card reaches everyone who placed it.

use super::{CardRef, Layout, Place, Rect, Size};

/// A card rinchmon ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StockCard {
    /// The strip of dials across the top.
    Glance,
    /// Load: its figure, graph and app tree.
    Load,
    /// Memory: its figure, graph and app tree.
    Memory,
    /// Temperatures, hottest per kind of device.
    Temperatures,
    /// Pressure (PSI).
    Pressure,
    /// Network totals and interfaces.
    Network,
    /// Disk totals, drives and mounts.
    Disks,
    /// One card for each GPU, tiled in its place.
    Gpu,
}

impl StockCard {
    /// Every stock card, in the default layout's reading order.
    pub const ALL: [Self; 8] = [
        Self::Glance,
        Self::Load,
        Self::Temperatures,
        Self::Pressure,
        Self::Memory,
        Self::Network,
        Self::Disks,
        Self::Gpu,
    ];

    /// The id a layout file names it by, as `stock = "<id>"`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Glance => "glance",
            Self::Load => "load",
            Self::Memory => "memory",
            Self::Temperatures => "temperatures",
            Self::Pressure => "pressure",
            Self::Network => "network",
            Self::Disks => "disks",
            Self::Gpu => "gpu",
        }
    }

    /// The stock card with this id, if this build has one.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|card| card.id() == id)
    }

    /// The smallest it may be made, from what it holds. The app trees
    /// need six columns for their figures and six rows for a few apps
    /// under the summary and graph; the glance strip needs half the width
    /// for its dials and two rows for their badges; the other cards hold
    /// a graph with a legend or a list, and need a quarter of the width
    /// and three rows for them in their compact forms. The GPU card's
    /// graph sits beside the list of what holds its VRAM, so it needs a
    /// third of the width.
    #[must_use]
    pub const fn minimum(self) -> Size {
        match self {
            Self::Glance => Size::new(6, 2),
            Self::Load | Self::Memory => Size::new(6, 6),
            Self::Temperatures | Self::Pressure | Self::Network | Self::Disks => Size::new(3, 3),
            Self::Gpu => Size::new(4, 3),
        }
    }

    /// Whether it repeats once per device, its copies tiling in its place.
    #[must_use]
    pub const fn per_device(self) -> bool {
        matches!(self, Self::Gpu)
    }

    /// Where the default layout puts it: today's screen on a 12 × 24 grid.
    /// Each place is built at compile time, so one that does not fit fails
    /// the build.
    #[must_use]
    pub const fn default_place(self) -> Rect {
        match self {
            Self::Glance => const { cells(0, 0, 12, 2) },
            Self::Load => const { cells(0, 2, 8, 9) },
            Self::Temperatures => const { cells(8, 2, 4, 4) },
            Self::Pressure => const { cells(8, 6, 4, 5) },
            Self::Memory => const { cells(0, 11, 8, 9) },
            Self::Network => const { cells(8, 11, 4, 3) },
            Self::Disks => const { cells(8, 14, 4, 6) },
            Self::Gpu => const { cells(0, 20, 12, 4) },
        }
    }
}

/// The rectangle, which must fit: for constants only.
const fn cells(column: u32, row: u32, width: u32, height: u32) -> Rect {
    match Rect::new(column, row, width, height) {
        Some(rect) => rect,
        None => panic!("a default place reaches past the grid"),
    }
}

impl Layout {
    /// The default layout: every stock card in today's place. On a machine
    /// with no GPU the GPU card draws nothing, and the grid is the 20 rows
    /// above it ([`Layout::rows`]).
    #[must_use]
    pub fn standard() -> Self {
        Self::from_places(
            StockCard::ALL
                .into_iter()
                .map(|card| Place::new(CardRef::Stock(card), card.default_place()))
                .collect(),
        )
    }
}
