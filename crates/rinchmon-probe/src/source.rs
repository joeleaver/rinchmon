//! Where the probe reads from: the live system, or a fixture tree in tests.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::ProbeError;

/// A filesystem root that holds `proc/` and `sys/`.
///
/// The live system is [`Source::live`], rooted at `/`. Tests root one at a
/// directory of captured files with [`Source::at`], so every collector is
/// tested on real kernel output without reading the machine it runs on.
#[derive(Debug, Clone)]
pub struct Source {
    root: PathBuf,
}

impl Source {
    /// The running system's `/proc` and `/sys`.
    #[must_use]
    pub fn live() -> Self {
        Self::at("/")
    }

    /// A tree rooted at `root`, holding `proc/` and `sys/` as the kernel lays
    /// them out.
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The path of `relative` under `proc/`.
    #[must_use]
    pub fn proc_path(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.root.join("proc").join(relative)
    }

    /// The path of `relative` under `sys/`.
    #[must_use]
    pub fn sys_path(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.root.join("sys").join(relative)
    }

    /// The path under the root of `absolute`, a path on the host such as a
    /// process's working folder: `absolute` itself on the live system.
    #[must_use]
    pub fn host_path(&self, absolute: impl AsRef<Path>) -> PathBuf {
        let absolute = absolute.as_ref();
        self.root
            .join(absolute.strip_prefix("/").unwrap_or(absolute))
    }

    /// Reads the file at `path` into `buf`, replacing what `buf` held.
    ///
    /// Collectors keep one buffer each and pass it here on every sample, so
    /// reading a file allocates only when it grows past what the buffer has
    /// held before.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be opened or read, or is
    /// not UTF-8.
    pub fn read_into(path: &Path, buf: &mut String) -> Result<(), ProbeError> {
        Self::read_raw(path, buf).map_err(|source| ProbeError::Read {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Reads the file at `path` into `buf` as [`read_into`](Self::read_into)
    /// does, but gives the system's error as it is, without the path, so a
    /// failed read allocates nothing.
    pub(crate) fn read_raw(path: &Path, buf: &mut String) -> std::io::Result<()> {
        buf.clear();
        File::open(path)
            .and_then(|mut file| file.read_to_string(buf))
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_under_the_root() {
        let source = Source::at("/fixture");
        assert_eq!(source.proc_path("stat"), Path::new("/fixture/proc/stat"));
        assert_eq!(
            source.sys_path("class/drm"),
            Path::new("/fixture/sys/class/drm")
        );
        assert_eq!(
            source.host_path("/home/user/src"),
            Path::new("/fixture/home/user/src")
        );
        assert_eq!(Source::live().host_path("/home"), Path::new("/home"));
    }

    #[test]
    fn read_into_replaces_the_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, "new").unwrap();
        let mut buf = String::from("old contents");
        Source::read_into(&path, &mut buf).unwrap();
        assert_eq!(buf, "new");
    }

    #[test]
    fn a_missing_file_names_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("absent");
        let mut buf = String::new();
        let error = Source::read_into(&path, &mut buf).unwrap_err();
        assert!(matches!(error, ProbeError::Read { path: p, .. } if p == path));
    }
}
