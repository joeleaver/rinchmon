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
//! The keys read are described in `gpu/fdinfo.rs`. The same reads give
//! each client's memory, for how much VRAM each process holds
//! (`gpu/vram.rs`).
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
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::fdinfo::{Usage, parse_fdinfo, share};
use super::vram::{ProcessVram, VramNames};
use crate::process::listing::Lister;
use crate::source::Source;

/// How often every process's descriptors are looked through for DRM files.
pub(crate) const SCAN_EVERY: Duration = Duration::from_secs(10);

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
    /// Whether the last scan met a process whose descriptors it could
    /// not list or follow (another user's, without the privilege to read
    /// them), as against one that had ended.
    unreadable: bool,
    /// Whether the last scan followed the descriptors of a process owned
    /// by a user other than [`uid`](Self::uid).
    read_others: bool,
    /// The effective user rinchmon runs as.
    uid: u32,
    next_scan: Option<Instant>,
    /// The clients counted in this sample, by card and id.
    counted: Vec<(usize, u64)>,
    /// The clients counted in the last list of VRAM, by card and id, with
    /// the place of their entry in the list.
    counted_vram: Vec<(usize, u64, usize)>,
    /// Each card's class shares in this sample.
    shares: Vec<Vec<ClassShare>>,
    /// Each card's state.
    cards: Vec<Card>,
}

/// What a sample does with one card's clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Want {
    /// Leave them alone and forget their reads: the card is asleep, or
    /// gives its own busy share.
    Skip,
    /// Leave them alone and keep their last reads: a read is not due yet
    /// (reading them takes the card's runtime-PM reference, see
    /// `gpu/pace.rs`). The next read's share spans the time since.
    Hold,
    /// Read them.
    Read,
}

/// How long a card whose clients wrote no usage at a scan is left before
/// its clients are looked for and read again. A driver that writes none
/// (nouveau) costs a scan only this often; one whose clients start to
/// write some (panthor once profiling is switched on, a card's first
/// client) is found within it.
pub(crate) const SILENT_FOR: Duration = Duration::from_secs(60);

/// What is known of one card's clients.
#[derive(Debug, Clone, Copy, Default)]
struct Card {
    /// Whether one of its clients has ever written engine usage, which
    /// says its driver writes it.
    writes: bool,
    /// What its clients have ever written of their memory.
    memory: Memory,
    /// Until when its clients are left alone, when none wrote usage at
    /// the last scan and none ever has.
    silent_until: Option<Instant>,
    /// Whether a share was taken in its last sample read: one of its
    /// clients had two reads to take it between.
    paired: bool,
    /// What this sample does with its clients.
    now: Now,
}

/// What a card's clients have ever written of their memory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Memory {
    /// Nothing.
    #[default]
    Unwritten,
    /// Some region's, none its driver's [`VramNames`] count as VRAM.
    Written,
    /// A region's its driver's [`VramNames`] count as VRAM.
    Vram,
}

