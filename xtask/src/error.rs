//! The packaging tasks' errors.

use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;

/// Why a task failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    /// Reading or writing a file failed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// Why it failed.
        source: io::Error,
    },
    /// A program could not be started.
    #[error("cannot run `{program}`: {source}")]
    Spawn {
        /// The program's name.
        program: String,
        /// Why it could not start.
        source: io::Error,
    },
    /// A program ran and failed.
    #[error("`{command}` failed ({status})")]
    Command {
        /// The command line, as run.
        command: String,
        /// How it ended.
        status: ExitStatus,
    },
    /// A program's output was not UTF-8.
    #[error("`{command}` printed output that is not UTF-8")]
    NotUtf8 {
        /// The command line, as run.
        command: String,
    },
    /// `dpkg-shlibdeps` printed nothing this task can read.
    #[error("dpkg-shlibdeps printed no `shlibs:Depends` line: {output:?}")]
    Shlibdeps {
        /// What it printed.
        output: String,
    },
    /// Packages for this machine's architecture are not set up.
    #[error(
        "packages for {0} are not set up: add it to `Arch::named` in xtask/src/package/arch.rs"
    )]
    UnsupportedArch(&'static str),
    /// Cargo printed JSON that is not what this task expects.
    #[error("`{command}` printed JSON this task cannot read: {detail}")]
    CargoJson {
        /// The command, as [`crate::cmd::describe`] shows it.
        command: String,
        /// What was wrong with it.
        detail: String,
    },
    /// A path that must be absolute was not.
    #[error("{} is not an absolute path", .0.display())]
    NotAbsolute(PathBuf),
    /// `SOURCE_DATE_EPOCH` or Git's commit time was not a time.
    #[error("not a number of seconds since 1970: {0:?}")]
    BadEpoch(String),
    /// A file that must hold one armored `OpenPGP` public key, and nothing
    /// else, does not.
    #[error("{} is not one armored OpenPGP public key", .0.display())]
    NotAPublicKey(PathBuf),
    /// Two things that must agree did not.
    #[error("{what}: expected {expected:?}, found {found:?}")]
    Mismatch {
        /// What was compared.
        what: String,
        /// The value it must have.
        expected: String,
        /// The value it had.
        found: String,
    },
}

/// A closure that turns an I/O error on `path` into an [`Error::Io`], for
/// `map_err`.
pub(crate) fn io_at(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}
