//! One line of an app tree: a row's name, its bar and its figures, or the
//! line counting a group's rows not shown.

use std::fmt;

use rinch::prelude::*;
use rinchmon_probe::apps::Totals;

use super::{Tree, TreeKind};
use crate::apptable::{AppTable, Change, Row};
use crate::apptree::{EVERYTHING, Line};
use crate::biggest::ShortName;
use crate::graph::{Colour, Unit};
use crate::ui::text::Segment;

/// How much memory a row must have gained in ten minutes for its change
/// to stand out.
const GREW: i64 = 512 << 20;

/// What a line shows of its row at one sample, copied out of the table so
/// the line's bindings re-run only when it changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RowNow {
    pub(super) children: u32,
    pub(super) pid: Option<u32>,
    pub(super) figures: Totals,
    pub(super) change: Option<Change>,
    pub(super) ended: bool,
    pub(super) charged: Option<u64>,
    pub(super) nice: Option<i8>,
    pub(super) label: ShortName,
    pub(super) tag: ShortName,
}

impl RowNow {
    pub(super) fn of(row: &Row) -> Self {
        Self {
            children: row.children,
            pid: row.pid,
            figures: row.figures,
            change: row.change,
            ended: row.ended.is_some(),
            charged: row.card.charged,
            nice: row.card.nice,
            label: ShortName::new(&row.label),
            tag: ShortName::new(&row.tag),
        }
    }
}

/// The value a tree's bars are scaled to: its largest app's.
pub(super) fn bar_scale(table: &AppTable, kind: TreeKind) -> f64 {
    table
        .apps()
        .map(|(_, row)| kind.bar_total(&row.figures, row.card.charged))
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
        let parent = line.id;
        return rsx! {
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
        };
    }
    let id = line.id;
    let latest = tree.data.latest;
    let now =
        Memo::new(move || latest.with(|frame| frame.apps.find(id).map(|(_, row)| RowNow::of(row))));
    let get = move || now.get();
    let kind = tree.kind;
    let scale = tree.scale;
    let simple = tree.simple;
    let expanded = Memo::new(move || tree.shown.with(|shown| shown.expanded.contains(&id)));
    let opens = move || !simple.get() && get().is_some_and(|row| row.children > 0);
    let segment = move |which: usize| {
        // The cgroup's own charge shows in Advanced alone.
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
            "data-depth": {move || Depth(current.get().depth)},
            "data-ended": {move || if get().is_some_and(|row| row.ended) { "true" } else { "false" }},
            "data-active": {move || if carded.get() { "true" } else { "false" }},
            div {
                class: "rinchmon-apptree-name",
                onclick: move || if opens() { tree.shown.update(|shown| shown.toggle(id)) },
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
                span { class: "rinchmon-apptree-tag", {move || Label(get().map(|row| row.tag))} }
            }
            if !simple.get() {
                div { class: "rinchmon-apptree-procs", {move || Count(get())} }
            }
            div { class: "rinchmon-apptree-bar",
                div { class: "rinchmon-seg", style: {move || segment(0)} }
                div { class: "rinchmon-seg", style: {move || segment(1)} }
                div { class: "rinchmon-seg", style: {move || segment(2)} }
            }
            div { class: "rinchmon-apptree-num", {move || figure(first())} }
            if kind == TreeKind::Memory || !simple.get() {
                div { class: "rinchmon-apptree-num", {move || figure(1)} }
            }
            if !simple.get() && (kind == TreeKind::Memory || tree.io.get()) {
                div {
                    class: "rinchmon-apptree-num",
                    "data-tone": {move || tone(get(), kind)},
                    "data-young": {move || if kind == TreeKind::Memory { young(get()) } else { "false" }},
                    {move || figure(2)}
                }
            }
        }
    }
}

/// Whether a row's last figure stands out: a memory row that grew fast.
fn tone(row: Option<RowNow>, kind: TreeKind) -> &'static str {
    match (kind, row.and_then(|row| row.change)) {
        (TreeKind::Memory, Some(change)) if change.bytes >= GREW => "up",
        _ => "",
    }
}

