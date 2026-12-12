//! A process's memory in detail: its proportional and unique figures, from
//! `smaps_rollup`, and its mappings, from `smaps`, grouped by what backs
//! them.
//!
//! Both make the kernel walk every mapping, which for a large browser takes
//! tens of milliseconds (`smaps` about a fifth longer than `smaps_rollup`),
//! so they are read only for the process whose detail is open, and paced
//! by what they cost ([`Watcher`](super::Watcher)).

use std::cmp::Reverse;

use super::text::{Span, Texts};
use crate::error::ParseError;
use crate::parse::{counter, kibibytes};

/// The most mapping groups a [`Mappings`] keeps: the largest, by their
/// proportional share. A process can map tens of thousands of files.
pub const MAPPING_GROUPS_KEPT: usize = 200;

/// What `/proc/<pid>/smaps_rollup` says of a process's memory, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rollup {
    /// Its proportional share of resident memory (`Pss`): each page
    /// divided among the processes that map it.
    pub pss: u64,
    /// The anonymous part of [`pss`](Self::pss) (`Pss_Anon`, from Linux
    /// 5.9: `None` before it).
    pub pss_anon: Option<u64>,
    /// The part of [`pss`](Self::pss) that maps files (`Pss_File`).
    pub pss_file: Option<u64>,
    /// The shared-memory part of [`pss`](Self::pss) (`Pss_Shmem`).
    pub pss_shmem: Option<u64>,
    /// Its unique set: the resident pages no other process maps
    /// (`Private_Clean` and `Private_Dirty`), which ending it would free.
    pub uss: u64,
    /// Its proportional share of the memory swapped out (`SwapPss`).
    pub swap_pss: u64,
}

/// Parses `/proc/<pid>/smaps_rollup`. A kernel thread's is empty.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a size it uses is malformed.
pub fn parse_rollup(text: &str) -> Result<Rollup, ParseError> {
    let mut rollup = Rollup::default();
    for (index, line) in text.lines().enumerate() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let size = || kibibytes(value, index + 1, key);
        match key {
            "Pss" => rollup.pss = size()?,
            "Pss_Anon" => rollup.pss_anon = Some(size()?),
            "Pss_File" => rollup.pss_file = Some(size()?),
            "Pss_Shmem" => rollup.pss_shmem = Some(size()?),
            "Private_Clean" | "Private_Dirty" => rollup.uss += size()?,
            "SwapPss" => rollup.swap_pss = size()?,
            _ => {}
        }
    }
    Ok(rollup)
}

/// What backs a group of mappings, from its name in `smaps`, as `proc(5)`
/// describes the pathname field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Backing {
    /// A file.
    File,
    /// Shared memory: a `memfd`, a file under `/dev/shm`, System V shared
    /// memory, or a named shared anonymous mapping (`[anon_shmem:…]`).
    Shared,
    /// Anonymous memory, unnamed or named by the process (`[anon:…]`).
    #[default]
    Anonymous,
    /// The heap (`[heap]`).
    Heap,
    /// A stack (`[stack]`, or a thread's on kernels before 4.5).
    Stack,
    /// The kernel's own pages: `[vdso]`, `[vvar]`, `[vsyscall]` and the like.
    Kernel,
}

impl Backing {
    /// What backs a mapping named `name`, the pathname field of `smaps`.
    #[must_use]
    pub fn of(name: &str) -> Self {
        if name.is_empty() || name.starts_with("[anon:") {
            Self::Anonymous
        } else if name.starts_with("[anon_shmem:")
            || name.starts_with("/memfd:")
            || name.starts_with("/dev/shm/")
            || name.starts_with("/SYSV")
            // A shared anonymous mapping (MAP_SHARED | MAP_ANONYMOUS) is
            // backed by an unlinked shmem file the kernel names so.
            || name == "/dev/zero (deleted)"
        {
            Self::Shared
        } else if name.starts_with('/') {
            Self::File
        } else if name == "[heap]" {
            Self::Heap
        } else if name.starts_with("[stack") {
            Self::Stack
        } else {
            Self::Kernel
        }
    }
}

/// The mappings of one name: one file, say, mapped in several parts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct MappingGroup {
    /// Their name, in the [`Mappings`]' text: a path, a name in brackets,
    /// or empty for unnamed anonymous memory.
    pub name: Span,
    /// What backs them.
    pub backing: Backing,
    /// How many mappings.
    pub count: u32,
    /// Their address space, in bytes, resident or not.
    pub size: u64,
    /// Their resident memory, shared pages counted in full.
    pub rss: u64,
    /// Their proportional share of resident memory.
    pub pss: u64,
    /// Their memory swapped out.
    pub swap: u64,
}

/// A process's mappings, grouped by name, the largest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mappings {
    /// The largest groups by proportional share, at most
    /// [`MAPPING_GROUPS_KEPT`].
    pub groups: Vec<MappingGroup>,
    /// How many groups there were, kept or not.
    pub group_count: usize,
    /// How many mappings there were.
    pub mapping_count: usize,
    /// The groups' names.
    pub texts: Texts,
    /// One entry a mapping, while reading.
    scratch: Vec<Mapping>,
    /// One entry a group, with its name's range in the text read, while
    /// grouping.
    grouped: Vec<(MappingGroup, (usize, usize))>,
}

