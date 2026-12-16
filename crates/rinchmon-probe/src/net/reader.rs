//! The reader of every interface, sample after sample.

use std::path::PathBuf;

use crate::error::ProbeError;
use crate::identity::mark_shared;
use crate::place::DeviceTree;
use crate::source::Source;

use super::interface::NetPaths;
use super::{Interface, NetStat, parse_net_dev};

/// Reads `/proc/net/dev` again on each [`sample`](Self::sample), with each
/// interface's kind and state.
///
/// An interface's kind is looked up when it first appears, and again when
/// its index changes (it was made again under the same name); its index and
/// state are read on every sample. While the set of interfaces stays the same, a
/// sample reuses every buffer and allocates nothing.
#[derive(Debug)]
pub struct NetReader {
    path: PathBuf,
    class_dir: PathBuf,
    tree: DeviceTree,
    buf: String,
    stats: Vec<NetStat>,
    interfaces: Vec<Interface>,
    /// Each interface's attributes, in the same order as `interfaces`.
    paths: Vec<NetPaths>,
    /// How many times the list has changed: see [`generation`](Self::generation).
    generation: u64,
}

impl NetReader {
    /// A reader of `source`'s `proc/net/dev` and `sys/class/net`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            path: source.proc_path("net/dev"),
            class_dir: source.sys_path("class/net"),
            tree: DeviceTree::new(source.sys_path("devices")),
            buf: String::new(),
            stats: Vec::new(),
            interfaces: Vec::new(),
            paths: Vec::new(),
            generation: 0,
        }
    }

    /// How many times the list of interfaces has changed: one came or
    /// went, or one was made again under its name (a new index) and
    /// described again. While it stays the same, each interface is at the
    /// same place in the list and is the same one it was.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The interfaces, as the last [`sample`](Self::sample) left them.
    #[must_use]
    pub fn interfaces(&self) -> &[Interface] {
        &self.interfaces
    }

    /// Reads every interface now, in the order the kernel lists them.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when `/proc/net/dev` cannot be read, and
    /// [`ProbeError::Parse`] when it is not what the kernel writes. An
    /// interface whose index or state cannot be read or parsed has it
    /// [`Unavailable`](crate::Unavailable); the rest are read as usual.
    pub fn sample(&mut self) -> Result<&[Interface], ProbeError> {
        Source::read_into(&self.path, &mut self.buf)?;
        parse_net_dev(&self.buf, &mut self.stats).map_err(|source| ProbeError::Parse {
            path: self.path.clone(),
            source,
        })?;
        let unchanged = self.interfaces.len() == self.stats.len()
            && self
                .interfaces
                .iter()
                .zip(&self.stats)
                .all(|(interface, stat)| interface.stat.name == stat.name);
        let mut described = !unchanged;
        if unchanged {
            for (interface, stat) in self.interfaces.iter_mut().zip(&self.stats) {
                interface.stat.counters = stat.counters;
            }
        } else {
            self.rebuild();
        }
        for (interface, paths) in self.interfaces.iter_mut().zip(&self.paths) {
            described |= interface.sample(paths, &self.tree, &mut self.buf);
        }
        if described {
            self.generation += 1;
            mark_shared(&mut self.interfaces, |i| &i.identity, |i| &mut i.identity);
        }
        Ok(&self.interfaces)
    }

    /// Lines the interfaces up with those just parsed, keeping what is
    /// known of interfaces still present and describing new ones.
    fn rebuild(&mut self) {
        let mut known = std::mem::take(&mut self.interfaces);
        let mut known_paths = std::mem::take(&mut self.paths);
        for stat in &self.stats {
            if let Some(at) = known.iter().position(|i| i.stat.name == stat.name) {
                let mut interface = known.swap_remove(at);
                interface.stat.counters = stat.counters;
                self.interfaces.push(interface);
                self.paths.push(known_paths.swap_remove(at));
            } else {
                let dir = self.class_dir.join(&stat.name);
                self.interfaces.push(Interface::describe(
                    &dir,
                    stat.clone(),
                    &self.tree,
                    &mut self.buf,
                ));
                self.paths.push(NetPaths::new(dir));
            }
        }
    }
}
