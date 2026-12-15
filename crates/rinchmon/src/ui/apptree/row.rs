//! One line of an app tree: a row's name, its bar and its figures, or the
//! line counting a group's rows not shown.

use rinch::prelude::*;
use rinchmon_probe::apps::Totals;

use super::menu;
use super::text::{Apps, Count, Depth, Figure, Label, MemoryAge, More, Tag, tone, young};
use super::{Tree, TreeKind};
use crate::apptable::{AppTable, Change, Row, RowId, Twin, Unit, VramTotal};
use crate::apptree::{EVERYTHING, Line};
use crate::biggest::ShortName;
use crate::graph::Colour;
use crate::ui::text::Segment;

/// What a line shows of its row at one sample, copied out of the table so
/// the line's bindings re-run only when it changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RowNow {
    pub(super) children: u32,
    pub(super) pid: Option<u32>,
    pub(super) figures: Totals,
    pub(super) change: Option<Change>,
    /// How old its proportional memory was, in whole seconds.
    pub(super) memory_age: Option<u64>,
    pub(super) ended: bool,
    /// What its cgroup is charged beyond its processes' memory: the page
    /// cache no process maps, and the kernel's memory.
    pub(super) cache: Option<u64>,
    pub(super) kernel: Option<u64>,
    pub(super) nice: Option<i8>,
    pub(super) label: ShortName,
    pub(super) tag: ShortName,
    /// What tells it apart from another app's row of the same label.
    pub(super) twin: Twin,
    /// Its resident VRAM on all GPUs together.
    pub(super) vram: VramTotal,
}

impl RowNow {
    /// What the row `id` of `table` shows, while the table has it.
    pub(super) fn find(table: &AppTable, id: RowId) -> Option<Self> {
        table.find(id).map(|(at, row)| Self::of(table, at, row))
    }

    /// What `row`, the row at `at` of `table`, shows.
    pub(super) fn of(table: &AppTable, at: u32, row: &Row) -> Self {
        let unit = table.unit(row);
        Self {
            children: row.children,
            pid: row.pid(),
            figures: row.figures,
            change: row.change,
            memory_age: row.memory_age.map(|age| age.as_secs()),
            ended: row.ended.is_some(),
            cache: unit.unmapped,
            kernel: unit.kernel,
            nice: row.card.nice,
            label: ShortName::new(table.text(row.label)),
            tag: ShortName::new(table.text(row.tag)),
            twin: row.twin,
            vram: table.vram_total(at),
        }
    }
}

/// The value a tree's bars are scaled to: its largest app's, of the
/// segments it draws in Simple or in Advanced.
pub(super) fn bar_scale(table: &AppTable, kind: TreeKind, simple: bool) -> f64 {
    table
        .apps()
        .map(|(_, row)| kind.bar_total(&row.figures, &table.unit(row), simple))
        .fold(0.0, f64::max)
}

