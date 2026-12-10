//! The `check-file-sizes` task: no Rust source file may be too long.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The most lines a Rust source file may have.
///
/// The project's rule is "no source file much above 500 lines" (CLAUDE.md).
/// This is the hard stop that gives "much above" a number.
pub(crate) const MAX_LINES: usize = 600;

/// Directories left out, as paths from the repository root.
///
/// None of them holds source of this repository's own: Git's data, Cargo's
/// build output, the clones of rinch in `.work/`, the other checkouts that
/// worktrees put under `.claude/`, and vendored dependencies where
/// `cargo vendor` puts them. They match at the root only, so that a module
/// that happens to be called `target` or `vendor` is still checked.
pub(crate) const EXCLUDED_ROOT_DIRS: &[&str] = &[".git", "target", ".work", ".claude", "vendor"];

/// Directories left out in any package, each as a parent and a child.
///
/// `tests/fixtures/` holds data captured for tests, not code anyone
/// maintains. Under `src/` the same names are modules, and are checked.
pub(crate) const EXCLUDED_NESTED_DIRS: &[(&str, &str)] = &[("tests", "fixtures")];

/// The file Cargo writes into every build directory, whatever its name. A
/// directory that has one is build output and is left out.
pub(crate) const BUILD_DIR_TAG: &str = "CACHEDIR.TAG";

/// A file is generated, and left out, if one of its first
/// [`GENERATED_HEADER_LINES`] lines is a `//` comment that starts with one of
/// these. `@generated` is the marker `rustfmt` and code review tools
/// recognise; the longer form is how `prost` writes it. A comment that only
/// mentions the marker does not count.
pub(crate) const GENERATED_HEADERS: &[&str] = &["@generated", "This file is @generated"];

/// How far into a file [`GENERATED_HEADERS`] are looked for.
pub(crate) const GENERATED_HEADER_LINES: usize = 5;

/// A file or directory that could not be read.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    /// Reading the tree failed.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        /// What was being read.
        path: PathBuf,
        /// Why it failed.
        source: io::Error,
    },
    /// Writing the report failed.
    #[error("cannot write the report: {0}")]
    Report(#[from] io::Error),
}

/// A file over the limit.
#[derive(Debug, PartialEq, Eq)]
struct Offender {
    /// Its path from the repository root.
    path: PathBuf,
    lines: usize,
}

/// Checks every Rust source file under `root` and writes the result to
/// `report`. Returns whether all of them are within [`MAX_LINES`].
pub(crate) fn check(root: &Path, report: &mut impl Write) -> Result<bool, Error> {
    let mut offenders = Vec::new();
    visit(root, Path::new(""), &mut offenders)?;
    offenders.sort_by(|a, b| a.path.cmp(&b.path));

    if offenders.is_empty() {
        writeln!(
            report,
            "Every Rust source file is within {MAX_LINES} lines."
        )?;
        return Ok(true);
    }
    for Offender { path, lines } in &offenders {
        writeln!(
            report,
            "{}: {lines} lines, over the limit of {MAX_LINES}. Split it by responsibility.",
            path.display()
        )?;
    }
    Ok(false)
}

/// Adds the offenders in the directory `root/relative`, and below it.
///
/// Symbolic links are not followed: what one points to inside the repository
/// is checked where it is, and what is outside is not the repository's.
fn visit(root: &Path, relative: &Path, offenders: &mut Vec<Offender>) -> Result<(), Error> {
    let directory = root.join(relative);
    let read_error = |source| Error::Read {
        path: directory.clone(),
        source,
    };
    for entry in fs::read_dir(&directory).map_err(read_error)? {
        let entry = entry.map_err(read_error)?;
        let kind = entry.file_type().map_err(read_error)?;
        let path = relative.join(entry.file_name());
        if kind.is_dir() {
            if !is_excluded_dir(root, &path) {
                visit(root, &path, offenders)?;
            }
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "rs") {
            let full = root.join(&path);
            let source = fs::read(&full).map_err(|source| Error::Read { path: full, source })?;
            let lines = count_lines(&source);
            if lines > MAX_LINES && !is_generated(&source) {
                offenders.push(Offender { path, lines });
            }
        }
    }
    Ok(())
}

fn is_excluded_dir(root: &Path, relative: &Path) -> bool {
    let is_root_exclusion = EXCLUDED_ROOT_DIRS
        .iter()
        .any(|dir| relative == Path::new(dir));
    let is_nested_exclusion = !relative.iter().any(|name| name == "src")
        && EXCLUDED_NESTED_DIRS
            .iter()
            .any(|(parent, child)| relative.ends_with(Path::new(parent).join(child)));
    is_root_exclusion || is_nested_exclusion || root.join(relative).join(BUILD_DIR_TAG).is_file()
}

/// Lines as an editor counts them: a last line without a newline counts.
fn count_lines(source: &[u8]) -> usize {
    source.split_inclusive(|&byte| byte == b'\n').count()
}

/// Whether the file's header marks it as generated. Doc comments don't
/// count: their text starts with `/` or `!`, not with a header.
fn is_generated(source: &[u8]) -> bool {
    source
        .split(|&byte| byte == b'\n')
        .take(GENERATED_HEADER_LINES)
        .any(|line| {
            String::from_utf8_lossy(line)
                .trim_start()
                .strip_prefix("//")
                .is_some_and(|comment| {
                    GENERATED_HEADERS
                        .iter()
                        .any(|header| comment.trim_start().starts_with(header))
                })
        })
}

#[cfg(test)]
#[path = "file_sizes_tests.rs"]
mod tests;
