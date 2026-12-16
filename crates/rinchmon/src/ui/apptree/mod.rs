//! The app trees under the Load and Memory graphs: every app, and inside
//! each the processes, with what they use.
//!
//! The lines are the [`apptree`](crate::apptree) model's, recomputed on
//! each sample into a buffer the tree keeps; the list is given new lines
//! only when they differ, which between re-sorts is when a row came, went
//! or was opened. A virtual list draws the lines on screen, each bound to
//! its row by identity. When lines come or go above the top of the view,
//! the tree scrolls by as much, so what is at the top stays there.
//!
//! In Advanced mode a filter, typed into the panel's header, shows only
//! the rows it keeps ([`Filter`]); the rows' figures stay the whole app's.

mod card;
mod filter;
mod menu;
mod row;
mod text;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use rinch::prelude::*;
use rinch::reactive::{Effect, untracked};
use rinchmon_probe::sampler::SharedDemand;

pub(super) use filter::{TreeFilter, filter_field};
pub(super) use text::Since;

use super::act::Acting;
use super::detail::Open;
use super::{Choices, Data};
use crate::apptable::{AppTable, Row, RowId};
use crate::apptree::{Filter, Line, Order, Shown, SortBy, anchor};
use crate::settings::{Detail, Settings};

/// A line's height, in pixels: the stylesheet gives every row this height.
const ROW_HEIGHT: f64 = 24.0;

/// Lines drawn beyond the view's edges, so scrolling a little shows rows
/// already made.
const OVERSCAN: usize = 4;

/// The most processes a Memory tree names as on screen: its visible process
/// rows, up to this many. Their proportional memory is read again when it
/// has moved or is ten seconds old, whichever comes first, and before any
/// other's ([`MemoryPlan::shown_max_age`]); reading a large process's
/// memory map takes milliseconds, so this many at most.
///
/// [`MemoryPlan::shown_max_age`]: rinchmon_probe::process::MemoryPlan::shown_max_age
const MEMORY_ASKED: usize = 16;

/// Which panel's tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeKind {
    /// Load's: what is using and waiting for the CPUs.
    Load,
    /// Memory's: what holds memory.
    Memory,
}

impl TreeKind {
    /// Its `data-kind`.
    fn key(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::Memory => "mem",
        }
    }

    /// What its rows are sorted on.
    fn sort_by(self) -> SortBy {
        match self {
            Self::Load => SortBy::Threads,
            Self::Memory => SortBy::Ram,
        }
    }

    /// How much it shows, as remembered.
    fn detail(self, settings: &Settings) -> Detail {
        match self {
            Self::Load => settings.load_detail,
            Self::Memory => settings.memory_detail,
        }
    }

    /// Remembers how much it shows.
    fn set_detail(self, settings: &mut Settings, detail: Detail) {
        match self {
            Self::Load => settings.load_detail = detail,
            Self::Memory => settings.memory_detail = detail,
        }
    }

    /// The header's first column, and its figures' headers in Simple and
    /// in Advanced.
    fn headers(
        self,
    ) -> (
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    ) {
        match self {
            Self::Load => ("Working on", &["Threads"], &["Using", "Waiting", IO]),
            Self::Memory => ("Held by", &["RAM", "Swap"], &["RAM", "Swap", CHANGE, VRAM]),
        }
    }
}

/// Memory's column of change over ten minutes.
const CHANGE: &str = "10 min";

/// Memory's column of VRAM.
const VRAM: &str = "VRAM";

/// What Memory's VRAM column holds, on its header.
const VRAM_NOTE: &str = "VRAM resident on all GPUs together, its split by GPU on the name card; \
     ? when a GPU does not report a part of it. Of the processes rinchmon can read: without root, \
     other users' processes (the display server, other sessions) usually cannot be read, and the \
     VRAM they hold is not counted";

/// Load's column of time blocked on I/O, shown when it is measured.
const IO: &str = "I/O";

