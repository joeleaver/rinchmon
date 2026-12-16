//! A row's name card, open while the pointer is on its name: where it
//! runs, what it runs, since when, and how the kernel treats it.

use std::fmt::{self, Write as _};
use std::time::{Duration, SystemTime};

use rinch::prelude::*;

use super::row::RowNow;
use super::{Tree, TreeKind};
use crate::apptable::RowId;
use crate::graph::Unit;

/// Where a card opens, in the tree's body: under its row when it fits
/// there, else over it. Never on the row, which the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// Its top this far from the body's top.
    Below(f64),
    /// Its bottom this far from the body's bottom.
    Above(f64),
}

impl Place {
    /// The room a card needs: its rows, at most eight, and its padding.
    const ROOM: f64 = 170.0;

    /// The place for a row whose top is `row_top` from the top of a body
    /// `height` high, rows being `row_height` high: below when the card
    /// fits there, else above, where the panel's head and figures leave
    /// room even for the first row.
    pub(super) fn of(row_top: f64, row_height: f64, height: f64) -> Self {
        let bottom = row_top + row_height;
        if height - bottom >= Self::ROOM {
            Self::Below(bottom)
        } else {
            Self::Above(height - row_top)
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Below(top) => write!(f, "top:{top}px"),
            Self::Above(bottom) => write!(f, "bottom:{bottom}px"),
        }
    }
}

/// The card of row `id`, at `place`. Its text is copied once, when it
/// opens: a row's folder, command and start do not change; its processes
/// and priority follow the samples.
pub(super) fn card(
    scope: &mut RenderScope,
    tree: Tree,
    id: RowId,
    place: Memo<Option<Place>>,
) -> NodeHandle {
    let __scope = scope;
    let latest = tree.data.latest;
    let now = Memo::new(move || latest.with(|frame| RowNow::find(&frame.apps, id)));
    // Copied once: the card is not drawn again as samples come.
    let opened = untracked(|| {
        latest.with(|frame| {
            let uptime = frame.host.uptime.as_ref().ok().copied();
            frame.apps.find(id).map(|(_, row)| {
                let text = |piece| frame.apps.text(piece).to_owned();
                let card = row.card;
                let texts = [text(card.folder), text(card.command), text(card.cgroup)];
                (card, frame.apps.unit(row), texts, uptime)
            })
        })
    });
    let Some((facts, unit, [folder, command, cgroup], uptime)) = opened else {
        return rsx! { div {} };
    };
    let folder = home_relative(&folder);
    let started = Started(facts.started.zip(uptime), SystemTime::now()).to_string();
    let rows: Vec<(&'static str, String)> = [
        ("Folder", folder),
        ("Command", command),
        ("Started", started),
        ("cgroup", cgroup),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .collect();
    // Load's waiting leaves out processes not measured yet; the card says
    // which. The line comes and goes with them; its text follows samples.
    let unknown = Memo::new(move || {
        tree.kind == TreeKind::Load && now.get().is_some_and(|row| row.figures.waits_unknown > 0)
    });
    // What it holds in VRAM, GPU by GPU, following the samples.
    let vram = Memo::new(move || {
        latest.with(|frame| {
            frame.apps.find(id).and_then(|(at, _)| {
                let text = split(frame.apps.vram(at));
                (!text.is_empty()).then_some(text)
            })
        })
    });
    let charged = unit
        .charged
        .map(|charged| Charged(charged, unit.cache, unit.kernel).to_string());
    rsx! {
        div {
            class: "rinchmon-hover-card rinchmon-name-card",
            style: {move || place.get().map_or_else(String::new, |place| place.to_string())},
            for (key, value) in rows.clone() {
                div { key: key, class: "rinchmon-name-card-row",
                    span { class: "rinchmon-name-card-key", {key} }
                    span { class: "rinchmon-name-card-value", {value} }
                }
            }
            div { class: "rinchmon-name-card-row",
                span { class: "rinchmon-name-card-key", "Processes" }
                span { class: "rinchmon-name-card-value", {move || Processes(now.get())} }
            }
            div { class: "rinchmon-name-card-row",
                span { class: "rinchmon-name-card-key", "Priority" }
                span { class: "rinchmon-name-card-value", {move || Priority(now.get().and_then(|row| row.nice))} }
            }
            if unknown.get() {
                div { class: "rinchmon-name-card-row",
                    span { class: "rinchmon-name-card-key", "Waiting" }
                    span { class: "rinchmon-name-card-value", {move || Unknown(now.get())} }
                }
            }
            if vram.get().is_some() {
                div { class: "rinchmon-name-card-row",
                    span { class: "rinchmon-name-card-key", "VRAM" }
                    span { class: "rinchmon-name-card-value", {move || vram.get().unwrap_or_default()} }
                }
            }
            if let Some(charged) = charged.clone() {
                div { class: "rinchmon-name-card-row",
                    span { class: "rinchmon-name-card-key", "Charged" }
                    span { class: "rinchmon-name-card-value", {charged} }
                }
            }
        }
    }
}

/// What a row holds in VRAM, GPU by GPU, each by its card's name:
/// `card0 12.0 KiB, card1 136.0 MiB`; a GPU that does not report a part of
/// it, `card0 not reported`.
fn split<'a>(held: impl Iterator<Item = (&'a str, Option<u64>)>) -> String {
    let mut text = String::new();
    for (place, (card, bytes)) in held.enumerate() {
        if place > 0 {
            text.push_str(", ");
        }
        // Writing into a `String` does not fail.
        let _ = match bytes {
            #[expect(
                clippy::cast_precision_loss,
                reason = "bytes beyond 2^53 are past any GPU's memory"
            )]
            Some(bytes) => write!(text, "{card} {}", Unit::Bytes.show(bytes as f64)),
            None => write!(text, "{card} not reported"),
        };
    }
    text
}

