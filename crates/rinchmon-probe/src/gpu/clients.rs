//! How busy a GPU is, from the engine time of its DRM clients: each open
//! DRM file reports, in its `/proc/<pid>/fdinfo/<fd>`, the time its work
//! ran on each engine (`Documentation/gpu/drm-usage-stats.rst`). This is
//! how a driver that writes no busy share of its own (i915, xe, and the
//! drivers of ARM GPUs: panfrost, msm, v3d, etc.) can still say how busy
//! it is, with no privilege.
//!
//! It covers only the clients this user may see: a process's `fdinfo` can
//! be read by its owner (and root). Work by other users' processes (a
//! display server run as root, another user's session) is not counted, so
//! the figure is a lower bound, and is reported as
//! [`BusySource::Clients`](super::BusySource::Clients).
//!
//! The keys read, as the document names them:
//!
//! - `drm-client-id`: one number per open DRM file. Several descriptors (a
//!   `dup`, a child after `fork`) can share one; each is counted once.
//! - `drm-engine-<class>: <ns> ns`: busy time on the engines of `class`
//!   (i915: `render`, `copy`, `video`, `video-enhance`).
//! - `drm-cycles-<class>` and `drm-total-cycles-<class>`: busy cycles, out
//!   of the GPU's cycles in the same time (xe: `rcs`, `bcs`, `vcs`, `vecs`,
//!   `ccs`). Cycles are used only with their total: a driver may write
//!   busy cycles alone, beside the time (msm, panfrost), and those cannot
//!   be set against wall time, so the time is used then.
//! - `drm-engine-capacity-<class>`: how many engines of the class there
//!   are, 1 when it is not written.
//!
//! A card's busy share is its busiest class's: the sum over its clients of
//! each one's share of the time since the last sample, divided by the
//! class's engines. No table of class names is kept: every class counts.
//!
//! Finding which descriptors are DRM files means reading every link in
//! every process's `fd/`, so that is done every [`SCAN_EVERY`], and a new
//! client is counted from the scan after it starts; each sample between
//! reads only the `fdinfo` of the clients already found.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::process::listing::Lister;
use crate::source::Source;

/// How often every process's descriptors are looked through for DRM files.
pub(crate) const SCAN_EVERY: Duration = Duration::from_secs(10);

/// What one client's `fdinfo` says of one class of engines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Engine {
    /// The class, as the driver names it (`render`, `rcs`).
    pub(crate) class: String,
    /// The engines of the class.
    pub(crate) capacity: u32,
    /// Busy time in nanoseconds (`drm-engine-`).
    pub(crate) time: Option<u64>,
    /// Busy cycles (`drm-cycles-`).
    pub(crate) cycles: Option<u64>,
    /// The GPU's cycles in the same time (`drm-total-cycles-`).
    pub(crate) total: Option<u64>,
    /// Whether the last read wrote its busy time or cycles.
    seen: bool,
}

/// What one client's `fdinfo` says: its id and its engines. Kept between
/// reads, so a steady read allocates nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// `drm-client-id`, when written.
    pub(crate) client_id: Option<u64>,
    pub(crate) engines: Vec<Engine>,
}

impl Usage {
    /// The engine of `class`, added if it is new.
    fn engine(&mut self, class: &str) -> &mut Engine {
        let at = if let Some(at) = self.engines.iter().position(|e| e.class == class) {
            at
        } else {
            self.engines.push(Engine {
                class: class.to_owned(),
                capacity: 1,
                time: None,
                cycles: None,
                total: None,
                seen: false,
            });
            self.engines.len() - 1
        };
        &mut self.engines[at]
    }
}

/// The number a `fdinfo` value starts with (`12345 ns`, `\t4`).
fn number(value: &str) -> Option<u64> {
    value.split_whitespace().next()?.parse().ok()
}

