//! Who is whose child: every process as `/proc` shows it at one moment,
//! and the walks over that list a process tree's action needs. The walks
//! are pure functions of the list, so they are tested on lists made by
//! hand.
//!
//! A process is its pid and start time. A child is known by its parent's
//! pid (`ppid` in its `stat`) and by having started no earlier than its
//! parent: a process that reuses a pid starts later than every process
//! that names the earlier holder as parent, so a process listed under a
//! pid whose holder started after it is not that holder's child.

use std::io;

use crate::process::listing::Lister;
use crate::process::{ProcessState, parse_stat};
use crate::source::Source;

/// A process as one listing of `/proc` saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Seen {
    /// Its pid.
    pub(super) pid: u32,
    /// Its parent's pid.
    pub(super) ppid: u32,
    /// When it started, in clock ticks after boot.
    pub(super) start: u64,
    /// What it was doing.
    pub(super) state: ProcessState,
}

impl Seen {
    /// Its pid and start time.
    pub(super) fn id(&self) -> (u32, u64) {
        (self.pid, self.start)
    }

    /// Whether it is a child of `parent` (its pid and start time).
    pub(super) fn is_child_of(&self, parent: (u32, u64)) -> bool {
        self.ppid == parent.0 && self.start >= parent.1 && self.pid != parent.0
    }
}

/// Lists every process under `source`'s `/proc` into `into`, by pid,
/// through `lister`, its pids in `pids` and each `stat` read into `buf`. A
/// process that ends while it is listed is left out.
///
/// # Errors
///
/// The system's error when `/proc` cannot be listed.
pub(super) fn scan(
    source: &Source,
    lister: &mut Lister,
    pids: &mut Vec<u32>,
    buf: &mut String,
    into: &mut Vec<Seen>,
) -> io::Result<()> {
    lister.numbers(&source.proc_path(""), pids)?;
    into.clear();
    for &pid in pids.iter() {
        let path = source.proc_path(format!("{pid}/stat"));
        if Source::read_raw(&path, buf).is_err() {
            continue;
        }
        // A `stat` the kernel wrote is well formed; one that is not is a
        // process this listing cannot speak for, and is left out.
        if let Ok((stat, _)) = parse_stat(buf) {
            into.push(Seen {
                pid,
                ppid: stat.ppid,
                start: stat.start_ticks,
                state: stat.state,
            });
        }
    }
    into.sort_unstable_by_key(|seen| seen.pid);
    Ok(())
}

/// The process listed in `seen` (sorted by pid) as `id`, if it is still
/// that process.
pub(super) fn find(seen: &[Seen], id: (u32, u64)) -> Option<&Seen> {
    seen.binary_search_by_key(&id.0, |seen| seen.pid)
        .ok()
        .map(|at| &seen[at])
        .filter(|seen| seen.start == id.1)
}

/// Appends to `out` every process under `root` in `seen`, parents before
/// their children, each once; `root` itself is not appended.
pub(super) fn descendants(seen: &[Seen], root: (u32, u64), out: &mut Vec<(u32, u64)>) {
    let mut by_parent: Vec<&Seen> = seen.iter().collect();
    by_parent.sort_unstable_by_key(|seen| seen.ppid);
    let from = out.len();
    let mut next = from;
    let mut parent = Some(root);
    while let Some(at) = parent {
        let first = by_parent.partition_point(|seen| seen.ppid < at.0);
        for child in by_parent[first..]
            .iter()
            .take_while(|seen| seen.ppid == at.0)
            .filter(|seen| seen.is_child_of(at))
        {
            // A pid is a process once in a listing, so a walk down from
            // one root meets each process once; the check keeps a listing
            // that is not a tree (a hand-made one) from looping.
            if child.id() != root && !out[from..].contains(&child.id()) {
                out.push(child.id());
            }
        }
        parent = out.get(next).copied();
        next += 1;
    }
}

/// The processes above `pid` in `seen`, its parent first, as far as the
/// listing goes: the processes whose ending could take `pid` down with
/// them, such as the terminal it runs in.
pub(super) fn ancestors(seen: &[Seen], pid: u32) -> Vec<(u32, u64)> {
    let mut chain = Vec::new();
    let Ok(at) = seen.binary_search_by_key(&pid, |seen| seen.pid) else {
        return chain;
    };
    let mut child = seen[at];
    while let Ok(at) = seen.binary_search_by_key(&child.ppid, |seen| seen.pid) {
        let parent = seen[at];
        // A pid reused since the child's parent ended, or a listing that
        // loops: the chain stops.
        if !child.is_child_of(parent.id()) || parent.pid == pid || chain.contains(&parent.id()) {
            break;
        }
        chain.push(parent.id());
        child = parent;
    }
    chain
}

/// Appends to `out` the processes of `seen` that are children of one of
/// `parents` and were not listed in `before` (pids and start times, sorted),
/// and are not in `out` already: the children `parents` made since. A
/// parent counts only while `seen` still lists it: a child of a later
/// process that took an ended parent's pid is not its child.
pub(super) fn new_children(
    seen: &[Seen],
    parents: &[(u32, u64)],
    before: &[(u32, u64)],
    out: &mut Vec<(u32, u64)>,
) {
    for child in seen {
        let new = before.binary_search(&child.id()).is_err();
        if new
            && parents
                .iter()
                .any(|&parent| child.is_child_of(parent) && find(seen, parent).is_some())
            && !out.contains(&child.id())
        {
            out.push(child.id());
        }
    }
}

