//! The overview's grid: every card of the layout in its place.
//!
//! The grid is 12 columns wide and as many rows tall as the lowest card
//! drawn reaches (design §1.4). The rows a drawn card covers share the
//! window's height evenly, each no shorter than what its cards need, so a
//! window too short for them scrolls. A per-device card with no device has
//! nothing to show: it isn't drawn, and a row only it held takes no height,
//! wherever it is, so no empty band is left in its place.

use rinch::prelude::*;

use super::{Data, cards, custom, glance, gpus, load, memory, temps};
use toml_edit::TableLike;

use crate::card::BoundCard;
use crate::custom::{SharedWanted, Wanted};
use crate::layout::{CardRef, LayoutFile, Place, Rect, StockCard};

/// The layout's cards, each in its place. `has_gpu` says whether the GPU
/// card has a GPU to show. What the layout's own cards show is asked of
/// the sampler, in place of what was asked before.
#[component]
pub(super) fn grid(data: Data, file: &LayoutFile, has_gpu: Memo<bool>) -> NodeHandle {
    let layout = file.layout();
    let mut bound = bind(file, &use_context::<SharedWanted>()).into_iter();
    let with_gpu = rows(&layout.covered_rows(|_| true));
    let without_gpu = rows(&layout.covered_rows(|place| !is_gpu(place)));
    let places: Vec<NodeHandle> = layout
        .places()
        .iter()
        .map(|place| {
            let area = area(place.at);
            let id = match place.card {
                CardRef::Stock(card) => card.id(),
                CardRef::Custom(_) => "custom",
                CardRef::Unknown(_) => "unknown",
            };
            let card = match place.card {
                CardRef::Stock(card) => stock(__scope, data, card),
                CardRef::Custom(_) => match bound.next().flatten() {
                    Some(card) => custom::card(__scope, data, &card),
                    None => unknown(__scope, "Unknown card".to_owned()),
                },
                CardRef::Unknown(card) => {
                    unknown(__scope, title(file.unknown(card)))
                }
            };
            if is_gpu(place) {
                rsx! {
                    div {
                        class: "rinchmon-place",
                        "data-card": id,
                        style: {move || if has_gpu.get() { area.clone() } else { "display: none".to_owned() }},
                        {card}
                    }
                }
            } else {
                rsx! { div { class: "rinchmon-place", "data-card": id, style: area, {card} } }
            }
        })
        .collect();
    rsx! {
        div {
            class: "rinchmon-grid",
            style: {move || if has_gpu.get() { with_gpu.clone() } else { without_gpu.clone() }},
            {places}
        }
    }
}

/// What each of the layout's places of its own cards draws from, in
/// place order: every widget of every placed card is declared in one
/// wanted set, which `shared` hands the sampler.
fn bind(file: &LayoutFile, shared: &SharedWanted) -> Vec<Option<BoundCard>> {
    let mut wanted = Wanted::new();
    let declared: Vec<_> = file
        .layout()
        .places()
        .iter()
        .filter_map(|place| match place.card {
            CardRef::Custom(card) => Some(
                file.card(card)
                    .map(|card| (card, card.declare(&mut wanted))),
            ),
            CardRef::Stock(_) | CardRef::Unknown(_) => None,
        })
        .collect();
    let version = shared.set(wanted);
    declared
        .into_iter()
        .map(|card| card.map(|(card, declared)| declared.bound(card, version)))
        .collect()
}

/// Whether `place` is the GPU card's.
fn is_gpu(place: &Place) -> bool {
    place.card == CardRef::Stock(StockCard::Gpu)
}

/// The grid's rows, one track each: a row some drawn card covers shares
/// the height evenly with the others and is no shorter than the floors of
/// the cards across it; a row none covers is `0px`. The cards' spacing is
/// their places' padding, not a grid gap, so an empty row adds none. A
/// grid with no rows has one, so it still fills the window.
fn rows(covered: &[bool]) -> String {
    const COVERED: &str = "minmax(min-content, 1fr)";
    if covered.is_empty() {
        return format!("grid-template-rows: {COVERED}");
    }
    let tracks: Vec<&str> = covered
        .iter()
        .map(|&covered| if covered { COVERED } else { "0px" })
        .collect();
    format!("grid-template-rows: {}", tracks.join(" "))
}

