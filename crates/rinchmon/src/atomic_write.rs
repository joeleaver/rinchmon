//! Replacing a small file in one step, as the settings and the layout are
//! saved: after a crash or a power cut the file holds either what it held
//! before or all of the new text, never part of it or nothing.

use std::fs::{self, File, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

/// The most symbolic links followed to find the file a path names: the
/// kernel's own limit (`MAXSYMLINKS`, `include/linux/namei.h`).
const MAX_LINKS: usize = 40;

/// The mode a new file is made with, before the umask: what `open(2)`
/// gives a file made by `fs::write`.
const NEW_FILE_MODE: u32 = 0o666;

/// Writes `text` to `path` in one step. Makes the directory first.
///
/// - The text goes to a new file with a name of its own in the same
///   directory, so two saves at once never write into the same file.
/// - It is given the mode of the file it replaces, or a new file's
///   (`0o666` less the umask) when there is none.
/// - It is flushed to the disk before it is renamed over the file, and
///   the directory is flushed after, so a power cut can't leave the file
///   empty, as delayed allocation on ext4, XFS or btrfs otherwise may.
/// - When `path` is a symbolic link, the file it leads to is replaced and
///   the link is kept.
///
/// When anything fails, the file is as it was and the new one is removed.
pub(crate) fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    let target = resolved(path)?;
    let directory = directory_of(&target);
    fs::create_dir_all(directory)?;
    let mut new = new_beside(&target)?;
    match fs::metadata(&target) {
        // Set after the file is made, so the umask doesn't narrow it.
        Ok(old) => new.as_file().set_permissions(old.permissions())?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    new.write_all(text.as_bytes())?;
    new.as_file().sync_all()?;
    new.persist(&target).map_err(|error| error.error)?;
    File::open(directory)?.sync_all()
}

/// A new, empty file in `target`'s directory, named after it with a
/// random part no other file there has.
pub(crate) fn new_beside(target: &Path) -> io::Result<NamedTempFile> {
    let mut prefix = target.file_name().unwrap_or_default().to_owned();
    prefix.push(".");
    tempfile::Builder::new()
        .prefix(&prefix)
        .suffix(".new")
        .permissions(Permissions::from_mode(NEW_FILE_MODE))
        .tempfile_in(directory_of(target))
}

/// The directory `path` is in: the current one for a bare name.
fn directory_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// The file `path` names once its symbolic links are followed: `path`
/// itself when it isn't a link. A link that leads nowhere names the file
/// it would lead to, which writing then makes.
fn resolved(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_owned();
    for _ in 0..MAX_LINKS {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let link = fs::read_link(&path)?;
                // A relative link is relative to the directory it is in.
                path = directory_of(&path).join(link);
            }
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(format!(
        "{} leads through more than {MAX_LINKS} symbolic links",
        path.display()
    )))
}
