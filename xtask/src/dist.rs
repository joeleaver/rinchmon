//! The `dist` task: rinchmon's one install layout.
//!
//! Every package is made from what this installs, so the list of files a
//! package holds is written nowhere else. Under `<destdir><prefix>` it puts:
//!
//! - `bin/rinchmon`, built with the `dist` profile and no optional features
//!   (never `debug`, which opens a local port);
//! - everything under `assets/`, in `share/`: the tree mirrors it, so the
//!   icons land in `share/icons/hicolor`, the desktop entry in
//!   `share/applications`, the `AppStream` metainfo in `share/metainfo` and
//!   the manual page, compressed, in `share/man/man1`;
//! - `share/licenses/rinchmon/`: rinchmon's two licences, and the notices of
//!   the crates built into the binary, which `cargo about` gathers.
//!
//! The polkit helper planned for privileged actions will add
//! `libexec/rinchmon/` and `share/polkit-1/actions/` here
//! (`docs/packaging.md`).

use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cmd;
use crate::error::{Error, io_at};

/// The package's and the binary's name.
pub(crate) const PACKAGE: &str = "rinchmon";

/// The app's id, as `crates/rinchmon/build.rs` defines it: the name of its
/// desktop entry, metainfo and icons, and its window's app id.
pub(crate) const APP_ID: &str = "io.github.joeleaver.rinchmon";

/// rinchmon's licence files, at the repository root.
pub(crate) const LICENSES: &[&str] = &["LICENSE-APACHE", "LICENSE-MIT"];

/// The file the dependencies' notices are written to, beside the licences.
pub(crate) const THIRD_PARTY: &str = "THIRD-PARTY-LICENSES";

/// The repository directory whose tree is installed as `share/`.
const ASSETS: &str = "assets";

/// Where `cargo about`'s configuration and template live.
const ABOUT_CONFIG: &str = "packaging/about.toml";
const ABOUT_TEMPLATE: &str = "packaging/about.hbs";

/// Where an install goes: files land under `destdir` joined with `prefix`,
/// and are laid out to work once they are at `prefix`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Layout<'a> {
    /// Where the files will finally live, such as `/usr`. Absolute.
    pub(crate) prefix: &'a Path,
    /// The staging directory the install writes into.
    pub(crate) destdir: &'a Path,
}

impl Layout<'_> {
    /// The directory under `destdir` that stands for `prefix`.
    fn base(&self) -> Result<PathBuf, Error> {
        let relative = self
            .prefix
            .strip_prefix("/")
            .map_err(|_| Error::NotAbsolute(self.prefix.to_path_buf()))?;
        Ok(self.destdir.join(relative))
    }
}

/// Cargo's target directory for the workspace at `root`, as Cargo itself
/// resolves it (`CARGO_TARGET_DIR`, `build.target-dir` in any config file,
/// or `target`).
pub(crate) fn target_dir(root: &Path) -> Result<PathBuf, Error> {
    let mut command = Command::new(cargo());
    command
        .current_dir(root)
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"]);
    let json = cmd::output(&mut command)?;
    let bad = |detail: &str| Error::CargoJson {
        command: cmd::describe(&command),
        detail: detail.to_owned(),
    };
    let metadata: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| bad(&error.to_string()))?;
    metadata["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .ok_or_else(|| bad("no `target_directory`"))
}