/// `folder` with the home folder written `~`.
fn home_relative(folder: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match folder.strip_prefix(home.as_str()) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => folder.to_owned(),
    }
}

/// When a process started: `14:02, 34 min ago`, from its start and the
/// uptime then, as of `now`.
struct Started(Option<(Duration, Duration)>, SystemTime);

impl fmt::Display for Started {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some((started, uptime)) = self.0 else {
            return Ok(());
        };
        let ago = uptime.saturating_sub(started);
        let Some(when) = self.1.checked_sub(ago) else {
            return Ok(());
        };
        if let Ok(when) = jiff::Timestamp::try_from(when) {
            let when = when
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .datetime();
            write!(f, "{:02}:{:02}, ", when.hour(), when.minute())?;
        }
        let minutes = ago.as_secs() / 60;
        match minutes {
            0 => f.write_str("just now"),
            1..60 => write!(f, "{minutes} min ago"),
            60..1_440 => write!(f, "{} h {} min ago", minutes / 60, minutes % 60),
            1_440..2_880 => f.write_str("1 day ago"),
            _ => write!(f, "{} days ago", minutes / 1_440),
        }
    }
}

/// `22, 61 threads`.
struct Processes(Option<RowNow>);

impl fmt::Display for Processes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(row) = self.0 else { return Ok(()) };
        let figures = row.figures;
        let threads = if figures.threads == 1 {
            "thread"
        } else {
            "threads"
        };
        write!(f, "{}, {} {threads}", figures.processes, figures.threads)
    }
}

/// How the scheduler favours it: `Normal`, `Lower (nice 10)`,
/// `Higher (nice -5)`.
struct Priority(Option<i8>);

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            None => Ok(()),
            Some(0) => f.write_str("Normal"),
            Some(nice) if nice > 0 => write!(f, "Lower (nice {nice})"),
            Some(nice) => write!(f, "Higher (nice {nice})"),
        }
    }
}

/// Why a row's waiting is marked as at least its figure: the processes
/// under it whose waiting is not known.
struct Unknown(Option<RowNow>);

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(row) = self.0 else {
            return Ok(());
        };
        let new = row.figures.waits_new;
        let other = row.figures.waits_unknown.saturating_sub(new);
        let plural = |n: u32| if n == 1 { "" } else { "es" };
        if new > 0 {
            write!(
                f,
                "{new} process{} started since the last sample; their waiting is not known yet",
                plural(new)
            )?;
        }
        if other > 0 {
            if new > 0 {
                f.write_str(". ")?;
            }
            write!(f, "{other} process{} not measured yet", plural(other))?;
        }
        Ok(())
    }
}

