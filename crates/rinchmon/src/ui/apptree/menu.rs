//! A row's ⋯ menu: what can be done with the row. The actions are one
//! list, [`Action::ALL`], all of them a process's; the menu lists those
//! that apply to its row's process as it stands. It opens from the row's ⋯
//! button or a right-click on the row.
//!
//! A process's actions past Details are read when the menu opens
//! ([`Standing`]): one rinchmon may not take is listed unavailable, and
//! the menu's foot says why.

use rinch::prelude::*;
use rinchmon_probe::act::Sig;

use super::Tree;
use super::card::Place;
use crate::apptable::{Row, RowId};
use crate::ui::act::{Ask, Named, Standing};

/// Something that can be done with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// Opens a process's detail.
    Details,
    /// Asks a process to end, once confirmed (`SIGTERM`).
    End,
    /// Kills a process, once confirmed (`SIGKILL`).
    Kill,
    /// Stops a process (`SIGSTOP`); offered while it is not stopped.
    Stop,
    /// Continues a stopped process (`SIGCONT`); offered while it is.
    Continue,
    /// Changes a process's priority, in a dialog.
    Priority,
    /// Sends a process a signal chosen in a dialog.
    Signal,
}

impl Action {
    /// Every action, in the menu's order.
    pub(super) const ALL: [Self; 7] = [
        Self::Details,
        Self::End,
        Self::Kill,
        Self::Stop,
        Self::Continue,
        Self::Priority,
        Self::Signal,
    ];

    /// Its words in the menu.
    fn label(self) -> &'static str {
        match self {
            Self::Details => "Details",
            Self::End => "End…",
            Self::Kill => "Kill…",
            Self::Stop => "Stop",
            Self::Continue => "Continue",
            Self::Priority => "Change priority…",
            Self::Signal => "Send signal…",
        }
    }

    /// Its `data-action`.
    fn key(self) -> &'static str {
        match self {
            Self::Details => "details",
            Self::End => "end",
            Self::Kill => "kill",
            Self::Stop => "stop",
            Self::Continue => "continue",
            Self::Priority => "priority",
            Self::Signal => "signal",
        }
    }

    /// Whether it is listed for a process that stands as `standing`, and
    /// if so whether it may be taken, or why not.
    fn offer(self, standing: &Standing) -> Option<Result<(), String>> {
        match self {
            Self::Details => Some(Ok(())),
            Self::End => Some(standing.signal(Sig::Term)),
            Self::Kill => Some(standing.signal(Sig::Kill)),
            Self::Stop => (!standing.stopped()).then(|| standing.signal(Sig::Stop)),
            Self::Continue => standing.stopped().then(|| standing.signal(Sig::Cont)),
            Self::Priority => Some(standing.priority().map(drop)),
            Self::Signal => Some(
                Sig::ALL
                    .into_iter()
                    .map(|sig| standing.signal(sig))
                    .find(Result::is_ok)
                    .unwrap_or_else(|| standing.signal(Sig::Term)),
            ),
        }
    }

    /// Does it with row `id` of `tree`, if the row is still there.
    pub(super) fn run(self, tree: Tree, id: RowId) {
        let found = tree.data.latest.with(|frame| {
            let (_, row) = frame.apps.find(id)?;
            // Its app is the row at the top of its branch.
            let mut app = row;
            while let Some(parent) = app.parent {
                app = frame.apps.row(parent)?;
            }
            let text = |row: &Row| frame.apps.text(row.label).to_owned();
            let tag = frame.apps.text(row.tag);
            // The actions name it as its row does: its label, then its tag.
            let named = if tag.is_empty() {
                text(row)
            } else {
                format!("{} · {tag}", text(row))
            };
            Some((row.process?, text(row), named, text(app)))
        });
        let Some((process, label, named, app)) = found else {
            return;
        };
        let named = Named {
            process,
            label: named,
        };
        let acting = tree.acting;
        match self {
            Self::Details => tree.open.open(process, label, app),
            Self::End => acting.ask(named, Ask::End),
            Self::Kill => acting.ask(named, Ask::Kill),
            Self::Stop => acting.send(&named, Sig::Stop),
            Self::Continue => acting.send(&named, Sig::Cont),
            Self::Priority => acting.ask_priority(named),
            Self::Signal => acting.ask_signal(named),
        }
    }

    /// Whether `row` has actions, so it has a menu: every action is a
    /// process's.
    pub(super) fn any_for(row: &Row) -> bool {
        row.process.is_some()
    }
}

/// An action as a menu lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    action: Action,
    /// Whether it may be taken.
    available: bool,
    /// Why it may not; empty when it may.
    why: String,
}

/// The items of row `id`'s menu, read now, and the reasons the
/// unavailable ones give, each once.
fn items(tree: Tree, id: RowId) -> (Vec<Item>, Vec<String>) {
    let process = tree.data.latest.with(|frame| {
        frame
            .apps
            .find(id)
            .filter(|(_, row)| Action::any_for(row))
            .and_then(|(_, row)| row.process)
    });
    let Some(process) = process else {
        return (Vec::new(), Vec::new());
    };
    let standing = tree.acting.standing(process);
    let items: Vec<Item> = Action::ALL
        .into_iter()
        .filter_map(|action| {
            let offer = action.offer(&standing)?;
            Some(Item {
                action,
                available: offer.is_ok(),
                why: offer.err().unwrap_or_default(),
            })
        })
        .collect();
    let mut reasons: Vec<String> = Vec::new();
    for item in items.iter().filter(|item| !item.available) {
        if !reasons.contains(&item.why) {
            reasons.push(item.why.clone());
        }
    }
    (items, reasons)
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
/// actions are those that applied when it opened, as they stood then.
pub(super) fn menu(
    scope: &mut RenderScope,
    tree: Tree,
    id: RowId,
    place: Memo<Option<Place>>,
) -> NodeHandle {
    let __scope = scope;
    let (items, reasons) = untracked(|| items(tree, id));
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
                for item in items.clone() {
                    button {
                        key: item.action.key(),
                        class: "rinchmon-row-menu-item",
                        role: "menuitem",
                        "data-action": item.action.key(),
                        disabled: !item.available,
                        "aria-disabled": if item.available { "false" } else { "true" },
                        title: item.why.clone(),
                        onclick: move || {
                            if item.available {
                                tree.menu.set(None);
                                item.action.run(tree, id);
                            }
                        },
                        {item.action.label()}
                    }
                }
                for why in reasons.clone() {
                    p { key: why.clone(), class: "rinchmon-row-menu-note", {why.clone()} }
                }
            }
        }
    }
}
