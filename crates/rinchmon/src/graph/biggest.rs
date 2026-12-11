//! The hover readout's "Biggest then": the apps that were the biggest at
//! the sample under the pointer, from the store's rings.

use std::fmt;

use rinch::prelude::*;

use super::Unit;
use crate::biggest::{KEPT, ShortName, Top};
use crate::store::Store;

/// Which apps a readout lists as the biggest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiggestBy {
    /// Those that used the most CPU: the Load graph's.
    Using,
    /// Those that held the most RAM: the Memory graph's.
    Ram,
}

impl BiggestBy {
    /// What the readout's list is headed.
    fn title(self) -> &'static str {
        match self {
            Self::Using => "Biggest then, using CPU",
            Self::Ram => "Biggest then, in RAM",
        }
    }

    /// How its figures are written.
    fn unit(self) -> Unit {
        match self {
            Self::Using => Unit::Plain,
            Self::Ram => Unit::Bytes,
        }
    }

    /// Its ring in `store`.
    fn ring(self, store: &Store) -> &crate::history::History<Top> {
        match self {
            Self::Using => &store.biggest.using,
            Self::Ram => &store.biggest.ram,
        }
    }
}

/// The biggest apps at the sample `index` points at: hidden when it
/// points at none, or none was big.
#[component]
pub(super) fn biggest_then(
    by: BiggestBy,
    store: Signal<Store>,
    index: Memo<Option<usize>>,
) -> NodeHandle {
    let apps = Memo::new(move || {
        let index = index.get()?;
        store.with(|store| {
            let top = by.ring(store).get(index)?;
            let apps: [Option<(ShortName, f64)>; KEPT] = top.map(|entry| {
                store
                    .biggest
                    .named(entry)
                    .map(|(name, value)| (ShortName::new(name), value))
            });
            apps[0].is_some().then_some(apps)
        })
    });
    let unit = by.unit();
    let app = move |which: usize| apps.get().and_then(|apps| apps[which]);
    rsx! {
        div {
            class: "rinchmon-hover-apps",
            style: {move || if apps.get().is_some() { "" } else { "display: none" }},
            div { class: "rinchmon-hover-subtitle", {by.title()} }
            for which in 0..KEPT {
                div {
                    key: which,
                    class: "rinchmon-hover-app",
                    style: {move || if app(which).is_some() { "" } else { "display: none" }},
                    span { class: "rinchmon-hover-label", {move || Name(app(which).map(|(name, _)| name))} }
                    span {
                        class: "rinchmon-hover-value",
                        {move || Figure(app(which).map(|(_, value)| value), unit)}
                    }
                }
            }
        }
    }
}

/// An app's name, or nothing.
struct Name(Option<ShortName>);

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.map_or(Ok(()), |name| name.fmt(f))
    }
}

/// An app's figure in its unit, or nothing.
struct Figure(Option<f64>, Unit);

impl fmt::Display for Figure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.map_or(Ok(()), |value| self.1.show(value).fmt(f))
    }
}
