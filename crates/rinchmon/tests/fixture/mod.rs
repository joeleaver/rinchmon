//! The machine fixtures the window tests sample, and copying one to change
//! it.

use std::path::Path;

/// The probe's fixture of a 32-thread desktop with two GPUs.
pub(crate) const DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
);

/// Copies the directory tree `from` into `to`, which exists.
///
/// Symbolic links are recreated as links, not followed: a fixture's links
/// (a process's `cwd`, sysfs's `device`) may point at paths that exist only
/// on the machine it was captured from.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            std::fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}