/// Whether a row's change is since it was first seen, less than ten
/// minutes ago, rather than over ten minutes.
fn young(row: Option<RowNow>) -> &'static str {
    match row.and_then(|row| row.change) {
        Some(Change { full: false, .. }) => "true",
        _ => "false",
    }
}

/// A label or tag, or nothing.
struct Label(Option<ShortName>);

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.map_or(Ok(()), |name| name.fmt(f))
    }
}

/// A row's count: an app's processes, a process's pid.
struct Count(Option<RowNow>);

impl fmt::Display for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(RowNow { pid: Some(pid), .. }) => write!(f, "pid {pid}"),
            Some(row) => write!(f, "{}", row.figures.processes),
            None => Ok(()),
        }
    }
}

/// A row's figure `which` in its tree's columns, or a dash.
pub(super) struct Figure(
    pub(super) Option<RowNow>,
    pub(super) TreeKind,
    pub(super) usize,
);

impl fmt::Display for Figure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(row) = self.0 else {
            return Ok(());
        };
        let figures = &row.figures;
        #[expect(
            clippy::cast_precision_loss,
            reason = "bytes beyond 2^53 are past any machine's memory"
        )]
        let size = |bytes: u64| Unit::Bytes.show(bytes as f64);
        match (self.1, self.2) {
            (TreeKind::Load, 0) => threads(f, Some(figures.using), 0),
            (TreeKind::Load, 1) => threads(f, figures.waiting, figures.waits_unknown),
            (TreeKind::Load, 2) => threads(f, figures.io, figures.waits_unknown),
            (TreeKind::Load, _) => {
                let total =
                    figures.using + figures.waiting.unwrap_or(0.0) + figures.io.unwrap_or(0.0);
                threads(f, Some(total), figures.waits_unknown)
            }
            (TreeKind::Memory, 0) => size(figures.ram).fmt(f),
            (TreeKind::Memory, 1) if figures.swap == 0 => f.write_str("–"),
            (TreeKind::Memory, 1) => size(figures.swap).fmt(f),
            (TreeKind::Memory, _) => Changed(row.change.map(|change| change.bytes)).fmt(f),
        }
    }
}

/// Threads to a tenth, or a dash for none or none known. A sum that
/// leaves out `unknown` processes (new ones, whose waits take two samples
/// to measure) is marked as at least that: `24.1+`.
fn threads(f: &mut fmt::Formatter<'_>, value: Option<f32>, unknown: u32) -> fmt::Result {
    match value {
        Some(value) if value >= 0.05 => {
            write!(f, "{value:.1}")?;
            if unknown > 0 {
                f.write_str("+")
            } else {
                Ok(())
            }
        }
        _ => f.write_str("–"),
    }
}

/// A memory change: `+512 MiB`, `−1.2 GiB`, or a dash for none or none
/// known.
struct Changed(Option<i64>);

impl fmt::Display for Changed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(change) if change.unsigned_abs() >= 1 << 20 => {
                f.write_str(if change > 0 { "+" } else { "−" })?;
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "bytes beyond 2^53 are past any machine's memory"
                )]
                let size = change.unsigned_abs() as f64;
                Unit::Bytes.show(size).fmt(f)
            }
            _ => f.write_str("–"),
        }
    }
}

impl TreeKind {
    /// What a row's bar adds up to, for the tree's scale.
    pub(super) fn bar_total(self, figures: &Totals, charged: Option<u64>) -> f64 {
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
                let beyond = charged.map_or(0, |charged| charged.saturating_sub(figures.ram));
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
            // What its cgroup is charged beyond its processes' RAM: the
            // page cache and kernel memory they caused.
            (Self::Memory, _) => row
                .charged
                .map(|charged| charged.saturating_sub(figures.ram) as f64),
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
            (Self::Memory, _) => Colour::MemCache,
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

/// How many apps "Everything else" holds.
struct Apps(u32);

impl fmt::Display for Apps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            1 => write!(f, "1 app"),
            n => write!(f, "{n} apps"),
        }
    }
}

/// A line's depth, as its `data-depth`.
struct Depth(u8);

impl fmt::Display for Depth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A counting line's text.
struct More(u32);

impl fmt::Display for More {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} more", self.0)
    }
}
