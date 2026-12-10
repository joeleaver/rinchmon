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

/// A desktop built from kernel documentation: an Intel Arc GPU on i915,
/// `coretemp` and a Super I/O chip, and wired Ethernet (see its README).
pub(crate) fn intel_desktop() -> Source {
    fixture("doc-intel-desktop")
}

/// A virtual machine built from kernel documentation: a virtio GPU with no
/// hwmon chip, and a virtio NIC that reports no speed (see its README).
pub(crate) fn vm() -> Source {
    fixture("doc-vm")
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
