//! A row's ⋯ menu: what can be done with the row. The actions are one
//! list, [`Action::ALL`]; the menu lists those that apply to its row. It
//! opens from the row's ⋯ button or a right-click on the row.

use rinch::prelude::*;

use super::Tree;
use super::card::Place;
use crate::apptable::{Row, RowId};

/// Something that can be done with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// Opens a process's detail.
    Details,
}

impl Action {
    /// Every action, in the menu's order.
    pub(super) const ALL: [Self; 1] = [Self::Details];

    /// Its words in the menu.
    fn label(self) -> &'static str {
        match self {
            Self::Details => "Details",
        }
    }

    /// Its `data-action`.
    fn key(self) -> &'static str {
        match self {
            Self::Details => "details",
        }
    }

    /// Whether it can be done with `row`.
    pub(super) fn applies(self, row: &Row) -> bool {
        match self {
            Self::Details => row.process.is_some(),
        }
    }

    /// Does it with row `id` of `tree`, if the row is still there and it
    /// still applies.
    pub(super) fn run(self, tree: Tree, id: RowId) {
        match self {
            Self::Details => {
                let opening = tree.data.latest.with(|frame| {
                    let (_, row) = frame.apps.find(id)?;
                    // Its app is the row at the top of its branch.
                    let mut app = row;
                    while let Some(parent) = app.parent {
                        app = frame.apps.row(parent)?;
                    }
                    let text = |row: &Row| frame.apps.text(row.label).to_owned();
                    Some((row.process?, text(row), text(app)))
                });
                if let Some((process, label, app)) = opening {
                    tree.open.open(process, label, app);
                }
            }
        }
    }

    /// Whether any action applies to `row`, so it has a menu.
    pub(super) fn any_for(row: &Row) -> bool {
        Self::ALL.iter().any(|action| action.applies(row))
    }
}

/// Whether row `id` of the latest frame has a menu.
pub(super) fn has(tree: Tree, id: RowId) -> bool {
    tree.data.latest.with(|frame| {
        frame
            .apps
            .find(id)
            .is_some_and(|(_, row)| Action::any_for(row))
    })
}

/// Opens row `id`'s menu, as a right-click on the row does, if it has one;
/// with `toggle`, as its ⋯ button does, closes it if it is open.
pub(super) fn open(tree: Tree, id: RowId, toggle: bool) {
    if toggle && tree.menu.get() == Some(id) {
        tree.menu.set(None);
        return;
    }
    if has(tree, id) {
        tree.card.set(None);
        tree.menu.set(Some(id));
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