/// A line of `tree`. The list draws a line once for its key; what else
/// it is (its depth, the count of a counting line) follows `tree`'s lines.
pub(super) fn line(tree: Tree, line: Line, scope: &mut RenderScope) -> NodeHandle {
    let __scope = scope;
    let key = line.key();
    let lines = tree.lines;
    let current = Memo::new(move || {
        lines
            .with(|lines| lines.iter().find(|shown| shown.key() == key).copied())
            .unwrap_or(line)
    });
    if line.id == EVERYTHING {
        return everything(tree, current, __scope);
    }
    if line.more.is_some() {
        return more(tree, current, line.id, __scope);
    }
    let id = line.id;
    let latest = tree.data.latest;
    let now = Memo::new(move || latest.with(|frame| RowNow::find(&frame.apps, id)));
    let get = move || now.get();
    let kind = tree.kind;
    let scale = tree.scale;
    let simple = tree.simple;
    let expanded = Memo::new(move || current.get().open);
    let opens = move || !simple.get() && get().is_some_and(|row| row.children > 0);
    let segment = move |which: usize| {
        // A unit's cache and kernel memory show in Advanced alone.
        let shown = which < 2 || kind == TreeKind::Load || !simple.get();
        let share = get().filter(|_| shown).and_then(|row| {
            let total = scale.get();
            let part = kind.segment(&row, which)?;
            (total > 0.0).then_some(part / total)
        });
        Segment(share, kind.segment_colour(which).css())
    };
    // Simple's one Load figure is the threads the row occupies.
    let first = move || {
        if simple.get() && kind == TreeKind::Load {
            3
        } else {
            0
        }
    };
    let figure = move |which: usize| Figure(get(), kind, which);
    let carded = Memo::new(move || tree.card.get() == Some(id));
    rsx! {
        div {
            class: "rinchmon-apptree-row",
            oncontextmenu: move || menu::open(tree, id, false),
            "data-depth": {move || Depth(current.get().depth)},
            "data-ended": {move || if get().is_some_and(|row| row.ended) { "true" } else { "false" }},
            "data-active": {move || if carded.get() { "true" } else { "false" }},
            div {
                class: "rinchmon-apptree-name",
                onclick: move || if opens() {
                    let filtering = tree.filter.is_on();
                    tree.shown.update(|shown| shown.set_open(id, !expanded.get(), filtering));
                },
                onmouseenter: move || tree.card.set(Some(id)),
                onmouseleave: move || if tree.card.get() == Some(id) { tree.card.set(None) },
                if !simple.get() {
                    span {
                        class: "rinchmon-chevron",
                        {move || match (opens(), expanded.get()) {
                            (false, _) => "",
                            (true, false) => "▸",
                            (true, true) => "▾",
                        }}
                    }
                }
                span { class: "rinchmon-apptree-label", {move || Label(get().map(|row| row.label))} }
                span { class: "rinchmon-apptree-tag", {move || Tag(get())} }
                {actions(tree, id, __scope)}
            }
            if !simple.get() {
                div { class: "rinchmon-apptree-procs", {move || Count(get())} }
            }
            {bar(__scope, kind, segment)}
            div {
                class: "rinchmon-apptree-num",
                title: {move || MemoryAge(get().filter(|_| kind == TreeKind::Memory))},
                {move || figure(first())}
            }
            if kind == TreeKind::Memory || !simple.get() {
                div { class: "rinchmon-apptree-num", {move || figure(1)} }
            }
            if !simple.get() && (kind == TreeKind::Memory || tree.io.get()) {
                div {
                    class: "rinchmon-apptree-num",
                    "data-tone": {move || tone(get().and_then(|row| row.change), kind)},
                    "data-young": {move || if kind == TreeKind::Memory { young(get().and_then(|row| row.change)) } else { "false" }},
                    {move || figure(2)}
                }
            }
            if !simple.get() && kind == TreeKind::Memory {
                div { class: "rinchmon-apptree-num", {move || figure(3)} }
            }
        }
    }
}

/// A line's bar: its segments, each `segment` of them, Memory's four and
/// Load's three.
fn bar(
    scope: &mut RenderScope,
    kind: TreeKind,
    segment: impl Fn(usize) -> Segment + Copy + 'static,
) -> NodeHandle {
    let __scope = scope;
    rsx! {
        div { class: "rinchmon-apptree-bar",
            div { class: "rinchmon-seg", style: {move || segment(0)} }
            div { class: "rinchmon-seg", style: {move || segment(1)} }
            div { class: "rinchmon-seg", style: {move || segment(2)} }
            if kind == TreeKind::Memory {
                div { class: "rinchmon-seg", style: {move || segment(3)} }
            }
        }
    }
}

/// The button that opens row `id`'s ⋯ menu: on every row, shown only
/// on one that has actions, while the pointer is on its name or its menu
/// is open.
fn actions(tree: Tree, id: RowId, scope: &mut RenderScope) -> NodeHandle {
    let __scope = scope;
    let has = Memo::new(move || menu::has(tree, id));
    rsx! {
        button {
            class: "rinchmon-apptree-actions",
            title: "Actions",
            "aria-label": "Actions",
            "aria-haspopup": "menu",
            "data-has": {move || if has.get() { "true" } else { "false" }},
            "data-open": {move || if tree.menu.get() == Some(id) { "true" } else { "false" }},
            onclick: move || menu::open(tree, id, true),
            "⋯"
        }
    }
}

