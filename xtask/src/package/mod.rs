//! The `package` task: the `.deb`, `.rpm` and tarball, each made from one
//! install of the layout (`dist`), at the prefix `/usr`.

mod arch;
mod deb;
pub(crate) mod libs;
mod rpm;
mod tarball;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

pub(crate) use arch::Arch;

use crate::cmd;
use crate::dist::{self, Layout, PACKAGE};
use crate::error::{Error, io_at};

/// rinchmon's version: the workspace's, which this crate shares.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The project's home page.
pub(crate) const HOMEPAGE: &str = "https://github.com/joeleaver/rinchmon";

/// Who answers for the packages.
pub(crate) const MAINTAINER: &str = "Joe Leaver <joe@joeleaver.com>";

/// The packages' one-line summary.
pub(crate) const SUMMARY: &str = "System monitor, cheap to leave open, with deep process detail";

/// The packages' longer description, as paragraphs.
pub(crate) const DESCRIPTION: &[&str] = &[
    "rinchmon is a system monitor for Linux: CPU, memory, disks, network, \
     GPUs, temperatures and processes. It is cheap to leave open, light on \
     CPU, with memory that stays flat however long it runs.",
    "It shows where memory goes, the page cache included, what a process \
     and all its subprocesses use together, apps grouped by their systemd \
     unit, and each process in detail. It runs as an ordinary user.",
];

/// The packaging revision: the first packaging of each version.
pub(crate) const REVISION: u32 = 1;

/// A kind of package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// A Debian package.
    Deb,
    /// An RPM package.
    Rpm,
    /// A gzipped tarball of the layout.
    Tar,
}

impl Format {
    /// Every format, in the order they are made.
    pub(crate) const ALL: [Self; 3] = [Self::Deb, Self::Rpm, Self::Tar];
}

impl FromStr for Format {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        match name {
            "deb" => Ok(Self::Deb),
            "rpm" => Ok(Self::Rpm),
            "tar" => Ok(Self::Tar),
            _ => Err(format!("unknown package format {name:?}: deb, rpm or tar")),
        }
    }
}

/// One install of the layout, staged for packaging, and what every format
/// needs to know about it.
#[derive(Debug)]
pub(crate) struct Staged<'a> {
    /// The staging directory: the layout is under its `usr/`.
    pub(crate) dir: &'a Path,
    /// Its name, `rinchmon-<version>-<arch>-linux`, which the tarball's top
    /// directory carries.
    pub(crate) name: &'a str,
    /// The files installed, as paths under `/usr`.
    pub(crate) files: &'a [PathBuf],
    /// The architecture they are for.
    pub(crate) arch: Arch,
    /// The time every file and package is stamped with, in seconds since
    /// 1970: the last commit's, so that builds of one commit match.
    pub(crate) epoch: i64,
    /// The repository.
    pub(crate) root: &'a Path,
    /// A scratch directory of the format's own.
    pub(crate) work: &'a Path,
    /// Where the package is written.
    pub(crate) out: &'a Path,
}

/// Builds the binary, stages the layout, makes each of `formats` from it in
/// `out`, and answers the files written.
pub(crate) fn run(root: &Path, out: &Path, formats: &[Format]) -> Result<Vec<PathBuf>, Error> {
    let arch = Arch::host()?;
    let epoch = source_date_epoch(root)?;
    let built = dist::build(root)?;

    let scratch = tempfile::tempdir().map_err(io_at(env::temp_dir()))?;
    let name = format!("{PACKAGE}-{VERSION}-{}-linux", arch.rust);
    let dir = scratch.path().join(&name);
    let files = dist::install(
        root,
        &built,
        Layout {
            prefix: Path::new("/usr"),
            destdir: &dir,
        },
    )?;
    validate_metadata(&dir)?;
    settle(&dir, epoch)?;
    fs::create_dir_all(out).map_err(io_at(out))?;

    let mut written = Vec::new();
    for format in formats {
        let work = scratch.path().join(format!("{format:?}"));
        fs::create_dir(&work).map_err(io_at(&work))?;
        let staged = Staged {
            dir: &dir,
            name: &name,
            files: &files,
            arch,
            epoch,
            root,
            work: &work,
            out,
        };
        written.push(match format {
            Format::Deb => deb::build(&staged)?,
            Format::Rpm => rpm::build(&staged)?,
            Format::Tar => tarball::build(&staged)?,
        });
    }
    Ok(written)
}