/// What a unit's cgroup is charged (`memory.current`), and of that its
/// page cache and kernel memory, when `memory.stat` was read:
/// `1.2 GiB: 800.0 MiB cache, 52.0 MiB kernel`.
struct Charged(u64, Option<u64>, Option<u64>);

impl fmt::Display for Charged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        #[expect(
            clippy::cast_precision_loss,
            reason = "bytes beyond 2^53 are past any machine's memory"
        )]
        let size = |bytes: u64| Unit::Bytes.show(bytes as f64);
        size(self.0).fmt(f)?;
        match (self.1, self.2) {
            (Some(cache), Some(kernel)) => {
                write!(f, ": {} cache, {} kernel", size(cache), size(kernel))
            }
            (Some(cache), None) => write!(f, ": {} cache", size(cache)),
            (None, Some(kernel)) => write!(f, ": {} kernel", size(kernel)),
            (None, None) => f.write_str(", its cache and kernel memory included"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::{Charged, Place, Priority, Started, Unknown, split};
    use crate::apptable::{AppTable, Row};
    use crate::ui::apptree::row::RowNow;

    #[test]
    fn unknown_waiting_says_which_processes() {
        let row = |unknown: u32, new: u32| {
            let mut row = RowNow::of(&AppTable::default(), 0, &Row::default());
            row.figures.waits_unknown = unknown;
            row.figures.waits_new = new;
            Unknown(Some(row)).to_string()
        };
        assert_eq!(
            row(1, 1),
            "1 process started since the last sample; their waiting is not known yet"
        );
        assert_eq!(
            row(5, 2),
            "2 processes started since the last sample; their waiting is not known yet. \
             3 processes not measured yet"
        );
        assert_eq!(row(0, 0), "");
    }

    #[test]
    fn a_charge_names_its_cache_and_kernel_memory() {
        let mib = |n: u64| n << 20;
        assert_eq!(
            Charged(mib(1_200), Some(mib(800)), Some(mib(52))).to_string(),
            "1.2 GiB: 800.0 MiB cache, 52.0 MiB kernel"
        );
        assert_eq!(
            Charged(mib(1_200), None, None).to_string(),
            "1.2 GiB, its cache and kernel memory included"
        );
    }

    #[test]
    fn a_card_opens_below_its_row_when_it_fits_there_else_above() {
        // A tall body: the first row's card goes below it.
        assert_eq!(Place::of(0.0, 24.0, 400.0), Place::Below(24.0));
        // Near its bottom, or in a short body, above.
        assert_eq!(Place::of(300.0, 24.0, 400.0), Place::Above(100.0));
        assert_eq!(Place::of(24.0, 24.0, 140.0), Place::Above(116.0));
        assert_eq!(Place::Below(24.0).to_string(), "top:24px");
        assert_eq!(Place::Above(100.0).to_string(), "bottom:100px");
    }

    #[test]
    fn vram_is_split_by_gpu_and_a_part_not_reported_says_so() {
        let held = [("card0", Some(12 << 10)), ("card1", None)];
        assert_eq!(
            split(held.into_iter()),
            "card0 12.0 KiB, card1 not reported"
        );
        assert_eq!(split(std::iter::empty()), "");
    }

    #[test]
    fn priority_is_written_in_words() {
        assert_eq!(Priority(Some(0)).to_string(), "Normal");
        assert_eq!(Priority(Some(10)).to_string(), "Lower (nice 10)");
        assert_eq!(Priority(Some(-5)).to_string(), "Higher (nice -5)");
        assert_eq!(Priority(None).to_string(), "");
    }

    #[test]
    fn a_start_is_how_long_ago() {
        let now = SystemTime::now();
        let at = |started: u64, uptime: u64| {
            let text = Started(
                Some((Duration::from_secs(started), Duration::from_secs(uptime))),
                now,
            )
            .to_string();
            text.split_once(", ")
                .map(|(_, ago)| ago.to_owned())
                .unwrap_or(text)
        };
        assert_eq!(at(100, 130), "just now");
        assert_eq!(at(100, 100 + 34 * 60), "34 min ago");
        assert_eq!(at(0, 3 * 3_600 + 5 * 60), "3 h 5 min ago");
        assert_eq!(at(0, 86_400 + 600), "1 day ago");
        assert_eq!(at(0, 3 * 86_400), "3 days ago");
        assert_eq!(Started(None, now).to_string(), "");
    }
}