/// Orders `processes` (pids and start times) so that each comes before
/// every one of its ancestors among them, deepest first: the order in
/// which ending them takes no process from under a child of it that has
/// not yet been signalled. Depth is how many of `processes` are above a
/// process in `seen` (sorted by pid); one `seen` does not list counts as
/// having none above it. Processes at the same depth keep their order.
pub(super) fn children_first<T>(seen: &[Seen], processes: &mut [T], id: impl Fn(&T) -> (u32, u64)) {
    let mut ids: Vec<(u32, u64)> = processes.iter().map(&id).collect();
    ids.sort_unstable();
    processes.sort_by_cached_key(|process| {
        let process = id(process);
        let depth = if find(seen, process).is_some() {
            ancestors(seen, process.0)
                .iter()
                .filter(|above| ids.binary_search(above).is_ok())
                .count()
        } else {
            0
        };
        std::cmp::Reverse(depth)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(pid: u32, parent: u32, start: u64) -> Seen {
        Seen {
            pid,
            ppid: parent,
            start,
            state: ProcessState::Sleeping,
        }
    }

    /// 1 ── 10 ── 11 ── 13
    ///       └── 12
    ///  └── 20 (rinchmon's terminal) ── 21 (shell) ── 22 (rinchmon)
    /// and 30, listed under 10 but older than it: 10's pid was reused.
    fn listing() -> Vec<Seen> {
        let mut list = vec![
            seen(1, 0, 1),
            seen(10, 1, 100),
            seen(11, 10, 110),
            seen(12, 10, 120),
            seen(13, 11, 130),
            seen(20, 1, 200),
            seen(21, 20, 210),
            seen(22, 21, 220),
            seen(30, 10, 50),
        ];
        list.sort_unstable_by_key(|seen| seen.pid);
        list
    }

    #[test]
    fn descendants_come_parents_first_and_skip_a_reused_parent() {
        let list = listing();
        let mut out = Vec::new();
        descendants(&list, (10, 100), &mut out);
        assert_eq!(out, [(11, 110), (12, 120), (13, 130)]);
        let mut leaf = Vec::new();
        descendants(&list, (13, 130), &mut leaf);
        assert_eq!(leaf, []);
    }

    #[test]
    fn a_listing_that_loops_ends() {
        let list = vec![seen(1, 2, 5), seen(2, 1, 5)];
        let mut out = Vec::new();
        descendants(&list, (1, 5), &mut out);
        assert_eq!(out, [(2, 5)]);
        assert_eq!(ancestors(&list, 1), [(2, 5)]);
    }

    #[test]
    fn ancestors_go_up_to_the_first_process() {
        let list = listing();
        assert_eq!(ancestors(&list, 22), [(21, 210), (20, 200), (1, 1)]);
        assert_eq!(ancestors(&list, 1), []);
        assert_eq!(ancestors(&list, 99), []);
        // 30's parent pid names a process younger than it.
        assert_eq!(ancestors(&list, 30), []);
    }

    #[test]
    fn children_come_before_their_ancestors() {
        let list = listing();
        // Parents first, as a plan lists them, and in no order, as an
        // app's group may.
        for mut order in [
            vec![(10, 100), (11, 110), (12, 120), (13, 130)],
            vec![(11, 110), (10, 100), (13, 130), (12, 120)],
        ] {
            children_first(&list, &mut order, |&process| process);
            let at = |process| order.iter().position(|&one| one == process).unwrap();
            assert!(at((13, 130)) < at((11, 110)));
            assert!(at((11, 110)) < at((10, 100)));
            assert!(at((12, 120)) < at((10, 100)));
        }
        // Only the processes being ordered count: 22's ancestors 20 and
        // 21 are not among them, so 22 stays where it was. A process the
        // listing has lost counts as having none above it.
        let mut order = vec![(22, 220), (10, 100), (99, 1), (11, 110)];
        children_first(&list, &mut order, |&process| process);
        assert_eq!(order, [(11, 110), (22, 220), (10, 100), (99, 1)]);
    }

    #[test]
    fn find_wants_the_same_start() {
        let list = listing();
        assert_eq!(find(&list, (11, 110)).map(Seen::id), Some((11, 110)));
        assert_eq!(find(&list, (11, 109)), None);
        assert_eq!(find(&list, (14, 110)), None);
    }

    #[test]
    fn new_children_are_those_not_listed_before() {
        let before: Vec<(u32, u64)> = listing().iter().map(Seen::id).collect();
        let mut now = listing();
        // 11 made 40; 20 (not a parent asked about) made 41; 12 ended,
        // a later process took its pid, and made 43.
        now.push(seen(40, 11, 400));
        now.push(seen(41, 20, 410));
        now.retain(|seen| seen.pid != 12);
        now.push(seen(12, 1, 500));
        now.push(seen(43, 12, 510));
        now.sort_unstable_by_key(|seen| seen.pid);
        let mut out = Vec::new();
        new_children(&now, &[(11, 110), (12, 120)], &before, &mut out);
        // 43 is the child of the new 12, not of the 12 asked about.
        assert_eq!(out, [(40, 400)]);
        new_children(&now, &[(11, 110)], &before, &mut out);
        assert_eq!(out, [(40, 400)]);
    }

    #[test]
    fn this_systems_listing_holds_this_process() {
        let mut into = Vec::new();
        scan(
            &Source::live(),
            &mut Lister::new(),
            &mut Vec::new(),
            &mut String::new(),
            &mut into,
        )
        .expect("/proc lists");
        assert!(into.windows(2).all(|pair| pair[0].pid < pair[1].pid));
        assert!(into.iter().any(|seen| seen.pid == std::process::id()));
    }
}