/// Why Load has no I/O column, on its Waiting header.
const IO_UNMEASURED: &str = "I/O waiting needs delay accounting (kernel.task_delayacct=1)";

/// What Memory's change column holds, on its header.
const CHANGE_NOTE: &str = "Memory gained or lost in the last ten minutes; in italics, since it \
     was first seen, less than ten minutes ago";

/// What a tree's lines share.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tree {
    data: Data,
    kind: TreeKind,
    /// What a full bar stands for: the largest app's figure.
    scale: Memo<f64>,
    /// Whether it shows the apps only.
    simple: Memo<bool>,
    /// Whether time blocked on I/O is measured, for Load's I/O column.
    io: Memo<bool>,
    /// Which rows are open.
    shown: Signal<Shown>,
    /// The row whose name card is open.
    card: Signal<Option<RowId>>,
    /// The lines it shows, in order.
    lines: Signal<Vec<Line>>,
    /// The row whose ⋯ menu is open.
    menu: Signal<Option<RowId>>,
    /// The process whose history is open.
    open: Open,
    /// What acts on a process.
    acting: Acting,
    /// What is typed to filter it.
    filter: TreeFilter,
}

/// What a tree keeps between samples, outside the reactive graph.
#[derive(Default)]
struct State {
    order: Order,
    /// The filter, as the text last set it and as it marked this sample.
    filter: Filter,
    /// The lines as this sample makes them, before they are compared.
    next: Vec<Line>,
    /// The list's scroll container.
    list: Option<NodeHandle>,
    /// Rows waiting to be walked, and the pids gathered for the sampler.
    walk: Vec<u32>,
    pids: Vec<u32>,
}

/// The switch between Simple and Advanced, for a panel's header.
#[component]
pub(super) fn mode_switch(kind: TreeKind) -> NodeHandle {
    let choices = use_context::<Choices>();
    let detail = Memo::new(move || choices.settings.with(|settings| kind.detail(settings)));
    rsx! {
        div { class: "rinchmon-mode", role: "radiogroup", "aria-label": "Detail",
            for choice in Detail::ALL {
                button {
                    key: choice.key(),
                    class: "rinchmon-mode-option",
                    role: "radio",
                    "aria-checked": {move || if detail.get() == choice { "true" } else { "false" }},
                    onclick: move || choices.change(|settings| kind.set_detail(settings, choice)),
                    {choice.label()}
                }
            }
        }
    }
}

