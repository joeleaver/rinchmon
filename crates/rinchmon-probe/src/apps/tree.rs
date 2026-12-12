//! The tree of processes inside each app: parent links, children, and
//! what each subtree uses.

use std::cmp::Reverse;
use std::time::Instant;

use crate::process::Process;
use crate::room::make_room;

/// What a process, a subtree or an app uses, added up.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    /// How many processes.
    pub processes: u32,
    /// How many threads.
    pub threads: u32,
    /// Threads' worth of CPU running, as
    /// [`ProcessLoad::using`](crate::process::ProcessLoad::using); a
    /// process not yet measured counts nothing.
    pub using: f32,
    /// Threads' worth waiting for a CPU, summed over the processes whose
    /// waiting is known ([`Reads::waiting_of`](crate::process::Reads));
    /// `None` when no process's is. [`waits_unknown`](Self::waits_unknown)
    /// says how many were left out.
    pub waiting: Option<f32>,
    /// Threads' worth blocked on I/O, summed as
    /// [`waiting`](Self::waiting) is.
    pub io: Option<f32>,
    /// How many processes' waits are not known, and so not in
    /// [`waiting`](Self::waiting) or [`io`](Self::io): new ones, and those
    /// not asked for.
    pub waits_unknown: u32,
    /// How many of the [`waits_unknown`](Self::waits_unknown) processes
    /// started since the sample before: their waits take two samples to
    /// measure.
    pub waits_new: u32,
    /// Memory in bytes, as [`Process::ram`]: proportional (PSS), except
    /// for the [`resident_only`](Self::resident_only) processes.
    pub ram: u64,
    /// Swapped-out memory in bytes, as [`Process::swap`].
    pub swap: u64,
    /// How many processes' [`ram`](Self::ram) and [`swap`](Self::swap) are
    /// their resident figures (RSS), because their proportional ones have
    /// not been read: shared pages are counted in full in each of them.
    pub resident_only: u32,
    /// When the oldest of the proportional figures in
    /// [`ram`](Self::ram) was read; `None` when none is.
    pub memory_read: Option<Instant>,
}

impl Totals {
    /// What `process` alone uses.
    #[must_use]
    pub fn of(process: &Process) -> Self {
        let load = process.load();
        Self {
            processes: 1,
            threads: process.stat().threads,
            using: load.using.unwrap_or(0.0),
            waiting: load.waiting,
            io: load.io,
            waits_unknown: u32::from(load.waiting.is_none()),
            waits_new: u32::from(load.waiting.is_none() && process.is_new()),
            ram: process.ram(),
            swap: process.swap(),
            resident_only: u32::from(!process.proportional()),
            memory_read: process
                .memory()
                .filter(|(_, detail)| detail.is_ok())
                .map(|(at, _)| at),
        }
    }

    /// Adds `other` to these.
    pub fn add(&mut self, other: &Totals) {
        // The sum of what is known; unknown only when neither is.
        fn add_known(sum: &mut Option<f32>, other: Option<f32>) {
            *sum = match (*sum, other) {
                (Some(sum), Some(other)) => Some(sum + other),
                (sum, other) => sum.or(other),
            };
        }
        self.threads += other.threads;
        self.using += other.using;
        add_known(&mut self.waiting, other.waiting);
        add_known(&mut self.io, other.io);
        self.waits_unknown += other.waits_unknown;
        self.waits_new += other.waits_new;
        self.processes += other.processes;
        self.ram += other.ram;
        self.swap += other.swap;
        self.resident_only += other.resident_only;
        self.memory_read = match (self.memory_read, other.memory_read) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
}

/// A process's place in its app's tree. Indices are into the processes
/// the tree was built from, in their order.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Node {
    /// The index of its app.
    pub app: usize,
    /// Its parent, when the parent is in the same app; `None` for one of
    /// the app's roots.
    pub parent: Option<usize>,
    /// Its first child, in order of pid.
    pub first_child: Option<usize>,
    /// The next child of its parent (or the next root of its app), in
    /// order of pid.
    pub next_sibling: Option<usize>,
    /// What it and every process below it use.
    pub subtree: Totals,
}

/// A node's depth not yet known.
const UNKNOWN: u32 = u32::MAX;
/// A node on the chain being walked.
const WALKING: u32 = u32::MAX - 1;

/// What building a tree needs between samples.
#[derive(Debug, Default)]
pub(super) struct Scratch {
    depth: Vec<u32>,
    chain: Vec<usize>,
    order: Vec<usize>,
}

