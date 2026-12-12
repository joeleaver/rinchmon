//! The detail's sections past History: memory, open files and sockets,
//! threads, environment and limits, each a table of what the last read
//! found, or a note of why there is none.
//!
//! A table is a grid whose rows take no box of their own, so its columns
//! line up across rows; each row is keyed by its content, so a read
//! redraws only the rows that changed.

use rinch::prelude::*;

use super::Reads;
use super::view::{
    Fact, FileRow, Keyed, LimitRow, Listed, MappingRow, Note, Shown, ThreadRow, VariableRow, View,
};

/// A list's parts, each followed on its own so a read that changes one
/// leaves the others' nodes alone.
struct List<T: Clone + PartialEq + 'static> {
    /// Why it has no rows, when it has none to show.
    note: Memo<Option<Note>>,
    /// What it holds, in a few words.
    summary: Memo<String>,
    /// What was left out, if anything.
    cut: Memo<Option<String>>,
    /// The rows.
    rows: Memo<Vec<Keyed<T>>>,
}

impl<T: Clone + PartialEq + 'static> List<T> {
    /// The list `pick` takes from `view`.
    fn of(view: Reads, pick: fn(&View) -> &Shown<Listed<T>>) -> Self {
        let listed = move |with: &dyn Fn(&Listed<T>) -> Option<String>| {
            view.with(|view| pick(view).as_ref().ok().and_then(with))
        };
        Self {
            note: Memo::new(move || view.with(|view| pick(view).as_ref().err().copied())),
            summary: Memo::new(move || {
                listed(&|list| Some(list.summary.clone())).unwrap_or_default()
            }),
            cut: Memo::new(move || listed(&|list| list.cut.clone())),
            rows: Memo::new(move || {
                view.with(|view| {
                    pick(view)
                        .as_ref()
                        .map(|list| list.rows.clone())
                        .unwrap_or_default()
                })
            }),
        }
    }
}

/// A list's line above its table: its summary, what was cut, or its note.
fn head<T: Clone + PartialEq + 'static>(__scope: &mut RenderScope, list: &List<T>) -> NodeHandle {
    let (note, summary, cut) = (list.note, list.summary, list.cut);
    rsx! {
        div { class: "rinchmon-detail-head",
            if let Some(note) = note.get() {
                p { class: "rinchmon-detail-note", {note.to_string()} }
            }
            span { class: "rinchmon-detail-summary", {move || summary.get()} }
            if let Some(cut) = cut.get() {
                span { class: "rinchmon-detail-cut", {cut} }
            }
        }
    }
}

/// A group of facts under its title, or why there are none.
fn facts(
    __scope: &mut RenderScope,
    title: &'static str,
    facts: Memo<Shown<Vec<Fact>>>,
) -> NodeHandle {
    let rows = Memo::new(move || facts.get().unwrap_or_default());
    let note = Memo::new(move || facts.get().err());
    rsx! {
        div { class: "rinchmon-detail-facts",
            h3 { class: "rinchmon-detail-title", {title} }
            if let Some(note) = note.get() {
                p { class: "rinchmon-detail-note", {note.to_string()} }
            }
            for fact in rows.get() {
                div { key: format!("{}={}", fact.label, fact.value), class: "rinchmon-slot",
                    span { class: "rinchmon-detail-fact-label", title: fact.note, {fact.label} }
                    span { class: "rinchmon-detail-fact-value", {fact.value.clone()} }
                }
            }
        }
    }
}

/// The Memory section: the parts of resident memory and swap, then the
/// mappings, grouped by name, largest first.
#[component]
pub(super) fn memory(view: Reads) -> NodeHandle {
    let status = Memo::new(move || view.with(|view| view.status.clone()));
    let rollup = Memo::new(move || view.with(|view| view.rollup.clone()));
    let mappings = List::of(view, |view| &view.mappings);
    let rows = mappings.rows;
    let missing = mappings.note;
    rsx! {
        div { class: "rinchmon-detail-section", "data-section": "memory",
            div { class: "rinchmon-detail-memory",
                {facts(__scope, "Resident and swap", status)}
                {facts(__scope, "Proportional and unique", rollup)}
            }
            h3 { class: "rinchmon-detail-title", "Mappings" }
            {head(__scope, &mappings)}
            div { class: "rinchmon-detail-table", "data-table": "mappings",
                "data-missing": {move || if missing.get().is_some() { "true" } else { "false" }},
                span { class: "rinchmon-detail-th", "Name" }
                span { class: "rinchmon-detail-th", "Kind" }
                span { class: "rinchmon-detail-th rinchmon-detail-number", title: "How many mappings", "Maps" }
                span { class: "rinchmon-detail-th rinchmon-detail-number", title: "Address space, resident or not", "Size" }
                span { class: "rinchmon-detail-th rinchmon-detail-number", title: "Resident, shared pages counted in full", "Resident" }
                span { class: "rinchmon-detail-th rinchmon-detail-number", title: "Resident, shared pages divided among their processes", "PSS" }
                span { class: "rinchmon-detail-th rinchmon-detail-number", "Swap" }
                for keyed in rows.get() {
                    div { key: keyed.key, class: "rinchmon-slot",
                        {mapping_row(__scope, keyed.row.clone())}
                    }
                }
            }
        }
    }
}

/// One mapping group's cells.
fn mapping_row(__scope: &mut RenderScope, row: MappingRow) -> NodeHandle {
    let full = row.name.clone();
    rsx! {
        div { class: "rinchmon-slot rinchmon-detail-row", "data-backing": row.backing,
            span { class: "rinchmon-detail-td rinchmon-detail-path", title: full, {row.name} }
            span { class: "rinchmon-detail-td", {row.backing} }
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.count.to_string()} }
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.size} }
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.rss} }
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.pss} }
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.swap} }
        }
    }
}