/// A usage key of `fdinfo`, and the class it names.
enum Key<'a> {
    ClientId,
    Capacity(&'a str),
    TotalCycles(&'a str),
    /// `drm-engine-<class>`, in nanoseconds.
    Time(&'a str),
    /// `drm-cycles-<class>`.
    Cycles(&'a str),
}

impl<'a> Key<'a> {
    fn parse(key: &'a str) -> Option<Self> {
        if key == "drm-client-id" {
            return Some(Self::ClientId);
        }
        // The capacity key is tried before `drm-engine-`, which it starts
        // with.
        if let Some(class) = key.strip_prefix("drm-engine-capacity-") {
            return Some(Self::Capacity(class));
        }
        if let Some(class) = key.strip_prefix("drm-total-cycles-") {
            return Some(Self::TotalCycles(class));
        }
        if let Some(class) = key.strip_prefix("drm-cycles-") {
            return Some(Self::Cycles(class));
        }
        key.strip_prefix("drm-engine-").map(Self::Time)
    }
}

/// Reads a client's `fdinfo` text into `usage`, replacing what it held:
/// classes no longer written are dropped. Lines that are not usage keys,
/// or whose value is not a number, are skipped: a driver may write keys of
/// its own.
pub(crate) fn parse_fdinfo(text: &str, usage: &mut Usage) {
    usage.client_id = None;
    for engine in &mut usage.engines {
        engine.seen = false;
        engine.capacity = 1;
        engine.time = None;
        engine.cycles = None;
        engine.total = None;
    }
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (Some(key), Some(value)) = (Key::parse(key), number(value)) else {
            continue;
        };
        match key {
            Key::ClientId => usage.client_id = Some(value),
            Key::Capacity(class) => {
                if let Ok(capacity) = u32::try_from(value) {
                    usage.engine(class).capacity = capacity.max(1);
                }
            }
            Key::TotalCycles(class) => usage.engine(class).total = Some(value),
            Key::Time(class) => {
                let engine = usage.engine(class);
                engine.time = Some(value);
                engine.seen = true;
            }
            Key::Cycles(class) => {
                let engine = usage.engine(class);
                engine.cycles = Some(value);
                engine.seen = true;
            }
        }
    }
    usage.engines.retain(|engine| engine.seen);
}

/// The share of one class's engines a client kept busy between two reads:
/// `before` at `then` and `now` at `at`. Busy cycles over the GPU's cycles
/// when both reads have both, as `drm-usage-stats.rst` says; otherwise busy
/// time over wall time. `None` when there is no share to take: neither is
/// in both reads, a counter went back, or no time passed.
fn share(before: &Engine, then: Instant, now: &Engine, at: Instant) -> Option<f64> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a share needs no exact integers"
    )]
    let ratio = |busy: u64, of: u64| busy as f64 / of as f64;
    if let (Some(c0), Some(t0), Some(c1), Some(t1)) =
        (before.cycles, before.total, now.cycles, now.total)
    {
        let total = t1.checked_sub(t0).filter(|total| *total > 0)?;
        return Some(ratio(c1.checked_sub(c0)?, total));
    }
    let busy = now.time?.checked_sub(before.time?)?;
    let nanos = u64::try_from(at.checked_duration_since(then)?.as_nanos()).ok()?;
    (nanos > 0).then(|| ratio(busy, nanos))
}

/// One open DRM file, and its last two reads.
#[derive(Debug)]
struct Client {
    pid: u32,
    fd: u32,
    /// Which card, by its place in the reader's list.
    card: usize,
    fdinfo: PathBuf,
    /// The last two reads, and when each was taken: the one at `latest`
    /// is the last. A new read replaces the older, so reads allocate
    /// nothing once its classes are known.
    reads: [(Option<Instant>, Usage); 2],
    latest: usize,
    /// Whether the last scan found it.
    found: bool,
}

impl Client {
    /// Forgets both reads: the next has nothing to be taken against.
    fn forget(&mut self) {
        for read in &mut self.reads {
            read.0 = None;
        }
    }

    /// Reads `text`, its `fdinfo` at `at`, in place of the older read.
    /// When there is no read before it, the other place is given the same
    /// classes, so that neither allocates once the client is known.
    fn read(&mut self, at: Instant, text: &str) {
        self.latest = 1 - self.latest;
        let [first, second] = &mut self.reads;
        let (read, other) = if self.latest == 0 {
            (first, second)
        } else {
            (second, first)
        };
        read.0 = Some(at);
        parse_fdinfo(text, &mut read.1);
        if other.0.is_none() {
            other.1.clone_from(&read.1);
        }
    }

