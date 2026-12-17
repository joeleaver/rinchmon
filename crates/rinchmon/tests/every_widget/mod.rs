//! A layout file with every widget of phase 1 and both ready-made cards
//! (`tests/layouts/every-widget.toml`), and what its widgets write on each
//! sample, as the window's custom cards do: for the window tests, the
//! screenshots, the soak and `steady_frame`.

use std::fmt;

use rinchmon::card::{BoundCard, DeclaredCard, ReadyMade};
use rinchmon::custom::Wanted;
use rinchmon::frame::Frame;
use rinchmon::graph::{Unit, stride};
use rinchmon::layout::{CardRef, LayoutFile};
use rinchmon::store::Store;
use rinchmon::widget::{
    GraphModel, Kind, MultiplesModel, MultiplesScale, Named, RankedModel, Reading, unit,
    write_began,
};

/// The layout file's text: its places and cards, then the ready-made
/// cards' tables as the library writes them.
pub(crate) fn text() -> String {
    let mut text = include_str!("../layouts/every-widget.toml").to_owned();
    for ready in ReadyMade::ALL {
        text.push('\n');
        text.push_str(&ready.text(ready.id()));
    }
    text
}

/// The layout file, read.
pub(crate) fn file() -> LayoutFile {
    LayoutFile::parse(&text()).unwrap_or_else(|error| panic!("the layout file reads: {error}"))
}

/// Adds every placed card's widgets to `wanted`, in place order, as the
/// window's grid does.
pub(crate) fn declare(file: &LayoutFile, wanted: &mut Wanted) -> Vec<DeclaredCard> {
    file.layout()
        .places()
        .iter()
        .filter_map(|place| match place.card {
            CardRef::Custom(card) => file.card(card),
            CardRef::Stock(_) | CardRef::Unknown(_) => None,
        })
        .map(|card| card.declare(wanted))
        .collect()
}

/// What reads the cards `declared` from `file`, once their wanted set is
/// set as `version`.
pub(crate) fn bind(file: &LayoutFile, declared: Vec<DeclaredCard>, version: u64) -> Vec<BoundCard> {
    let cards = file
        .layout()
        .places()
        .iter()
        .filter_map(|place| match place.card {
            CardRef::Custom(card) => file.card(card),
            CardRef::Stock(_) | CardRef::Unknown(_) => None,
        });
    cards
        .zip(declared)
        .map(|(card, declared)| declared.bound(card, version))
        .collect()
}

/// Writes to `out` what every widget of `cards` draws of `store` and
/// `frame` on a sample: each graph's lines, fills and new-device marks,
/// each tile's line, each bar's place and fill, and every value.
pub(crate) fn draw(
    out: &mut impl fmt::Write,
    store: &Store,
    frame: &Frame,
    cards: &[BoundCard],
) -> fmt::Result {
    let readings = &frame.custom;
    let step = stride(store.custom.capacity());
    for widget in cards.iter().flat_map(|card| card.lines.iter().flatten()) {
        let bound = &widget.bound;
        let run = store.custom.run(bound.sensors(readings));
        let unit = widget
            .widget
            .sensors
            .first()
            .map_or(Unit::Plain, |named| unit(Named::quantity(named)));
        match &widget.widget.kind {
            Kind::Graph(options) => {
                let model = GraphModel {
                    options: *options,
                    unit,
                };
                let scale = model.scale(run);
                for (which, sensor) in bound.sensors(readings).enumerate() {
                    model.write_fill(&mut *out, run, which, scale.1, step)?;
                    model.write_edge(&mut *out, run, which, scale, step)?;
                    if let Some(history) = run.get(which) {
                        write_began(&mut *out, sensor, history)?;
                    }
                    write!(out, "{}", Reading::of(sensor))?;
                }
            }
            Kind::Multiples(options) => {
                let model = MultiplesModel {
                    options: *options,
                    unit,
                };
                let shared = model.top(run, 0);
                for (which, sensor) in bound.sensors(readings).enumerate() {
                    let top = match options.scale {
                        MultiplesScale::Shared => shared,
                        MultiplesScale::Own => model.top(run, which),
                    };
                    model.write_tile(&mut *out, run, which, top, step)?;
                    write!(out, "{}", Reading::of(sensor))?;
                }
            }
            Kind::Ranked(options) => {
                let model = RankedModel { options: *options };
                let longest = RankedModel::longest(bound, readings);
                for sensor in bound.sensors(readings) {
                    let place = model.place(bound, readings, sensor.index());
                    let shown = place.is_some_and(|place| model.shown(place));
                    let fill = RankedModel::fill(sensor.value(), longest);
                    write!(out, "{place:?} {shown} {fill:.1} {}", Reading::of(sensor))?;
                }
            }
            Kind::Text => {
                for sensor in bound.sensors(readings) {
                    write!(out, "{}", Reading::of(sensor))?;
                }
            }
            Kind::Unsupported(_) => {}
        }
    }
    Ok(())
}

/// Checks that each widget of `cards` that can be shown found sensors in
/// `frame`, on `machine`.
pub(crate) fn assert_found(machine: &str, frame: &Frame, cards: &[BoundCard]) {
    for card in cards {
        for widget in card.lines.iter().flatten() {
            if matches!(widget.widget.kind, Kind::Unsupported(_)) {
                continue;
            }
            assert!(
                widget.bound.sensors(&frame.custom).next().is_some(),
                "{machine}: a widget of {} found no sensors: {:?}",
                card.id,
                widget.widget
            );
        }
    }
}