/// One mapping, its name a range of the text being parsed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Mapping {
    name: (usize, usize),
    size: u64,
    rss: u64,
    pss: u64,
    swap: u64,
}

impl Mappings {
    /// Replaces what it holds with the mappings of `/proc/<pid>/smaps`,
    /// `text`, grouped by name, keeping its buffers.
    ///
    /// # Errors
    ///
    /// A [`ParseError`] naming the line, when a mapping's line or a size
    /// it uses is malformed. What it held is then cleared.
    pub fn parse(&mut self, text: &str) -> Result<(), ParseError> {
        self.groups.clear();
        self.texts.clear();
        self.group_count = 0;
        self.mapping_count = 0;
        self.scratch.clear();
        let parsed = self.read_mappings(text);
        if parsed.is_ok() {
            self.group(text);
        }
        self.scratch.clear();
        parsed
    }

    /// Reads each mapping into the scratch list.
    fn read_mappings(&mut self, text: &str) -> Result<(), ParseError> {
        let mut offset = 0;
        for (index, line) in text.split_inclusive('\n').enumerate() {
            let at = offset;
            offset += line.len();
            let line = line.trim_end_matches('\n');
            let number = index + 1;
            let first = line.split_ascii_whitespace().next().unwrap_or_default();
            if let Some(key) = first.strip_suffix(':') {
                let Some(mapping) = self.scratch.last_mut() else {
                    return Err(ParseError::new(number, "a field before any mapping"));
                };
                let value = &line[first.len()..];
                match key {
                    "Rss" => mapping.rss = kibibytes(value, number, key)?,
                    "Pss" => mapping.pss = kibibytes(value, number, key)?,
                    "Swap" => mapping.swap = kibibytes(value, number, key)?,
                    _ => {}
                }
            } else if !first.is_empty() {
                let (size, name) = header(line, number)?;
                let start = at + name.0;
                self.scratch.push(Mapping {
                    name: (start, start + name.1),
                    size,
                    ..Mapping::default()
                });
            }
        }
        self.mapping_count = self.scratch.len();
        Ok(())
    }

    /// Merges the scratch list's mappings of one name into groups, and
    /// keeps the largest.
    fn group(&mut self, text: &str) {
        let name = |range: (usize, usize)| &text[range.0..range.1];
        self.scratch
            .sort_unstable_by(|a, b| name(a.name).cmp(name(b.name)));
        self.grouped.clear();
        for mapping in &self.scratch {
            match self.grouped.last_mut() {
                Some((group, range)) if name(*range) == name(mapping.name) => {
                    group.count += 1;
                    group.size += mapping.size;
                    group.rss += mapping.rss;
                    group.pss += mapping.pss;
                    group.swap += mapping.swap;
                }
                _ => self.grouped.push((
                    MappingGroup {
                        backing: Backing::of(name(mapping.name)),
                        count: 1,
                        size: mapping.size,
                        rss: mapping.rss,
                        pss: mapping.pss,
                        swap: mapping.swap,
                        name: Span::default(),
                    },
                    mapping.name,
                )),
            }
        }
        self.group_count = self.grouped.len();
        // Largest first: by proportional share, then resident, then swap.
        self.grouped
            .sort_unstable_by_key(|(group, _)| Reverse((group.pss, group.rss, group.swap)));
        self.grouped.truncate(MAPPING_GROUPS_KEPT);
        for &(mut group, range) in &self.grouped {
            group.name = self.texts.push(name(range));
            self.groups.push(group);
        }
        self.grouped.clear();
    }
}

/// The size of a mapping and where its name is in its header line,
/// `start-end perms offset dev inode   pathname` (`proc(5)`): the name's
/// offset in the line and its length, empty for anonymous memory.
fn header(line: &str, number: usize) -> Result<(u64, (usize, usize)), ParseError> {
    let malformed = || ParseError::new(number, "a mapping's line is malformed");
    let (range, _) = line.split_once(' ').ok_or_else(malformed)?;
    let (start, end) = range.split_once('-').ok_or_else(malformed)?;
    let address = |hex| u64::from_str_radix(hex, 16).map_err(|_| malformed());
    let size = address(end)?.saturating_sub(address(start)?);
    // Skip the five fields before the pathname; what is left, spaces and
    // all, is the name.
    let mut rest = line;
    for _ in 0..5 {
        rest = rest.trim_start_matches(' ');
        let field = rest.find(' ').unwrap_or(rest.len());
        rest = &rest[field..];
    }
    let name = rest.trim_start_matches(' ');
    // The inode, the fifth field, must be a number.
    counter(line.split_ascii_whitespace().nth(4), number, "inode")?;
    Ok((size, (line.len() - name.len(), name.len())))
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
