//! Rewriting the copy's files so the sampler never sees half of one.
//!
//! A file or directory the fixture lacks is left out: a machine without
//! pressure stall information, a GPU or hwmon sensors has nothing of that
//! kind to move.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::Random;

/// Rewrites the file at `path` line by line: `change` writes a changed line
/// to its buffer and says so, or leaves the line as it was. A file the
/// fixture lacks is left out.
pub(crate) fn rewrite(
    path: &Path,
    random: &mut Random,
    mut change: impl FnMut(&mut Random, &str, &mut String) -> Result<bool, std::fmt::Error>,
) -> io::Result<()> {
    let old = match fs::read_to_string(path) {
        Ok(old) => old,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut new = String::with_capacity(old.len() + 64);
    for line in old.lines() {
        let mut changed = String::new();
        if change(random, line, &mut changed).map_err(io::Error::other)? {
            new.push_str(changed.trim_start());
        } else {
            new.push_str(line);
        }
        new.push('\n');
    }
    replace(path, &new)
}

/// Writes `contents` to `path` whole: to a temporary file beside it, then
/// renamed over it.
pub(crate) fn replace(path: &Path, contents: &str) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    fs::write(&temporary, contents)?;
    fs::rename(&temporary, path)
}

/// The paths in the directory at `path`, sorted; none if the fixture lacks
/// it.
pub(crate) fn entries(path: &Path) -> io::Result<Vec<PathBuf>> {
    let listing = match fs::read_dir(path) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = listing
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}
