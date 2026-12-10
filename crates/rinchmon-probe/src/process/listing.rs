//! Listing `/proc` and a process's threads, and reading symbolic links,
//! into buffers that are kept and reused: `std::fs::read_dir` and
//! `std::fs::read_link` allocate on every entry and every call.

use std::io;
use std::path::Path;

use rustix::fs::{CWD, Mode, OFlags, RawDir};

/// The size of the buffer directory entries are read into, at first.
const ENTRIES_BUFFER: usize = 32 * 1024;

/// The longest link target the kernel writes (`PATH_MAX`).
const LINK_BUFFER: usize = 4096;

/// Lists directories whose entries are numbers (`/proc`, a process's
/// `task/`), and reads symbolic links, into buffers it keeps.
#[derive(Debug)]
pub(crate) struct Lister {
    /// Only its spare capacity is used, as the buffer entries are read into.
    entries: Vec<u8>,
    link: Vec<u8>,
}

impl Lister {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::with_capacity(ENTRIES_BUFFER),
            link: vec![0; LINK_BUFFER],
        }
    }

    /// Replaces `into` with the entries of the directory at `path` whose
    /// names are numbers, in the order the kernel lists them. Other entries
    /// are skipped.
    ///
    /// # Errors
    ///
    /// The system's error when the directory cannot be opened or listed. A
    /// process's `task/` that has gone is [`io::ErrorKind::NotFound`].
    pub(crate) fn numbers(&mut self, path: &Path, into: &mut Vec<u32>) -> io::Result<()> {
        let dir = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        loop {
            into.clear();
            let mut entries = RawDir::new(&dir, self.entries.spare_capacity_mut());
            let mut too_small = false;
            while let Some(entry) = entries.next() {
                match entry {
                    Ok(entry) => {
                        if let Some(number) = number(entry.file_name().to_bytes()) {
                            into.push(number);
                        }
                    }
                    // One entry is bigger than the whole buffer.
                    Err(rustix::io::Errno::INVAL) => {
                        too_small = true;
                        break;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            if !too_small {
                return Ok(());
            }
            let grown = self.entries.capacity() * 2;
            self.entries.reserve(grown);
            rustix::fs::seek(&dir, rustix::fs::SeekFrom::Start(0))?;
        }
    }

    /// The target of the symbolic link at `path`, as bytes.
    ///
    /// # Errors
    ///
    /// The system's error when the link cannot be read, and
    /// [`io::ErrorKind::InvalidData`] when its target is longer than the
    /// kernel writes.
    pub(crate) fn read_link(&mut self, path: &Path) -> io::Result<&[u8]> {
        let len = rustix::fs::readlinkat_raw(CWD, path, &mut self.link[..])?;
        if len >= self.link.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(&self.link[..len])
    }
}

/// The decimal number `name` spells, if it is one that fits.
fn number(name: &[u8]) -> Option<u32> {
    if name.is_empty() || !name.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(name).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_numbered_entries_only() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["1", "42", "self", "stat", "007x"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let mut lister = Lister::new();
        let mut numbers = vec![99];
        lister.numbers(dir.path(), &mut numbers).unwrap();
        numbers.sort_unstable();
        assert_eq!(numbers, [1, 42]);
    }

    #[test]
    fn a_missing_directory_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let mut lister = Lister::new();
        let error = lister
            .numbers(&dir.path().join("gone"), &mut Vec::new())
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn reads_a_link_without_following_it() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("cwd");
        std::os::unix::fs::symlink("/nowhere/at all", &link).unwrap();
        let mut lister = Lister::new();
        assert_eq!(lister.read_link(&link).unwrap(), b"/nowhere/at all");
    }

    #[test]
    fn many_entries_grow_nothing_but_the_list() {
        let dir = tempfile::tempdir().unwrap();
        for pid in 0..3000 {
            std::fs::create_dir(dir.path().join(pid.to_string())).unwrap();
        }
        let mut lister = Lister::new();
        let mut numbers = Vec::new();
        lister.numbers(dir.path(), &mut numbers).unwrap();
        assert_eq!(numbers.len(), 3000);
    }
}
