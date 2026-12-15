//! What a tree's line says: its figures, counts and titles, written
//! straight into the text they show without allocating.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rinchmon_probe::gpu::ProcessVramSource;

use super::TreeKind;
use super::row::RowNow;
use crate::apptable::{Change, Twin, VramTotal};
use crate::biggest::ShortName;
use crate::graph::Unit;

/// How much memory a row must have gained in ten minutes for its change
/// to stand out.
const GREW: i64 = 512 << 20;

/// Whether a row's last figure stands out: a memory row that grew fast.
pub(super) fn tone(change: Option<Change>, kind: TreeKind) -> &'static str {
    match (kind, change) {
        (TreeKind::Memory, Some(change)) if change.bytes >= GREW => "up",
        _ => "",
    }
}

/// Whether a row's change is since it was first seen, less than ten
/// minutes ago, rather than over ten minutes.
pub(super) fn young(change: Option<Change>) -> &'static str {
    match change {
        Some(Change { full: false, .. }) => "true",
        _ => "false",
    }
}

/// A label or tag, or nothing.
pub(super) struct Label(pub(super) Option<ShortName>);

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.map_or(Ok(()), |name| name.fmt(f))
    }
}

/// A row's tag, and what tells it apart from another app's row of the
/// same name: `app · since 13:21`, `app · pid 4120`.
pub(super) struct Tag(pub(super) Option<RowNow>);

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(row) = self.0 else {
            return Ok(());
        };
        row.tag.fmt(f)?;
        let gap = if row.tag.is_empty() { "" } else { " · " };
        match row.twin {
            Twin::None => Ok(()),
            Twin::Since(since) => {
                f.write_str(gap)?;
                Since(since, SystemTime::now()).fmt(f)
            }
            Twin::Pid(pid) => write!(f, "{gap}pid {pid}"),
        }
    }
}

/// `since 13:21`: when something started, `since` seconds after the
/// epoch, in the local time zone, with its day when that is not `now`'s
/// (`since 10 Dec 13:21`).
pub(in crate::ui) struct Since(pub(in crate::ui) u64, pub(in crate::ui) SystemTime);

impl fmt::Display for Since {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let zone = jiff::tz::TimeZone::system();
        let local = |when: SystemTime| {
            jiff::Timestamp::try_from(when)
                .ok()
                .map(|when| when.to_zoned_datetime(zone.clone()).datetime())
        };
        let Some(when) = local(UNIX_EPOCH + Duration::from_secs(self.0)) else {
            return Ok(());
        };
        f.write_str("since ")?;
        if local(self.1).is_none_or(|now| now.date() != when.date()) {
            let month = MONTHS[usize::try_from(when.month() - 1).unwrap_or(0) % 12];
            write!(f, "{} {month} ", when.day())?;
        }
        write!(f, "{:02}:{:02}", when.hour(), when.minute())
    }
}

/// A row's count: an app's processes, a process's pid.
pub(super) struct Count(pub(super) Option<RowNow>);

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
            (TreeKind::Memory, 2) => Changed(row.change.map(|change| change.bytes)).fmt(f),
            (TreeKind::Memory, _) => match row.vram {
                VramTotal::None => f.write_str("–"),
                VramTotal::NotReported => f.write_str("?"),
                VramTotal::Bytes(bytes) => size(bytes).fmt(f),
            },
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

/// How old a row's proportional memory may be (`Proportional memory read
/// up to 3 min ago`), or which of its processes still show their resident
/// memory: for its RAM figure's title. Nothing when it is fresh.
pub(super) struct MemoryAge(pub(super) Option<RowNow>);

/// How old proportional memory must be for its title to say so.
const STALE_AFTER: u64 = 5;

impl fmt::Display for MemoryAge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(row) = self.0 else {
            return Ok(());
        };
        let figures = &row.figures;
        match figures.resident_only {
            0 => {}
            n if n == figures.processes => {
                return f.write_str(
                    "Resident memory (RSS), shared pages counted in full: its proportional \
                     memory is not read yet",
                );
            }
            1 => f.write_str("1 process shows its resident memory until it is read. ")?,
            n => write!(
                f,
                "{n} processes show their resident memory until it is read. "
            )?,
        }
        match row.memory_age {
            Some(age) if age >= STALE_AFTER => {
                let up_to = if figures.processes > 1 { "up to " } else { "" };
                write!(f, "Proportional memory read {up_to}")?;
                if age < 120 {
                    write!(f, "{age} s ago")
                } else {
                    write!(f, "{} min ago", age / 60)
                }
            }
            _ => Ok(()),
        }
    }
}

/// A memory change: `+512 MiB`, `−1.2 GiB`, or a dash for none or none
/// known.
pub(super) struct Changed(pub(super) Option<i64>);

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
/// How many apps "Everything else" holds.
pub(super) struct Apps(pub(super) u32);

impl fmt::Display for Apps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            1 => write!(f, "1 app"),
            n => write!(f, "{n} apps"),
        }
    }
}

/// A line's depth, as its `data-depth`.
pub(super) struct Depth(pub(super) u8);

impl fmt::Display for Depth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A counting line's text.
pub(super) struct More(pub(super) u32);

impl fmt::Display for More {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} more", self.0)
    }
}

/// What Memory's VRAM column holds, on its header, when every GPU's
/// figures cover every process.
const VRAM_NOTE: &str = "VRAM resident on all GPUs together, its split by GPU on the name card; \
     ? when a GPU does not report a part of it";

