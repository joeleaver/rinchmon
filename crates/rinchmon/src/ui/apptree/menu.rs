//! A row's ⋯ menu: what can be done with the row. The actions are one
//! list, [`Action::ALL`]; the menu lists those that apply to its row, and
//! Enter on a focused row does the first of them.

use rinch::prelude::*;

use super::Tree;
use super::card::Place;
use crate::apptable::{Row, RowId};

/// Something that can be done with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// Opens a process's history.
    History,
}

impl Action {
    /// Every action, in the menu's order.
    pub(super) const ALL: [Self; 1] = [Self::History];

    /// Its words in the menu.
    fn label(self) -> &'static str {
        match self {
            Self::History => "History",
        }
    }

    /// Its `data-action`.
    fn key(self) -> &'static str {
        match self {
            Self::History => "history",
        }
    }

    /// Whether it can be done with `row`.
    pub(super) fn applies(self, row: &Row) -> bool {
        match self {
            Self::History => row.process.is_some(),
        }
    }

    /// Does it with row `id` of `tree`, if the row is still there and it
    /// still applies.
    pub(super) fn run(self, tree: Tree, id: RowId) {
        match self {
            Self::History => {
                let opening = tree.data.latest.with(|frame| {
                    let (_, row) = frame.apps.find(id)?;
                    Some((row.process?, row.label.clone()))
                });
                if let Some((process, label)) = opening {
                    tree.open.open(process, label);
                }
            }
        }
    }

    /// The first action that applies to `row`: what Enter does.
    pub(super) fn first_for(row: &Row) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.applies(row))
    }
}

/// Does the first action that applies to row `id` on Enter, the row
/// being focused; whether it took the key.
pub(super) fn on_key(tree: Tree, id: RowId, key: &KeyEventData) -> bool {
    if key.key != "Enter" || !key.is_down() {
        return false;
    }
    run_first(tree, id);
    true
}

/// Does the first action that applies to row `id`, if one does.
fn run_first(tree: Tree, id: RowId) {
    let first = tree.data.latest.with(|frame| {
        frame
            .apps
            .find(id)
            .and_then(|(_, row)| Action::first_for(row))
    });
    if let Some(action) = first {
        action.run(tree, id);
    }
}

/// The menu of row `id`, at `place`, over a backdrop that closes it. Its
/// actions are those that applied when it opened.
pub(super) fn menu(
    scope: &mut RenderScope,
    tree: Tree,
    id: RowId,
    place: Memo<Option<Place>>,
) -> NodeHandle {
    let __scope = scope;
    let actions: Vec<Action> = untracked(|| {
        tree.data.latest.with(|frame| {
            frame.apps.find(id).map_or_else(Vec::new, |(_, row)| {
                Action::ALL
                    .into_iter()
                    .filter(|action| action.applies(row))
                    .collect()
            })
        })
    });
    let close = move || tree.menu.set(None);
    // Esc closes it, before anything under it; the listener goes with it.
    on_app_key(move |key| {
        if key.key != "Escape" || !key.is_down() {
            return false;
        }
        tree.menu.set(None);
        true
    });
    rsx! {
        div {
            div { class: "rinchmon-row-menu-backdrop", onclick: close }
            div {
                class: "rinchmon-row-menu",
                role: "menu",
                style: {move || place.get().map_or_else(String::new, |place| place.to_string())},
                for action in actions.clone() {
                    button {
                        key: action.key(),
                        class: "rinchmon-row-menu-item",
                        role: "menuitem",
                        "data-action": action.key(),
                        onclick: move || {
                            tree.menu.set(None);
                            action.run(tree, id);
                        },
                        {action.label()}
                    }
                }
            }
        }
    }
}