/// Links each node of `nodes` (one a process, with its app set) to its
/// parent in the same app and to its children, and adds up the subtrees.
/// Roots are left for the caller to chain, as their `next_sibling`.
pub(super) fn link(processes: &[Box<Process>], nodes: &mut [Node], scratch: &mut Scratch) {
    for (index, process) in processes.iter().enumerate() {
        let ppid = process.stat().ppid;
        let parent = processes
            .binary_search_by_key(&ppid, |process| process.pid())
            .ok()
            .filter(|&parent| parent != index && nodes[parent].app == nodes[index].app);
        let node = &mut nodes[index];
        *node = Node {
            app: node.app,
            parent,
            first_child: None,
            next_sibling: None,
            subtree: Totals::of(process),
        };
    }
    depths(nodes, scratch);
    for index in (0..nodes.len()).rev() {
        if let Some(parent) = nodes[index].parent {
            nodes[index].next_sibling = nodes[parent].first_child;
            nodes[parent].first_child = Some(index);
        }
    }
    let Scratch { depth, order, .. } = scratch;
    order.clear();
    make_room(order, nodes.len());
    order.extend(0..nodes.len());
    order.sort_unstable_by_key(|&index| Reverse(depth[index]));
    for &index in order.iter() {
        if let Some(parent) = nodes[index].parent {
            let subtree = nodes[index].subtree;
            nodes[parent].subtree.add(&subtree);
        }
    }
}

/// Finds every node's depth, cutting any loop of parent links: the pids
/// were read one process at a time, so a pid reused between two reads
/// could make one.
fn depths(nodes: &mut [Node], scratch: &mut Scratch) {
    let Scratch { depth, chain, .. } = scratch;
    depth.clear();
    make_room(depth, nodes.len());
    depth.resize(nodes.len(), UNKNOWN);
    for start in 0..nodes.len() {
        chain.clear();
        let mut at = start;
        let base = loop {
            if depth[at] != UNKNOWN && depth[at] != WALKING {
                break depth[at] + 1;
            }
            if depth[at] == WALKING {
                // A loop: the node that closes it becomes a root.
                let last = *chain.last().unwrap_or(&at);
                nodes[last].parent = None;
                chain.pop();
                depth[last] = 0;
                break 1;
            }
            depth[at] = WALKING;
            chain.push(at);
            let Some(parent) = nodes[at].parent else {
                chain.pop();
                depth[at] = 0;
                break 1;
            };
            at = parent;
        };
        for (step, &node) in chain.iter().rev().enumerate() {
            depth[node] = base + u32::try_from(step).unwrap_or(u32::MAX - 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(parents: &[Option<usize>]) -> Vec<Node> {
        parents
            .iter()
            .map(|&parent| Node {
                parent,
                subtree: Totals {
                    processes: 1,
                    ..Totals::default()
                },
                ..Node::default()
            })
            .collect()
    }

    #[test]
    fn depths_follow_parents() {
        let mut nodes = nodes(&[None, Some(0), Some(1), Some(0)]);
        let mut scratch = Scratch::default();
        depths(&mut nodes, &mut scratch);
        assert_eq!(scratch.depth, [0, 1, 2, 1]);
    }

    #[test]
    fn a_loop_is_cut() {
        let mut nodes = nodes(&[Some(2), Some(0), Some(1), Some(2)]);
        let mut scratch = Scratch::default();
        depths(&mut nodes, &mut scratch);
        assert_eq!(nodes.iter().filter(|node| node.parent.is_none()).count(), 1);
        assert!(scratch.depth.iter().all(|&depth| depth < 4));
        let root = nodes.iter().position(|node| node.parent.is_none()).unwrap();
        assert_eq!(scratch.depth[root], 0);
    }

    #[test]
    fn totals_add_what_is_known() {
        let measured = Totals {
            processes: 2,
            threads: 3,
            using: 0.25,
            waiting: Some(0.125),
            io: None,
            waits_unknown: 0,
            waits_new: 0,
            ram: 5,
            swap: 7,
            resident_only: 1,
            memory_read: None,
        };
        let mut sum = Totals::default();
        sum.add(&measured);
        assert_eq!(sum, measured, "an empty sum takes what is added");
        sum.add(&Totals::default());
        assert_eq!(sum, measured, "adding nothing changes nothing");
        sum.add(&measured);
        assert_eq!(sum.waiting, Some(0.25));
        assert_eq!((sum.processes, sum.ram, sum.resident_only), (4, 10, 2));

        // One process whose waiting was not read: the sum leaves it out,
        // and says so.
        let unread = Totals {
            processes: 1,
            using: 0.5,
            ram: 10,
            waits_unknown: 1,
            waits_new: 1,
            ..Totals::default()
        };
        sum.add(&unread);
        assert_eq!((sum.waiting, sum.waits_unknown), (Some(0.25), 1));
        assert_eq!(sum.waits_new, 1);
        assert_eq!(sum.using, 1.0);
        sum.add(&measured);
        assert_eq!((sum.waiting, sum.waits_unknown), (Some(0.375), 1));

        // Nothing known: unknown, not nothing.
        let mut sum = Totals::default();
        sum.add(&unread);
        assert_eq!((sum.waiting, sum.io, sum.waits_unknown), (None, None, 1));
    }
}
