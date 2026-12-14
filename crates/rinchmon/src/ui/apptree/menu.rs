//! A row's ⋯ menu: what can be done with the row. The actions are one
//! list, [`Action::ALL`]; the menu lists those that apply to its row as it
//! stands. A process row has a process's actions, and End tree and Kill
//! tree when processes run under it; an app row has End tree and Kill tree
//! for every process it groups. It opens from the row's ⋯ button or a
//! right-click on the row.
//!
//! What may be done is read when the menu opens ([`Standing`], and the
//! tree's plan): an action rinchmon may not take is listed unavailable,
//! and the menu's foot says why.

use rinch::prelude::*;
use rinchmon_probe::act::{Ending, Scope, Sig, TreePlan};

use super::Tree;
use super::card::Place;
use crate::apptable::{AppTable, Row, RowId};
use crate::ui::act::{Ask, Named, Standing, Subject, tree_offer};

/// Something that can be done with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// Opens a process's detail.
    Details,
    /// Asks a process to end, once confirmed (`SIGTERM`).
    End,
    /// Kills a process, once confirmed (`SIGKILL`).
    Kill,
    /// Asks a process and every process under it, or an app's processes,
    /// to end, once confirmed.
    EndTree,
    /// Kills a process and every process under it, or an app's
    /// processes, once confirmed.
    KillTree,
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
    pub(super) const ALL: [Self; 9] = [
        Self::Details,
        Self::End,
        Self::Kill,
        Self::EndTree,
        Self::KillTree,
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
            Self::EndTree => "End tree…",
            Self::KillTree => "Kill tree…",
            Self::Stop => "Stop…",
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
            Self::EndTree => "end-tree",
            Self::KillTree => "kill-tree",
            Self::Stop => "stop",
            Self::Continue => "continue",
            Self::Priority => "priority",
            Self::Signal => "signal",
        }
    }

    /// The tree action's signal; `None` for a process's own action.
    fn ending(self) -> Option<Ending> {
        match self {
            Self::EndTree => Some(Ending::End),
            Self::KillTree => Some(Ending::Kill),
            _ => None,
        }
    }

    /// Whether it is listed for a row read as `read`, and if so whether it
    /// may be taken, or why not.
    fn offer(self, read: &Read) -> Option<Result<(), String>> {
        if let Some(ending) = self.ending() {
            return match read.tree.as_ref()? {
                Ok(plan) => Some(tree_offer(plan, ending)),
                Err(why) => Some(Err(why.clone())),
            };
        }
        let standing = read.standing.as_ref()?;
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
            Self::EndTree | Self::KillTree => None,
        }
    }

    /// Does it with row `id` of `tree`, if the row is still there.
    pub(super) fn run(self, tree: Tree, id: RowId) {
        if let Some(ending) = self.ending() {
            run_tree(tree, id, ending);
            return;
        }
        let found = tree.data.latest.with(|frame| {
            let (_, row) = frame.apps.find(id)?;
            let app = frame.apps.row(app_of(&frame.apps, row)?)?;
            Some((
                row.process?,
                frame.apps.text(row.label).to_owned(),
                named(&frame.apps, row),
                frame.apps.text(app.label).to_owned(),
            ))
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
            Self::Stop => acting.ask(named, Ask::Stop),
            Self::Continue => acting.send(&named, Sig::Cont),
            Self::Priority => acting.ask_priority(named),
            Self::Signal => acting.ask_signal(named),
            Self::EndTree | Self::KillTree => {}
        }
    }

    /// Whether `row` has actions, so it has a menu: a process's, or an
    /// app's tree.
    pub(super) fn any_for(row: &Row) -> bool {
        row.process.is_some() || row.parent.is_none()
    }
}

/// The index of the app row at the top of `row`'s branch.
fn app_of(table: &AppTable, row: &Row) -> Option<u32> {
    let mut at = table.find(row.id)?.0;
    let mut app = row;
    while let Some(parent) = app.parent {
        at = parent;
        app = table.row(parent)?;
    }
    Some(at)
}

/// `row` named as the actions name it: its label, then its tag.
fn named(table: &AppTable, row: &Row) -> String {
    let label = table.text(row.label);
    let tag = table.text(row.tag);
    if tag.is_empty() {
        label.to_owned()
    } else {
        format!("{label} · {tag}")
    }
}

/// What row `id` is, as a tree's action names and reads it.
enum Whole {
    /// A process row: the process and everything under it.
    Process(Named),
    /// An app row: its name, and every process of it still running.
    App(String, Vec<(u32, u64)>),
}

impl Whole {
    /// Row `id` of `table`, if it is there.
    fn of(table: &AppTable, id: RowId) -> Option<Self> {
        let (at, row) = table.find(id)?;
        if let Some(process) = row.process {
            return Some(Self::Process(Named {
                process,
                label: named(table, row),
            }));
        }
        let mut processes = Vec::new();
        let mut pending = vec![at];
        while let Some(parent) = pending.pop() {
            for (child_at, child) in table.children(parent) {
                if let (Some(process), None) = (child.process, child.ended) {
                    processes.push(process);
                }
                pending.push(child_at);
            }
        }
        Some(Self::App(table.text(row.label).to_owned(), processes))
    }

    fn scope(&self) -> Scope<'_> {
        match self {
            Self::Process(named) => Scope::Under(named.process),
            Self::App(_, processes) => Scope::Group(processes),
        }
    }
}

/// Asks to confirm ending row `id`'s tree with `ending`, if the row is
/// still there.
fn run_tree(tree: Tree, id: RowId, ending: Ending) {
    let Some(whole) = tree.data.latest.with(|frame| Whole::of(&frame.apps, id)) else {
        return;
    };
    let scope = whole.scope();
    let subject = match &whole {
        Whole::Process(named) => Subject::Process(named.clone()),
        Whole::App(name, _) => Subject::App(name.clone()),
    };
    tree.acting.ask_tree(subject, scope, ending);
}

/// What a menu read of its row when it opened.
struct Read {
    /// A process row's standing; `None` for an app.
    standing: Option<Standing>,
    /// Its tree, when it has one: an app's processes, or a process's with
    /// processes under it; or why it could not be read.
    tree: Option<Result<TreePlan, String>>,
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
    let found = tree.data.latest.with(|frame| {
        let (_, row) = frame.apps.find(id)?;
        Action::any_for(row).then(|| (Whole::of(&frame.apps, id), row.children > 0))
    });
    let Some((Some(whole), has_rows_under)) = found else {
        return (Vec::new(), Vec::new());
    };
    let acting = tree.acting;
    let plan = acting.plan_tree(whole.scope());
    let read = match &whole {
        Whole::Process(named) => Read {
            standing: Some(acting.standing(named.process)),
            // Offered where processes run under it; when that could not
            // be read, where its row has rows under it.
            tree: match plan {
                Ok(plan) => (plan.len() > 1).then_some(Ok(plan)),
                Err(why) => has_rows_under.then_some(Err(why)),
            },
        },
        Whole::App(..) => Read {
            standing: None,
            tree: Some(plan),
        },
    };
    let items: Vec<Item> = Action::ALL
        .into_iter()
        .filter_map(|action| {
            let offer = action.offer(&read)?;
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