    /// The last read, and the one before it with when each was taken, once
    /// there are two.
    fn last_two(&self) -> (&Usage, Option<(Instant, &Usage, Instant)>) {
        let (at, now) = &self.reads[self.latest];
        let (then, before) = &self.reads[1 - self.latest];
        let pair = match (then, at) {
            (Some(then), Some(at)) => Some((*then, before, *at)),
            _ => None,
        };
        (now, pair)
    }
}

/// One class's share on one card in a sample, summed over its clients.
#[derive(Debug, Clone)]
struct ClassShare {
    class: String,
    capacity: u32,
    share: f64,
}

/// The DRM clients of every card, and the cards' busy shares from them.
#[derive(Debug)]
pub(crate) struct Clients {
    proc_dir: PathBuf,
    lister: Lister,
    pids: Vec<u32>,
    fds: Vec<u32>,
    path: String,
    buf: String,
    files: Vec<Client>,
    next_scan: Option<Instant>,
    /// The clients counted in this sample, by card and id.
    counted: Vec<(usize, u64)>,
    /// Each card's class shares in this sample.
    shares: Vec<Vec<ClassShare>>,
    /// Each card's state.
    cards: Vec<Card>,
}

/// What is known of one card's clients.
#[derive(Debug, Clone, Copy, Default)]
struct Card {
    /// Whether its driver writes engine usage: `Some(true)` once a client
    /// has written some, `Some(false)` once a client has been read with
    /// none while none ever has. A driver that keeps usage writes it for
    /// every client, so the first read decides; a silent card's clients
    /// are not looked for or read again until the cards are found again.
    writes: Option<bool>,
    /// Whether a share was taken in this sample: one of its clients had
    /// two reads to take it between.
    paired: bool,
}

impl Clients {
    pub(crate) fn new(source: &Source) -> Self {
        Self {
            proc_dir: source.proc_path(""),
            lister: Lister::new(),
            pids: Vec::new(),
            fds: Vec::new(),
            path: String::new(),
            buf: String::new(),
            files: Vec::new(),
            next_scan: None,
            counted: Vec::new(),
            shares: Vec::new(),
            cards: Vec::new(),
        }
    }

    /// Forgets every client and card: the cards were found again.
    pub(crate) fn reset(&mut self, cards: usize) {
        self.files.clear();
        self.next_scan = None;
        self.shares.clear();
        self.shares.resize(cards, Vec::new());
        self.cards.clear();
        self.cards.resize(cards, Card::default());
    }

    /// Reads the clients of the cards `wanted` says to, `at`, looking
    /// through every process's descriptors first when a scan is due.
    /// `card_of` names the card of a DRM device node (`renderD128`,
    /// `card0`). A card that is not wanted (asleep, or reporting its own
    /// busy share) has its clients left alone: reading them can wake it.
    /// So has a card whose driver writes no usage.
    pub(crate) fn sample(
        &mut self,
        at: Instant,
        wanted: &[bool],
        card_of: impl Fn(&str) -> Option<usize>,
    ) {
        let cards = &self.cards;
        let reads = |card: usize| {
            wanted.get(card).copied().unwrap_or(false)
                && cards.get(card).is_some_and(|c| c.writes != Some(false))
        };
        if !(0..wanted.len()).any(reads) {
            // No card's clients are to be read: none are looked for.
            for client in &mut self.files {
                client.forget();
            }
            return;
        }
        if self.next_scan.is_none_or(|due| at >= due) {
            self.scan(&card_of);
            self.next_scan = Some(at + SCAN_EVERY);
        }
        self.counted.clear();
        for (shares, card) in self.shares.iter_mut().zip(&mut self.cards) {
            card.paired = false;
            for class in shares.iter_mut() {
                class.share = 0.0;
            }
        }
        let mut index = 0;
        while index < self.files.len() {
            let client = &mut self.files[index];
            let card = client.card;
            let read = wanted.get(card).copied().unwrap_or(false)
                && self.cards[card].writes != Some(false);
            if !read {
                client.forget();
                index += 1;
                continue;
            }
            if Source::read_raw(&client.fdinfo, &mut self.buf).is_err() {
                // The process ended, or closed the file.
                self.files.remove(index);
                continue;
            }
            client.read(at, &self.buf);
            let (now, pair) = client.last_two();
            let state = &mut self.cards[card];
            if !now.engines.is_empty() {
                state.writes = Some(true);
            } else if state.writes.is_none() {
                state.writes = Some(false);
            }
            add_classes(&mut self.shares[card], now);
            let id = now.client_id;
            let counted = id.is_some_and(|id| self.counted.contains(&(card, id)));
            // A descriptor reused for another client is a new client.
            if let (Some((then, before, at)), false) = (pair, counted)
                && before.client_id == id
            {
                add_shares(&mut self.shares[card], before, then, now, at);
                state.paired = true;
                // Counted once it gave a share: a twin descriptor with no
                // earlier read does not hide one that has one.
                if let Some(id) = id {
                    self.counted.push((card, id));
                }
            }
            index += 1;
        }
    }