/// What a sample does with one card's clients.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Now {
    /// Leaves them alone.
    #[default]
    Unread,
    /// Reads them; none has been read yet.
    Reading,
    /// Reads them; one has been read, and none has written usage yet.
    Read,
    /// Reads them; one has written usage.
    Wrote,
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
            unreadable: false,
            read_others: false,
            uid: rustix::process::geteuid().as_raw(),
            next_scan: None,
            counted: Vec::new(),
            counted_vram: Vec::new(),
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

    /// Reads the clients of the cards whose `wants` say to, `at`, looking
    /// through every process's descriptors first when a scan is due.
    /// `card_of` names the card of a DRM device node (`renderD128`,
    /// `card0`). A card that is not read has its clients left alone:
    /// reading them can wake it, or keep it awake. So has a card whose
    /// clients wrote no usage at the last scan, for [`SILENT_FOR`].
    pub(crate) fn sample(
        &mut self,
        at: Instant,
        wants: &[Want],
        card_of: impl Fn(&str) -> Option<usize>,
    ) {
        let mut any = false;
        for (index, card) in self.cards.iter_mut().enumerate() {
            let want = wants.get(index).copied().unwrap_or(Want::Skip);
            let silent = card.silent_until.is_some_and(|until| at < until);
            card.now = if want == Want::Read && !silent {
                Now::Reading
            } else {
                Now::Unread
            };
            any |= card.now != Now::Unread;
        }
        if !any {
            // No card's clients are read: none are looked for.
            for client in &mut self.files {
                if wants.get(client.card).copied().unwrap_or(Want::Skip) == Want::Skip {
                    client.forget();
                }
            }
            return;
        }
        let scanned = self.next_scan.is_none_or(|due| at >= due);
        if scanned {
            self.scan(&card_of);
            self.next_scan = Some(at + SCAN_EVERY);
        }
        self.counted.clear();
        for (shares, card) in self.shares.iter_mut().zip(&mut self.cards) {
            if card.now != Now::Unread {
                card.paired = false;
                for class in shares.iter_mut() {
                    class.share = 0.0;
                }
            }
        }
        let mut index = 0;
        while index < self.files.len() {
            let client = &mut self.files[index];
            let card = client.card;
            if self.cards[card].now == Now::Unread {
                if wants.get(card).copied().unwrap_or(Want::Skip) == Want::Skip {
                    client.forget();
                }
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
                state.now = Now::Wrote;
            } else if state.now == Now::Reading {
                state.now = Now::Read;
            }
            if state.memory == Memory::Unwritten && !now.regions.is_empty() {
                state.memory = Memory::Written;
            }
            add_classes(&mut self.shares[card], now);
            let id = now.client_id;
            let counted = id.is_some_and(|id| self.counted.contains(&(card, id)));
            // A descriptor reused for another client is a new client.
            if let (Some((then, before, at)), false) = (pair, counted)
                && before.client_id == id
                && add_shares(&mut self.shares[card], before, then, now, at)
            {
                state.paired = true;
                // Counted once it gave a share: a twin descriptor with no
                // earlier read does not hide one that has one.
                if let Some(id) = id {
                    self.counted.push((card, id));
                }
            }
            index += 1;
        }
        for card in &mut self.cards {
            if card.now == Now::Unread {
                continue;
            }
            card.writes |= card.now == Now::Wrote;
            // Silent only from a whole scan's reads: some clients of a
            // driver that writes usage may write none (amdgpu leaves out
            // engines a client never used).
            let writes = card.writes || card.memory != Memory::Unwritten;
            card.silent_until = (scanned && !writes).then(|| at + SILENT_FOR);
        }
    }

    /// Whether a client of card `card` was read in the last sample: its
    /// clients were wanted, not silent, and one had a file that could be
    /// read. Only such a read can have taken the card's runtime-PM
    /// reference.
    pub(crate) fn read(&self, card: usize) -> bool {
        self.cards
            .get(card)
            .is_some_and(|card| matches!(card.now, Now::Read | Now::Wrote))
    }

    /// The busy share of card `card` from its clients' last two reads: its
    /// busiest class's, from 0 to 1. `None` until its driver is known to
    /// write usage keys, since one that writes none says nothing of how
    /// busy it is, and when its last sample read had no two reads to take
    /// a share between (the first, or the first after it woke).
    pub(crate) fn busy(&self, card: usize) -> Option<f32> {
        let state = self.cards.get(card)?;
        if !state.writes || !state.paired {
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

    /// Adds to `into` the VRAM each client holds, from its last read, on
    /// the cards whose driver has [`VramNames`] (`names` gives them by
    /// card). A client is counted once, with the process of lowest pid
    /// holding it; a process with several clients on a card has an entry
    /// for each, for [`merge`](super::vram::merge) to add up. The clients
    /// of a card whose reads were forgotten (it sleeps, or is not read)
    /// add nothing; those held between reads add their last.
    pub(crate) fn vram(
        &mut self,
        names: impl Fn(usize) -> Option<VramNames>,
        into: &mut Vec<ProcessVram>,
    ) {
        self.counted_vram.clear();
        for client in &self.files {
            let (at, usage) = &client.reads[client.latest];
            if at.is_none() {
                continue;
            }
            let Some(holding) = names(client.card).and_then(|names| names.sum(&usage.regions))
            else {
                continue;
            };
            if let Some(id) = usage.client_id {
                let counted = self
                    .counted_vram
                    .iter()
                    .find(|(card, counted, _)| (*card, *counted) == (client.card, id));
                if let Some(&(_, _, at)) = counted {
                    let entry = &mut into[at];
                    entry.pid = entry.pid.min(client.pid);
                    continue;
                }
                self.counted_vram.push((client.card, id, into.len()));
            }
            self.cards[client.card].memory = Memory::Vram;
            into.push(ProcessVram::new(client.pid, client.card, holding));
        }
    }

    /// Whether a client of card `card` has ever written its VRAM.
    pub(crate) fn writes_vram(&self, card: usize) -> bool {
        self.cards
            .get(card)
            .is_some_and(|card| card.memory == Memory::Vram)
    }

    /// Whether the last scan read every process's descriptors, so the
    /// clients include other users': it followed those of a process owned
    /// by another user, and found none it could not list or follow.
    /// Otherwise the clients are only the processes this user can read.
    /// Not having met an error is not enough: with `/proc` mounted
    /// `hidepid=invisible`, other users' processes are not listed at all.
    pub(crate) fn reads_everyone(&self) -> bool {
        self.read_others && !self.unreadable
    }

    /// Takes the clients' readers to run as the user `uid`, as a machine
    /// captured by another user's files is read.
    #[cfg(test)]
    pub(crate) fn run_as(&mut self, uid: u32) {
        self.uid = uid;
    }

    /// Looks through every process's descriptors for DRM device nodes.
    /// Processes and descriptors that cannot be read (another user's, or
    /// gone) are skipped; one whose descriptors could not be listed for any
    /// reason but having ended, or followed for want of permission, marks
    /// the scan as not reading everyone. The owner of a process whose
    /// descriptors were followed is looked up until one is another user's.
    fn scan(&mut self, card_of: &impl Fn(&str) -> Option<usize>) {
        for client in &mut self.files {
            client.found = false;
        }
        self.unreadable = false;
        self.read_others = false;
        if self.lister.numbers(&self.proc_dir, &mut self.pids).is_err() {
            self.files.clear();
            return;
        }
        for &pid in &self.pids {
            self.path.clear();
            let _ = write!(self.path, "{}/{pid}/fd", self.proc_dir.display());
            if let Err(error) = self.lister.numbers(Path::new(&self.path), &mut self.fds) {
                self.unreadable |= error.kind() != io::ErrorKind::NotFound;
                continue;
            }
            let mut followed = false;
            for &fd in &self.fds {
                self.path.clear();
                let _ = write!(self.path, "{}/{pid}/fd/{fd}", self.proc_dir.display());
                let target = match self.lister.read_link(Path::new(&self.path)) {
                    Ok(target) => {
                        followed = true;
                        target
                    }
                    Err(error) => {
                        self.unreadable |= error.kind() == io::ErrorKind::PermissionDenied;
                        continue;
                    }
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
            if followed && !self.read_others {
                self.path.clear();
                let _ = write!(self.path, "{}/{pid}", self.proc_dir.display());
                self.read_others =
                    rustix::fs::stat(self.path.as_str()).is_ok_and(|stat| stat.st_uid != self.uid);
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
/// classes [`add_classes`] has made. Whether there was a share to add.
fn add_shares(
    into: &mut [ClassShare],
    before: &Usage,
    then: Instant,
    now: &Usage,
    at: Instant,
) -> bool {
    let mut added = false;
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
            added = true;
        }
    }
    added
}

#[cfg(test)]
#[path = "clients_tests.rs"]
mod tests;
