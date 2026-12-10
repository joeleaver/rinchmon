//! Helpers the collectors' tests share.

use std::path::Path;

use crate::source::Source;

/// The captured files of the machine `name`, under `tests/fixtures/`.
pub(crate) fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

/// The captured files of the dev machine: 32 threads, 32 GB, zram and a
/// swap file.
pub(crate) fn desktop() -> Source {
    fixture("desktop-32-threads")
}

/// A fresh directory laid out as a `Source` root, for files written by hand.
pub(crate) fn scratch() -> (tempfile::TempDir, Source) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let source = Source::at(dir.path());
    (dir, source)
}

/// Writes `contents` at `relative` under `dir`, making its directories.
pub(crate) fn write(dir: &tempfile::TempDir, relative: &str, contents: &str) {
    let path = dir.path().join(relative);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("directories");
    std::fs::write(path, contents).expect("a written file");
}