/// The Files section: the open descriptors by number, sockets with their
/// protocol, state and ends.
#[component]
pub(super) fn files(view: Reads) -> NodeHandle {
    let files = List::of(view, |view| &view.files);
    let rows = files.rows;
    let missing = files.note;
    rsx! {
        div { class: "rinchmon-detail-section", "data-section": "files",
            {head(__scope, &files)}
            div { class: "rinchmon-detail-table", "data-table": "files",
                "data-missing": {move || if missing.get().is_some() { "true" } else { "false" }},
                span { class: "rinchmon-detail-th rinchmon-detail-number", "fd" }
                span { class: "rinchmon-detail-th", "Kind" }
                span { class: "rinchmon-detail-th", "Open on" }
                for keyed in rows.get() {
                    div { key: keyed.key, class: "rinchmon-slot",
                        {file_row(__scope, keyed.row.clone())}
                    }
                }
            }
        }
    }
}

/// One descriptor's cells.
fn file_row(__scope: &mut RenderScope, row: FileRow) -> NodeHandle {
    let full = row.target.clone();
    rsx! {
        div { class: "rinchmon-slot rinchmon-detail-row", "data-kind": row.kind,
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.fd.to_string()} }
            span { class: "rinchmon-detail-td", {row.kind} }
            span { class: "rinchmon-detail-td rinchmon-detail-path", title: full, {row.target} }
        }
    }
}

/// The Threads section: each thread's name, state and CPU, busiest first.
#[component]
pub(super) fn threads(view: Reads) -> NodeHandle {
    let threads = List::of(view, |view| &view.threads);
    let rows = threads.rows;
    let missing = threads.note;
    rsx! {
        div { class: "rinchmon-detail-section", "data-section": "threads",
            {head(__scope, &threads)}
            div { class: "rinchmon-detail-table", "data-table": "threads",
                "data-missing": {move || if missing.get().is_some() { "true" } else { "false" }},
                span { class: "rinchmon-detail-th rinchmon-detail-number", "tid" }
                span { class: "rinchmon-detail-th", "Name" }
                span { class: "rinchmon-detail-th", "State" }
                span { class: "rinchmon-detail-th rinchmon-detail-number", title: "Threads' worth of CPU since the last read", "CPU" }
                for keyed in rows.get() {
                    div { key: keyed.key, class: "rinchmon-slot",
                        {thread_row(__scope, keyed.row.clone())}
                    }
                }
            }
        }
    }
}

/// One thread's cells.
fn thread_row(__scope: &mut RenderScope, row: ThreadRow) -> NodeHandle {
    rsx! {
        div { class: "rinchmon-slot rinchmon-detail-row",
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.tid.to_string()} }
            span { class: "rinchmon-detail-td rinchmon-detail-path", {row.name} }
            span { class: "rinchmon-detail-td", {row.state} }
            span { class: "rinchmon-detail-td rinchmon-detail-number", {row.cpu} }
        }
    }
}

/// The Environment section: the variables by name.
#[component]
pub(super) fn environment(view: Reads) -> NodeHandle {
    let variables = List::of(view, |view| &view.environment);
    let rows = variables.rows;
    let missing = variables.note;
    rsx! {
        div { class: "rinchmon-detail-section", "data-section": "environment",
            {head(__scope, &variables)}
            div { class: "rinchmon-detail-table", "data-table": "environment",
                "data-missing": {move || if missing.get().is_some() { "true" } else { "false" }},
                span { class: "rinchmon-detail-th", "Name" }
                span { class: "rinchmon-detail-th", "Value" }
                for keyed in rows.get() {
                    div { key: keyed.key, class: "rinchmon-slot",
                        {variable_row(__scope, keyed.row.clone())}
                    }
                }
            }
        }
    }
}

/// One variable's cells.
fn variable_row(__scope: &mut RenderScope, row: VariableRow) -> NodeHandle {
    let full = row.value.clone();
    rsx! {
        div { class: "rinchmon-slot rinchmon-detail-row",
            span { class: "rinchmon-detail-td rinchmon-detail-name", {row.name} }
            span { class: "rinchmon-detail-td rinchmon-detail-path", title: full, {row.value} }
        }
    }
}

/// The Limits section: each resource's soft and hard limit.
#[component]
pub(super) fn limits(view: Reads) -> NodeHandle {
    let limits = List::of(view, |view| &view.limits);
    let rows = limits.rows;
    let missing = limits.note;
    rsx! {
        div { class: "rinchmon-detail-section", "data-section": "limits",
            {head(__scope, &limits)}
            div { class: "rinchmon-detail-table", "data-table": "limits",
                "data-missing": {move || if missing.get().is_some() { "true" } else { "false" }},
                span { class: "rinchmon-detail-th", "Limit" }
                span { class: "rinchmon-detail-th", title: "What the process may raise itself to, up to the hard limit", "Soft" }
                span { class: "rinchmon-detail-th", title: "What only a privileged process may raise", "Hard" }
                for keyed in rows.get() {
                    div { key: keyed.key, class: "rinchmon-slot",
                        {limit_row(__scope, keyed.row.clone())}
                    }
                }
            }
        }
    }
}

/// One limit's cells.
fn limit_row(__scope: &mut RenderScope, row: LimitRow) -> NodeHandle {
    rsx! {
        div { class: "rinchmon-slot rinchmon-detail-row",
            span { class: "rinchmon-detail-td", {row.name} }
            span { class: "rinchmon-detail-td", {row.soft} }
            span { class: "rinchmon-detail-td", {row.hard} }
        }
    }
}