impl TreeKind {
    /// What a row's bar adds up to, for the tree's scale: in Simple,
    /// without the segments only Advanced draws.
    pub(super) fn bar_total(self, figures: &Totals, unit: &Unit, simple: bool) -> f64 {
        match self {
            Self::Load => {
                f64::from(figures.using)
                    + f64::from(figures.waiting.unwrap_or(0.0))
                    + f64::from(figures.io.unwrap_or(0.0))
            }
            #[expect(
                clippy::cast_precision_loss,
                reason = "bytes beyond 2^53 are past any machine's memory"
            )]
            Self::Memory => {
                let beyond = if simple {
                    0
                } else {
                    unit.unmapped.unwrap_or(0) + unit.kernel.unwrap_or(0)
                };
                (figures.ram + figures.swap + beyond) as f64
            }
        }
    }

    /// The value of a row's bar segment `which`.
    #[expect(
        clippy::cast_precision_loss,
        reason = "bytes beyond 2^53 are past any machine's memory"
    )]
    fn segment(self, row: &RowNow, which: usize) -> Option<f64> {
        let figures = &row.figures;
        match (self, which) {
            (Self::Load, 0) => Some(f64::from(figures.using)),
            (Self::Load, 1) => figures.waiting.map(f64::from),
            (Self::Load, _) => figures.io.map(f64::from),
            (Self::Memory, 0) => Some(figures.ram as f64),
            (Self::Memory, 1) => Some(figures.swap as f64),
            // What a unit's cgroup is charged beyond its processes' memory,
            // from its `memory.stat`: never taken as `memory.current` less
            // their RAM, which counts shared pages differently.
            (Self::Memory, 2) => row.cache.map(|cache| cache as f64),
            (Self::Memory, _) => row.kernel.map(|kernel| kernel as f64),
        }
    }

    /// The colour of bar segment `which`.
    fn segment_colour(self, which: usize) -> Colour {
        match (self, which) {
            (Self::Load, 0) => Colour::LoadUsing,
            (Self::Load, 1) => Colour::LoadWaiting,
            (Self::Load, _) => Colour::LoadIo,
            (Self::Memory, 0) => Colour::MemUsed,
            (Self::Memory, 1) => Colour::Swap,
            (Self::Memory, 2) => Colour::MemCache,
            (Self::Memory, _) => Colour::MemKernel,
        }
    }
}

/// The line under a group's first processes that shows the rest of
/// `parent`'s, saying how many there are.
fn more(tree: Tree, current: Memo<Line>, parent: RowId, scope: &mut RenderScope) -> NodeHandle {
    let __scope = scope;
    rsx! {
        div {
            class: "rinchmon-apptree-row",
            "data-depth": {move || Depth(current.get().depth)},
            "data-more": "",
            onclick: move || tree.shown.update(|shown| shown.show_all(parent)),
            div { class: "rinchmon-apptree-name",
                span { class: "rinchmon-chevron" }
                span { class: "rinchmon-apptree-label", {move || More(current.get().more.unwrap_or(0))} }
            }
        }
    }
}

/// The line under the first apps that opens and closes the rest, saying
/// how many there are.
fn everything(tree: Tree, current: Memo<Line>, scope: &mut RenderScope) -> NodeHandle {
    let __scope = scope;
    let open = Memo::new(move || tree.shown.with(|shown| shown.everything));
    rsx! {
        div {
            class: "rinchmon-apptree-row",
            "data-depth": "0",
            "data-more": "",
            "data-everything": {move || if open.get() { "open" } else { "closed" }},
            onclick: move || tree.shown.update(|shown| shown.everything = !shown.everything),
            div { class: "rinchmon-apptree-name",
                span { class: "rinchmon-chevron", {move || if open.get() { "▾" } else { "▸" }} }
                span { class: "rinchmon-apptree-label", "Everything else" }
                span { class: "rinchmon-apptree-tag", {move || Apps(current.get().more.unwrap_or(0))} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rinchmon_probe::apps::Totals;

    use super::TreeKind;
    use crate::apptable::Unit;

    #[test]
    fn a_memory_bar_adds_the_cache_no_process_maps_in_advanced_alone() {
        let figures = Totals {
            ram: 1_000,
            swap: 100,
            ..Totals::default()
        };
        // A gigabyte file mapped and touched: in the processes' RAM, and in
        // the cgroup's page cache, of which only 50 bytes are unmapped.
        let unit = Unit {
            cache: Some(950),
            unmapped: Some(50),
            kernel: Some(10),
            ..Unit::default()
        };
        let advanced = TreeKind::Memory.bar_total(&figures, &unit, false);
        assert!((advanced - 1_160.0).abs() < f64::EPSILON, "{advanced}");
        let simple = TreeKind::Memory.bar_total(&figures, &unit, true);
        assert!(
            (simple - 1_100.0).abs() < f64::EPSILON,
            "Simple draws RAM and swap: {simple}"
        );
    }
}