/// The tree of `kind` for the samples in `data`, filtered by `filter`.
#[component]
pub(super) fn tree(data: Data, kind: TreeKind, filter: TreeFilter) -> NodeHandle {
    let choices = use_context::<Choices>();
    let demand = use_context::<SharedDemand>();
    let detail = Memo::new(move || choices.settings.with(|settings| kind.detail(settings)));
    let simple = Memo::new(move || detail.get() == Detail::Simple);
    let latest = data.latest;
    let lines: Signal<Vec<Line>> = Signal::new(Vec::new());
    let tree = Tree {
        data,
        kind,
        scale: Memo::new(move || {
            let simple = simple.get();
            latest.with(|frame| row::bar_scale(&frame.apps, kind, simple))
        }),
        simple,
        io: Memo::new(move || latest.with(|frame| frame.apps.io_measured())),
        shown: Signal::new(Shown::default()),
        card: Signal::new(None),
        lines,
        menu: filter.menu,
        open: use_context::<Open>(),
        acting: use_context::<Acting>(),
        filter,
    };
    // Held still while the pointer is over it.
    let held = Signal::new(false);
    let read = Memo::new(move || latest.with(|frame| frame.apps.is_read()));
    let state = Rc::new(RefCell::new(State::default()));
    let list = virtual_list(
        __scope,
        ROW_HEIGHT,
        move || lines.get(),
        Line::key,
        OVERSCAN,
        move |line, scope| row::line(tree, line, scope),
    );
    state.borrow_mut().list = Some(list.clone());
    Effect::new(move || on_sample(tree, &state, held, &demand));
    let beside = beside(tree, lines, list.clone(), __scope);
    let (first, simple_headers, advanced_headers) = kind.headers();
    let io = tree.io;
    let headers = move || {
        let headers = if simple.get() {
            simple_headers
        } else {
            advanced_headers
        };
        let unmeasured = !io.get() && headers.last() == Some(&IO);
        &headers[..headers.len() - usize::from(unmeasured)]
    };
    // Load's Waiting header says why there is no I/O column after it;
    // Memory's change column says what it holds.
    let note = move |header: &str| match header {
        "Waiting" if !io.get() => IO_UNMEASURED,
        CHANGE => CHANGE_NOTE,
        VRAM => VRAM_NOTE,
        _ => "",
    };
    rsx! {
        div {
            class: "rinchmon-apptree",
            "data-kind": kind.key(),
            "data-mode": {move || detail.get().key()},
            "data-io": {move || if io.get() { "true" } else { "false" }},
            onmouseenter: move || held.set(true),
            onmouseleave: move || held.set(false),
            div { class: "rinchmon-apptree-row rinchmon-apptree-header",
                div { {first} }
                if !simple.get() {
                    div { class: "rinchmon-apptree-procs", "Processes" }
                }
                div {}
                for header in headers().iter().copied() {
                    div { key: header, class: "rinchmon-apptree-num", title: {move || note(header)}, {header} }
                }
            }
            if !read.get() {
                div { class: "rinchmon-apptree-unavailable", "Processes could not be read" }
            }
            div { class: "rinchmon-apptree-body",
                {list}
                {beside}
            }
        }
    }
}

/// What `tree` does on a sample, or when what it shows changes: filters
/// it, makes its lines, says how many processes match, and asks the
/// sampler for what is in view. Held still while `held`.
fn on_sample(tree: Tree, state: &RefCell<State>, held: Signal<bool>, demand: &SharedDemand) {
    let Tree {
        data,
        kind,
        simple,
        lines,
        filter,
        ..
    } = tree;
    let latest = data.latest;
    let apps_only = simple.get();
    let changed = filter.text.with(|text| state.borrow_mut().filter.set(text));
    if changed {
        // Rows the last filter opened and the reader closed open again for
        // the new one.
        untracked(|| tree.shown.update(|shown| shown.closed.clear()));
    }
    let gone = tree.shown.with(|shown| {
        latest.with(|frame| {
            let held = untracked(|| held.get());
            let mut state = state.borrow_mut();
            follow(&mut state, &frame.apps, shown, apps_only, held, kind, lines);
            let matching = state.filter.matching();
            if untracked(|| filter.matching.get()) != matching {
                filter.matching.set(matching);
            }
            untracked(|| {
                lines.with(|lines| ask(&mut state, &frame.apps, kind, lines, demand));
            });
            shown
                .expanded
                .iter()
                .chain(&shown.all)
                .chain(&shown.closed)
                .any(|&id| frame.apps.find(id).is_none())
        })
    });
    if gone {
        latest.with(|frame| tree.shown.update(|shown| shown.forget_gone(&frame.apps)));
    }
}

/// What opens beside a row of `tree`, by the row's place among `lines`
/// in view in `list`: its name card, its ⋯ menu.
fn beside(
    tree: Tree,
    lines: Signal<Vec<Line>>,
    list: NodeHandle,
    scope: &mut RenderScope,
) -> NodeHandle {
    let __scope = scope;
    let card_place = place_of(tree.card, lines, list.clone());
    let menu_place = place_of(tree.menu, lines, list);
    rsx! {
        div { class: "rinchmon-slot",
            if let Some(id) = tree.card.get() {
                {card::card(__scope, tree, id, card_place)}
            }
            if let Some(id) = tree.menu.get() {
                {menu::menu(__scope, tree, id, menu_place)}
            }
        }
    }
}