/// What Memory's VRAM column holds, on its header, when a GPU's figures
/// are of only the processes this user could read.
const VRAM_NOTE_YOURS: &str = "VRAM resident on all GPUs together, its split by GPU on the name \
     card; ? when a GPU does not report a part of it. Other users' processes could not be read, \
     so the VRAM they hold is not counted";

/// What Memory's VRAM column holds, from where each GPU's figures come
/// (`sources`): whether it leaves out other users' processes is what
/// could be read, not who runs rinchmon.
pub(super) fn vram_note(
    mut sources: impl Iterator<Item = Option<ProcessVramSource>>,
) -> &'static str {
    if sources.any(|source| source == Some(ProcessVramSource::YourClients)) {
        VRAM_NOTE_YOURS
    } else {
        VRAM_NOTE
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use rinchmon_probe::gpu::ProcessVramSource::{AllClients, Library, YourClients};

    use super::{
        Figure, MemoryAge, RowNow, Since, Tag, VRAM_NOTE, VRAM_NOTE_YOURS, vram_note, young,
    };
    use crate::apptable::{AppTable, Change, Row, Twin, VramTotal};
    use crate::biggest::ShortName;
    use crate::ui::apptree::TreeKind;

    fn row(processes: u32, resident_only: u32, age: Option<u64>) -> RowNow {
        let mut row = RowNow::of(&AppTable::default(), 0, &Row::default());
        row.figures.processes = processes;
        row.figures.resident_only = resident_only;
        row.memory_age = age;
        row
    }

    #[test]
    fn a_ram_title_says_how_old_its_proportional_memory_is() {
        let title = |row| MemoryAge(Some(row)).to_string();
        assert_eq!(title(row(1, 0, Some(2))), "", "fresh");
        assert_eq!(
            title(row(1, 0, Some(40))),
            "Proportional memory read 40 s ago"
        );
        assert_eq!(
            title(row(12, 0, Some(300))),
            "Proportional memory read up to 5 min ago"
        );
        assert_eq!(
            title(row(3, 3, None)),
            "Resident memory (RSS), shared pages counted in full: its proportional memory \
             is not read yet"
        );
        assert_eq!(
            title(row(3, 1, Some(9))),
            "1 process shows its resident memory until it is read. Proportional memory \
             read up to 9 s ago"
        );
        assert_eq!(MemoryAge(None).to_string(), "");
    }

    #[test]
    fn the_vram_column_is_a_dash_for_none_and_a_question_mark_when_not_reported() {
        let vram = |vram| {
            let mut now = row(1, 0, None);
            now.vram = vram;
            Figure(Some(now), TreeKind::Memory, 3).to_string()
        };
        assert_eq!(vram(VramTotal::None), "–");
        assert_eq!(vram(VramTotal::NotReported), "?");
        assert_eq!(vram(VramTotal::Bytes(136 << 20)), "136.0 MiB");
    }

    #[test]
    fn a_change_since_a_row_was_first_seen_is_marked() {
        let with = |change| {
            let mut now = row(1, 0, None);
            now.change = change;
            young(now.change)
        };
        assert_eq!(
            with(Some(Change {
                bytes: 5,
                full: false
            })),
            "true"
        );
        assert_eq!(
            with(Some(Change {
                bytes: 5,
                full: true
            })),
            "false"
        );
        assert_eq!(with(None), "false");
    }

    #[test]
    fn a_twin_is_told_apart_after_its_tag() {
        let tag = |tag: &str, twin| {
            let mut now = row(1, 0, None);
            now.tag = ShortName::new(tag);
            now.twin = twin;
            Tag(Some(now)).to_string()
        };
        assert_eq!(tag("app", Twin::None), "app");
        assert_eq!(tag("app", Twin::Pid(4_120)), "app · pid 4120");
        assert_eq!(tag("", Twin::Pid(4_120)), "pid 4120");
        let since = tag("app", Twin::Since(1_800_000_000));
        assert!(since.starts_with("app · since "), "{since}");
        assert_eq!(Tag(None).to_string(), "");
    }

    #[test]
    fn a_start_is_a_time_of_day_with_its_day_when_not_today() {
        let start = 1_800_000_000;
        let when = UNIX_EPOCH + Duration::from_secs(start);
        let local = jiff::Timestamp::try_from(when)
            .expect("a timestamp")
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .datetime();
        let time = format!("{:02}:{:02}", local.hour(), local.minute());
        let today = Since(start, when + Duration::from_secs(1)).to_string();
        assert_eq!(today, format!("since {time}"));
        let later = Since(start, when + Duration::from_hours(72)).to_string();
        // 2027-01-15 08:00 UTC: 14 or 15 January in any time zone.
        assert_eq!(later, format!("since {} Jan {time}", local.day()));
    }

    #[test]
    fn the_vram_note_says_others_are_left_out_only_when_they_were() {
        assert_eq!(
            vram_note([Some(YourClients), None].into_iter()),
            VRAM_NOTE_YOURS
        );
        assert_eq!(
            vram_note([Some(Library), Some(YourClients)].into_iter()),
            VRAM_NOTE_YOURS
        );
        // Run as root: every process's clients were read.
        assert_eq!(
            vram_note([Some(AllClients), Some(Library)].into_iter()),
            VRAM_NOTE
        );
        assert_eq!(vram_note([None].into_iter()), VRAM_NOTE);
        assert!(VRAM_NOTE_YOURS.contains("Other users"));
        assert!(!VRAM_NOTE.contains("Other users"));
    }
}