    /// The busy share of card `card` from its clients' last two reads: its
    /// busiest class's, from 0 to 1. `None` until its driver is known to
    /// write usage keys, since one that writes none says nothing of how
    /// busy it is, and in a sample with no two reads to take a share
    /// between (the first, or the first after it woke).
    pub(crate) fn busy(&self, card: usize) -> Option<f32> {
        let state = self.cards.get(card)?;
        if state.writes != Some(true) || !state.paired {
            return None;
        }
        let busiest = self.shares[card]
            .iter()
            .map(|class| class.share / f64::from(class.capacity))
            .fold(0.0, f64::max);
        #[expect(clippy::cast_possible_truncation, reason = "a share from 0 to 1")]
        let busy = busiest.clamp(0.0, 1.0) as f32;
        Some(busy)
    }

    /// Looks through every process's descriptors for DRM device nodes.
    /// Processes and descriptors that cannot be read (another user's, or
    /// gone) are skipped.
    fn scan(&mut self, card_of: &impl Fn(&str) -> Option<usize>) {
        for client in &mut self.files {
            client.found = false;
        }
        if self.lister.numbers(&self.proc_dir, &mut self.pids).is_err() {
            self.files.clear();
            return;
        }
        for &pid in &self.pids {
            self.path.clear();
            let _ = write!(self.path, "{}/{pid}/fd", self.proc_dir.display());
            if self
                .lister
                .numbers(Path::new(&self.path), &mut self.fds)
                .is_err()
            {
                continue;
            }
            for &fd in &self.fds {
                self.path.clear();
                let _ = write!(self.path, "{}/{pid}/fd/{fd}", self.proc_dir.display());
                let Ok(target) = self.lister.read_link(Path::new(&self.path)) else {
                    continue;
                };
                let Some(node) = target
                    .strip_prefix(b"/dev/dri/")
                    .and_then(|node| std::str::from_utf8(node).ok())
                else {
                    continue;
                };
                let Some(card) = card_of(node) else {
                    continue;
                };
                match self.files.iter_mut().find(|c| c.pid == pid && c.fd == fd) {
                    Some(client) if client.card == card => client.found = true,
                    Some(client) => {
                        client.card = card;
                        client.forget();
                        client.found = true;
                    }
                    None => self.files.push(Client {
                        pid,
                        fd,
                        card,
                        fdinfo: self.proc_dir.join(format!("{pid}/fdinfo/{fd}")),
                        reads: Default::default(),
                        latest: 0,
                        found: true,
                    }),
                }
            }
        }
        self.files.retain(|client| client.found);
    }
}

/// Gives a card's shares a place for each class of a client, so that the
/// client's first read makes them and a steady sample allocates nothing.
fn add_classes(into: &mut Vec<ClassShare>, usage: &Usage) {
    for engine in &usage.engines {
        if !into.iter().any(|c| c.class == engine.class) {
            into.push(ClassShare {
                class: engine.class.clone(),
                capacity: engine.capacity,
                share: 0.0,
            });
        }
    }
}

/// Adds one client's shares between two reads to its card's, whose
/// classes [`add_classes`] has made.
fn add_shares(into: &mut [ClassShare], before: &Usage, then: Instant, now: &Usage, at: Instant) {
    for engine in &now.engines {
        let Some(earlier) = before.engines.iter().find(|e| e.class == engine.class) else {
            continue;
        };
        let Some(share) = share(earlier, then, engine, at) else {
            continue;
        };
        if let Some(class) = into.iter_mut().find(|c| c.class == engine.class) {
            class.share += share;
            class.capacity = engine.capacity;
        }
    }
}

#[cfg(test)]
#[path = "clients_tests.rs"]
mod tests;