/// The `cargo` that runs this task, or the one on `PATH`.
pub(crate) fn cargo() -> OsString {
    env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// What [`build`] makes: the files of the layout that are not in the
/// repository.
#[derive(Debug)]
pub(crate) struct Built {
    /// The binary.
    pub(crate) binary: PathBuf,
    /// The notices of the crates built into it.
    pub(crate) notices: PathBuf,
}

/// Builds the binary that packages ship and gathers its dependencies'
/// notices: the `dist` profile, the dependencies `Cargo.lock` pins, and
/// only the default features (rinchmon has none, so never `debug`).
pub(crate) fn build(root: &Path) -> Result<Built, Error> {
    let mut command = Command::new(cargo());
    command.current_dir(root).args([
        "build",
        "--profile",
        "dist",
        "--locked",
        "--package",
        PACKAGE,
        "--message-format=json-render-diagnostics",
    ]);
    let messages = cmd::output(&mut command)?;
    // Where Cargo says it put the binary, whatever the configuration's
    // target directory or `build.target`.
    let binary = built_binary(&messages).map_err(|detail| Error::CargoJson {
        command: cmd::describe(&command),
        detail,
    })?;
    let out = target_dir(root)?.join("dist");
    fs::create_dir_all(&out).map_err(io_at(&out))?;
    let notices = out.join(THIRD_PARTY);
    write_third_party(root, &notices)?;
    Ok(Built { binary, notices })
}

/// The executable of rinchmon's binary target, from the JSON messages of
/// `cargo build --message-format=json`, one object a line.
pub(crate) fn built_binary(messages: &str) -> Result<PathBuf, String> {
    for line in messages.lines() {
        let message: serde_json::Value =
            serde_json::from_str(line).map_err(|error| format!("{error}: {line:?}"))?;
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == PACKAGE
            && message["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
            && let Some(executable) = message["executable"].as_str()
        {
            return Ok(PathBuf::from(executable));
        }
    }
    Err(format!("no executable of the `{PACKAGE}` binary"))
}

/// Installs what [`build`] made and the rest of the layout from the
/// repository at `root`, and answers the paths installed, as they will be
/// once at the prefix, sorted.
pub(crate) fn install(
    root: &Path,
    built: &Built,
    layout: Layout<'_>,
) -> Result<Vec<PathBuf>, Error> {
    let mut install = Installer {
        base: layout.base()?,
        prefix: layout.prefix,
        installed: Vec::new(),
    };
    install.put(&built.binary, &Path::new("bin").join(PACKAGE), 0o755)?;
    let assets = root.join(ASSETS);
    for relative in files_under(&assets)? {
        let to = Path::new("share").join(&relative);
        if relative.starts_with("man") {
            // Manual pages are installed compressed, as distributions keep
            // them.
            install.put_gzipped(&assets.join(&relative), &to)?;
        } else {
            install.put(&assets.join(&relative), &to, 0o644)?;
        }
    }
    let licenses = Path::new("share/licenses").join(PACKAGE);
    for name in LICENSES {
        install.put(&root.join(name), &licenses.join(name), 0o644)?;
    }
    install.put(&built.notices, &licenses.join(THIRD_PARTY), 0o644)?;

    set_dir_modes(&install.base)?;
    install.installed.sort();
    Ok(install.installed)
}

/// Copies files into the layout, and keeps the list of what it installed.
struct Installer<'a> {
    /// The directory under `destdir` that stands for the prefix.
    base: PathBuf,
    /// The prefix.
    prefix: &'a Path,
    /// The paths installed, as they will be at the prefix.
    installed: Vec<PathBuf>,
}

impl Installer<'_> {
    /// Installs `from` as `to`, relative to the prefix, with `mode`.
    fn put(&mut self, from: &Path, to: &Path, mode: u32) -> Result<(), Error> {
        copy(from, &self.base.join(to), mode)?;
        self.installed.push(self.prefix.join(to));
        Ok(())
    }

    /// Installs `from` compressed, as `to` with `.gz` added, mode 0644.
    fn put_gzipped(&mut self, from: &Path, to: &Path) -> Result<(), Error> {
        let at = self.base.join(to);
        copy(from, &at, 0o644)?;
        // `-n` leaves the name and time out of the header, so builds match.
        cmd::run(Command::new("gzip").arg("-9nf").arg(&at))?;
        let mut name = to.as_os_str().to_owned();
        name.push(".gz");
        self.installed.push(self.prefix.join(name));
        Ok(())
    }
}

/// Writes the notices of every crate built into the binary to `to`, with
/// `cargo about`, reading only what Cargo has downloaded. A crate under a
/// licence `packaging/about.toml` does not accept fails it.
fn write_third_party(root: &Path, to: &Path) -> Result<(), Error> {
    let manifest = root.join("crates").join(PACKAGE).join("Cargo.toml");
    // `cargo about` reads the metadata of every target's crates, and the
    // build downloaded only this host's. `cargo fetch` gets the rest, or
    // does nothing when they are there (and fails offline when they are not,
    // saying which crate is missing).
    cmd::run(
        Command::new(cargo())
            .current_dir(root)
            .args(["fetch", "--locked", "--manifest-path"])
            .arg(&manifest),
    )?;
    cmd::run(
        Command::new(cargo())
            .current_dir(root)
            .args(["about", "generate", "--offline", "--locked", "--fail"])
            .arg("--config")
            .arg(root.join(ABOUT_CONFIG))
            .arg("--manifest-path")
            .arg(manifest)
            .arg("--output-file")
            .arg(to)
            .arg(root.join(ABOUT_TEMPLATE)),
    )
    .map_err(|error| match error {
        Error::Command { command, status } => Error::Command {
            command: format!(
                "{command} (needs cargo-about 0.9: `cargo install cargo-about --locked --features cli`)"
            ),
            status,
        },
        other => other,
    })?;
    fs::set_permissions(to, fs::Permissions::from_mode(0o644)).map_err(io_at(to))
}

/// Copies `from` to `to`, making `to`'s directory, and gives it `mode`
/// whatever the umask and the source's mode.
fn copy(from: &Path, to: &Path, mode: u32) -> Result<(), Error> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).map_err(io_at(dir))?;
    }
    fs::copy(from, to).map_err(io_at(from))?;
    fs::set_permissions(to, fs::Permissions::from_mode(mode)).map_err(io_at(to))
}

/// Every file under `top`, recursively, as paths relative to it, sorted.
/// Anything but a file or a directory is refused: nothing in the layout is
/// a link, and copying one would follow it.
pub(crate) fn files_under(top: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut files = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let dir = top.join(&relative);
        for entry in fs::read_dir(&dir).map_err(io_at(&dir))? {
            let entry = entry.map_err(io_at(&dir))?;
            let path = entry.path();
            let kind = fs::symlink_metadata(&path)
                .map_err(io_at(&path))?
                .file_type();
            let child = relative.join(entry.file_name());
            if kind.is_dir() {
                pending.push(child);
            } else if kind.is_file() {
                files.push(child);
            } else {
                return Err(Error::Io {
                    path,
                    source: std::io::Error::other("not a regular file or directory"),
                });
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Gives `dir` and every directory under it mode 0755, whatever the umask
/// was when they were made.
fn set_dir_modes(dir: &Path) -> Result<(), Error> {
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).map_err(io_at(dir))?;
    for entry in fs::read_dir(dir).map_err(io_at(dir))? {
        let path = entry.map_err(io_at(dir))?.path();
        if fs::symlink_metadata(&path).map_err(io_at(&path))?.is_dir() {
            set_dir_modes(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "dist_tests.rs"]
mod tests;
