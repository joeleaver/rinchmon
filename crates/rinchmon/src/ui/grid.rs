//! The overview's grid: every card of the layout in its place.
//!
//! The grid is 12 columns wide and as many rows tall as the lowest card
//! drawn reaches (design §1.4). The rows share the window's height
//! evenly, each no shorter than what its cards need, so a window too short
//! for them scrolls. A per-device card with no device has nothing to show:
//! it isn't drawn, and the rows below every other card fall away.

use rinch::prelude::*;

use super::{Data, cards, glance, gpus, load, memory, temps};
use toml_edit::TableLike;

use crate::layout::{CardRef, LayoutFile, Place, Rect, StockCard};

/// The layout's cards, each in its place. `has_gpu` says whether the GPU
/// card has a GPU to show.
#[component]
pub(super) fn grid(data: Data, file: &LayoutFile, has_gpu: Memo<bool>) -> NodeHandle {
    let layout = file.layout();
    let with_gpu = layout.rows(|_| true);
    let without_gpu = layout.rows(|place| !is_gpu(place));
    let places: Vec<NodeHandle> = layout
        .places()
        .iter()
        .map(|place| {
            let area = area(place.at);
            let id = match place.card {
                CardRef::Stock(card) => card.id(),
                CardRef::Unknown(_) => "unknown",
            };
            let card = match place.card {
                CardRef::Stock(card) => stock(__scope, data, card),
                CardRef::Unknown(card) => {
                    let name = file.unknown(card).and_then(name).unwrap_or_default();
                    unknown(__scope, name)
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
            style: {move || rows(if has_gpu.get() { with_gpu } else { without_gpu })},
            {places}
        }
    }
}

/// Whether `place` is the GPU card's.
fn is_gpu(place: &Place) -> bool {
    place.card == CardRef::Stock(StockCard::Gpu)
}

/// The grid's rows: `count` of them, at least one, sharing the height
/// evenly, none shorter than the floors of the cards across it.
fn rows(count: u32) -> String {
    format!(
        "grid-template-rows: repeat({}, minmax(min-content, 1fr))",
        count.max(1)
    )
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

/// What a card of a later build is called in the file: its `card` or
/// `stock` field.
fn name(fields: &dyn TableLike) -> Option<String> {
    ["card", "stock"]
        .into_iter()
        .find_map(|key| fields.get(key)?.as_str())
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
        assert_eq!(
            rows(0),
            "grid-template-rows: repeat(1, minmax(min-content, 1fr))"
        );
        assert_eq!(
            rows(24),
            "grid-template-rows: repeat(24, minmax(min-content, 1fr))"
        );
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