/// A place's cells as a grid area: rows and columns from 1, then spans.
fn area(at: Rect) -> String {
    format!(
        "grid-area: {} / {} / span {} / span {}",
        at.row() + 1,
        at.column() + 1,
        at.height(),
        at.width()
    )
}

/// The title of a card of a later build: its name in the file, or
/// "Unknown card" when it has none.
fn title(fields: Option<&dyn TableLike>) -> String {
    fields
        .and_then(name)
        .unwrap_or_else(|| "Unknown card".to_owned())
}

/// What a card of a later build is called in the file: its `card` or
/// `stock` field, when it isn't empty.
fn name(fields: &dyn TableLike) -> Option<String> {
    ["card", "stock"]
        .into_iter()
        .find_map(|key| fields.get(key)?.as_str().filter(|name| !name.is_empty()))
        .map(str::to_owned)
}

/// A stock card.
#[component]
fn stock(data: Data, card: StockCard) -> NodeHandle {
    match card {
        StockCard::Glance => glance::strip(__scope, data),
        StockCard::Load => load::panel(__scope, data),
        StockCard::Memory => memory::panel(__scope, data),
        StockCard::Temperatures => temps::panel(__scope, data),
        StockCard::Pressure => cards::psi(__scope, data),
        StockCard::Network => cards::network(__scope, data),
        StockCard::Disks => cards::disks(__scope, data),
        StockCard::Gpu => gpus::cards(__scope, data),
    }
}

/// A card a later rinchmon placed, which this one can't show: kept in its
/// place, and said so.
#[component]
fn unknown(name: String) -> NodeHandle {
    rsx! {
        section { class: "rinchmon-panel", "data-area": "unknown",
            header { class: "rinchmon-panel-head",
                h2 { class: "rinchmon-panel-title", {name} }
            }
            div { class: "rinchmon-unknown", "Not supported by this version" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_its_grid_area_counted_from_one() {
        let at = Rect::new(8, 2, 4, 4).unwrap();
        assert_eq!(area(at), "grid-area: 3 / 9 / span 4 / span 4");
    }

    #[test]
    fn an_empty_layout_has_one_row() {
        assert_eq!(rows(&[]), "grid-template-rows: minmax(min-content, 1fr)");
    }

    #[test]
    fn a_covered_row_shares_the_height_and_an_empty_one_takes_none() {
        assert_eq!(
            rows(&[false, true, true, false, true]),
            "grid-template-rows: 0px minmax(min-content, 1fr) minmax(min-content, 1fr) \
             0px minmax(min-content, 1fr)"
        );
    }

    #[test]
    fn a_later_card_with_no_name_is_an_unknown_card() {
        let card: toml_edit::DocumentMut = "at = [0, 0, 4, 4]".parse().unwrap();
        assert_eq!(title(Some(card.as_table())), "Unknown card");
        assert_eq!(title(None), "Unknown card");
        let empty: toml_edit::DocumentMut = "card = \"\"\nat = [0, 0, 4, 4]".parse().unwrap();
        assert_eq!(
            title(Some(empty.as_table())),
            "Unknown card",
            "an empty name is none"
        );
        let named: toml_edit::DocumentMut = "card = \"each-fan\"".parse().unwrap();
        assert_eq!(title(Some(named.as_table())), "each-fan");
    }

    #[test]
    fn a_later_cards_name_is_its_card_or_stock_field() {
        let card: toml_edit::DocumentMut =
            "card = \"each-fan\"\nat = [0, 0, 4, 4]".parse().unwrap();
        assert_eq!(name(card.as_table()).as_deref(), Some("each-fan"));
        let stock: toml_edit::DocumentMut = "stock = \"sensors-2\"".parse().unwrap();
        assert_eq!(name(stock.as_table()).as_deref(), Some("sensors-2"));
        assert_eq!(name(&toml_edit::Table::new()), None);
    }
}
