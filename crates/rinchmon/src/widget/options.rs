//! Each widget type's options, as a layout file writes them.

/// How a graph draws its sensors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Style {
    /// A line each.
    #[default]
    Line,
    /// A line each, its area filled.
    Area,
    /// Bands stacked on each other, the first at the bottom.
    Stacked,
}

impl Style {
    /// Every style.
    pub const ALL: [Self; 3] = [Self::Line, Self::Area, Self::Stacked];

    /// How a file writes it, as `kind = "<id>"`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Area => "area",
            Self::Stacked => "stacked",
        }
    }
}

/// Where a graph's scale ends.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum GraphScale {
    /// From 0 to a round number above what it shows.
    #[default]
    Auto,
    /// The sensors' own range when they have one (0–100 for a percentage),
    /// and as [`GraphScale::Auto`] otherwise.
    Range,
    /// From `min` to `max`, which is above it.
    Fixed {
        /// The bottom.
        min: f64,
        /// The top.
        max: f64,
    },
}

/// How tall a graph is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Height {
    /// Small.
    S,
    /// Medium.
    #[default]
    M,
    /// Large.
    L,
}

impl Height {
    /// Every height.
    pub const ALL: [Self; 3] = [Self::S, Self::M, Self::L];

    /// How a file writes it, as `height = "<id>"`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::S => "s",
            Self::M => "m",
            Self::L => "l",
        }
    }
}

/// A graph's options.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GraphOptions {
    /// Lines, areas or stacked bands: `kind`.
    pub style: Style,
    /// Where its scale ends: `scale`.
    pub scale: GraphScale,
    /// How tall it is: `height`.
    pub height: Height,
}

/// Whether small multiples share a scale.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MultiplesScale {
    /// One scale for all, so they compare fairly.
    #[default]
    Shared,
    /// Each its own.
    Own,
}

impl MultiplesScale {
    /// Every choice.
    pub const ALL: [Self; 2] = [Self::Shared, Self::Own];

    /// How a file writes it, as `scale = "<id>"`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Own => "own",
        }
    }
}

/// How many columns small multiples are laid out in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Columns {
    /// As many as fit.
    #[default]
    Fit,
    /// This many, at least one.
    Count(u32),
}

/// Small multiples' options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct MultiplesOptions {
    /// Shared or own scale: `scale`.
    pub scale: MultiplesScale,
    /// How many columns: `columns`.
    pub columns: Columns,
}

/// Which way ranked bars are sorted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Order {
    /// The highest on top.
    #[default]
    Highest,
    /// The lowest on top.
    Lowest,
}

impl Order {
    /// Every order.
    pub const ALL: [Self; 2] = [Self::Highest, Self::Lowest];

    /// How a file writes it, as `order = "<id>"`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Highest => "highest",
            Self::Lowest => "lowest",
        }
    }
}

/// What a device is called on its bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ShowName {
    /// The kernel's name for it (`nvme0n1`).
    #[default]
    Name,
    /// Its model, or its name when it has none.
    Model,
}

impl ShowName {
    /// Every choice.
    pub const ALL: [Self; 2] = [Self::Name, Self::Model];

    /// How a file writes it, as `show = "<id>"`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Model => "model",
        }
    }
}

/// Ranked bars' options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct RankedOptions {
    /// How many bars are shown, `None` for all: `top`.
    pub top: Option<u32>,
    /// Which way they are sorted: `order`.
    pub order: Order,
    /// What each device is called: `show`.
    pub show: ShowName,
}