/// The place of what `open` opens beside its row (a name card, a menu),
/// by the row's place among `lines` in view in `list`: worked out when it
/// opens, or the lines change under it.
fn place_of(
    open: Signal<Option<RowId>>,
    lines: Signal<Vec<Line>>,
    list: NodeHandle,
) -> Memo<Option<card::Place>> {
    Memo::new(move || {
        let id = open.get()?;
        let index = lines.with(|lines| {
            lines
                .iter()
                .position(|line| line.id == id && line.more.is_none())
        })?;
        let (scroll, height) = untracked(|| (list.scroll_top(), list.client_height()));
        Some(card::Place::of(
            line_top(index) - scroll,
            ROW_HEIGHT,
            height,
        ))
    })
}

/// Re-sorts if due, makes this sample's lines, and if they changed gives
/// them to the list; when it is scrolled down, scrolled so that the line
/// at the top stays there.
fn follow(
    state: &mut State,
    table: &AppTable,
    shown: &Shown,
    apps_only: bool,
    held: bool,
    kind: TreeKind,
    lines: Signal<Vec<Line>>,
) {
    let State {
        order,
        filter,
        next,
        list,
        ..
    } = state;
    order.resort_if_due(table, kind.sort_by(), Instant::now(), held);
    filter.mark(table);
    order.lines(table, shown, apps_only, filter, next);
    if untracked(|| lines.with(|now| now == next)) {
        return;
    }
    // At the top, the tree stays at the top: what is biggest shows first.
    // Scrolled down, it keeps the line the reader was looking at.
    if let Some(list) = list.as_ref().filter(|list| list.scroll_top() >= 1.0) {
        let top = list.scroll_top();
        let (first, offset) = top_line(top);
        let moved = untracked(|| lines.with(|old| anchor(old, first, next)));
        if let Some(moved) = moved.filter(|&moved| moved != first) {
            list.set_scroll_top(line_top(moved) + offset);
        }
    }
    lines.update(|lines| lines.clone_from(next));
}

/// The line at scroll position `top`, and how far into it `top` is.
fn top_line(top: f64) -> (usize, f64) {
    let first = (top.max(0.0) / ROW_HEIGHT).floor();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a scroll position over a row height is a small whole number"
    )]
    let index = first as usize;
    (index, top - first * ROW_HEIGHT)
}

/// The scroll position of line `index`'s top.
fn line_top(index: usize) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a tree holds far fewer than 2^52 lines"
    )]
    let index = index as f64;
    index * ROW_HEIGHT
}

/// Asks the sampler for what the lines in view need: for Load, how long
/// every process under them waited; for Memory, the memory of the
/// processes they show.
fn ask(state: &mut State, table: &AppTable, kind: TreeKind, lines: &[Line], demand: &SharedDemand) {
    let State {
        list, walk, pids, ..
    } = state;
    let Some(list) = list else { return };
    let (first, _) = top_line(list.scroll_top());
    let (shown, _) = top_line(list.client_height());
    let end = lines.len().min(first + shown + 2);
    pids.clear();
    for line in lines.get(first..end).unwrap_or(&[]) {
        let Some((at, row)) = table.find(line.id).filter(|_| line.more.is_none()) else {
            continue;
        };
        match kind {
            TreeKind::Load => {
                walk.clear();
                walk.push(at);
                while let Some(at) = walk.pop() {
                    if let Some(pid) = table.row(at).and_then(Row::pid) {
                        pids.push(pid);
                    }
                    walk.extend(table.children(at).map(|(child, _)| child));
                }
            }
            TreeKind::Memory if pids.len() < MEMORY_ASKED => pids.extend(row.pid()),
            TreeKind::Memory => {}
        }
    }
    pids.sort_unstable();
    pids.dedup();
    demand.set(|demand| {
        let asked = match kind {
            TreeKind::Load => &mut demand.waiting_of,
            TreeKind::Memory => &mut demand.memory_of,
        };
        asked.clear();
        asked.extend_from_slice(pids);
    });
}
