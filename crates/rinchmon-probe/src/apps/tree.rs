//! The tree of processes inside each app: parent links, children, and
//! what each subtree uses.

use std::cmp::Reverse;

use crate::process::Process;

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
    /// Threads' worth waiting for a CPU: `None` when no process's waiting
    /// is known.
    pub waiting: Option<f32>,
    /// Threads' worth blocked on I/O: `None` when no process's is known.
    pub io: Option<f32>,
    /// Resident memory in bytes, as [`Process::ram`].
    pub ram: u64,
    /// Swapped-out memory in bytes, as [`Process::swap`].
    pub swap: u64,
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
            ram: process.ram(),
            swap: process.swap(),
        }
    }

    /// Adds `other` to these.
    pub fn add(&mut self, other: &Totals) {
        fn add_known(sum: &mut Option<f32>, other: Option<f32>) {
            if let Some(other) = other {
                *sum = Some(sum.unwrap_or(0.0) + other);
            }
        }
        self.processes += other.processes;
        self.threads += other.threads;
        self.using += other.using;
        add_known(&mut self.waiting, other.waiting);
        add_known(&mut self.io, other.io);
        self.ram += other.ram;
        self.swap += other.swap;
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
pub(super) fn link(processes: &[Process], nodes: &mut [Node], scratch: &mut Scratch) {
    for (index, process) in processes.iter().enumerate() {
        let ppid = process.stat().ppid;
        let parent = processes
            .binary_search_by_key(&ppid, Process::pid)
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
        let mut sum = Totals {
            processes: 1,
            using: 0.5,
            ram: 10,
            ..Totals::default()
        };
        sum.add(&Totals {
            processes: 2,
            threads: 3,
            using: 0.25,
            waiting: Some(0.125),
            io: None,
            ram: 5,
            swap: 7,
        });
        assert_eq!(
            sum,
            Totals {
                processes: 3,
                threads: 3,
                using: 0.75,
                waiting: Some(0.125),
                io: None,
                ram: 15,
                swap: 7,
            }
        );
    }
}