/// Checks the staged desktop entry and metainfo with their specifications'
/// own validators, which software centres and distributions also run.
fn validate_metadata(dir: &Path) -> Result<(), Error> {
    let share = dir.join("usr/share");
    let app = dist::APP_ID;
    cmd::run(
        Command::new("desktop-file-validate")
            .arg(share.join(format!("applications/{app}.desktop"))),
    )?;
    cmd::run(
        Command::new("appstreamcli")
            .args(["validate", "--no-net", "--explain"])
            .arg(share.join(format!("metainfo/{app}.metainfo.xml"))),
    )
}

/// The time packages are stamped with: `SOURCE_DATE_EPOCH` if it is set, as
/// reproducible builds agree, otherwise the time of the commit checked out.
fn source_date_epoch(root: &Path) -> Result<i64, Error> {
    let text = match env::var("SOURCE_DATE_EPOCH") {
        Ok(text) => text,
        Err(_) => cmd::output(Command::new("git").arg("-C").arg(root).args([
            "log",
            "-1",
            "--format=%ct",
        ]))?,
    };
    text.trim().parse().map_err(|_| Error::BadEpoch(text))
}

/// `version` as Debian and RPM spell an upstream version: a `SemVer`
/// pre-release (`1.0.0-rc.1`) sorts before its release only after `~`, and
/// RPM allows no `-` in a version, so any later one becomes `.`.
pub(crate) fn package_version(version: &str) -> String {
    match version.split_once('-') {
        Some((release, pre)) => format!("{release}~{}", pre.replace('-', ".")),
        None => version.to_owned(),
    }
}

/// Makes everything under `root`, and `root`, writable by its owner only
/// and readable by all, whatever the umask was, and stamps it with `epoch`.
pub(crate) fn settle(root: &Path, epoch: i64) -> Result<(), Error> {
    cmd::run(
        Command::new("chmod")
            .args(["-R", "u+rwX,go+rX,go-w"])
            .arg(root),
    )?;
    cmd::run(
        Command::new("find")
            .arg(root)
            .args(["-exec", "touch", "--no-dereference", "--date"])
            .arg(format!("@{epoch}"))
            .args(["{}", "+"]),
    )
}

/// `text`'s words in lines of at most `width` characters (a longer word
/// gets a line of its own).
pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Reads the file at `path` as text.
pub(crate) fn read(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path).map_err(io_at(path))
}

/// Writes `text` to `path`.
pub(crate) fn write(path: &Path, text: &str) -> Result<(), Error> {
    fs::write(path, text).map_err(io_at(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pre_release_sorts_before_its_release() {
        assert_eq!(package_version("0.1.0"), "0.1.0");
        assert_eq!(package_version("1.0.0-rc.1"), "1.0.0~rc.1");
        assert_eq!(package_version("1.0.0-rc-1"), "1.0.0~rc.1");
    }

    #[test]
    fn words_wrap_at_the_width() {
        assert_eq!(wrap("aa bb cc", 5), ["aa bb", "cc"]);
        assert_eq!(wrap("  aa   bb ", 80), ["aa bb"]);
        assert_eq!(wrap("toolongword x", 4), ["toolongword", "x"]);
        assert_eq!(wrap("", 10), Vec::<String>::new());
    }

    #[test]
    fn formats_are_named_by_their_extension() {
        assert_eq!("deb".parse(), Ok(Format::Deb));
        assert_eq!("tar".parse(), Ok(Format::Tar));
        assert!("zip".parse::<Format>().is_err());
    }

    #[test]
    fn the_summary_fits_debian_and_rpm() {
        // Debian's synopsis: under 80 characters, no leading article, no
        // full stop (Debian Policy 3.4.1).
        assert!(SUMMARY.len() < 80);
        assert!(!SUMMARY.starts_with("A ") && !SUMMARY.ends_with('.'));
    }
}
