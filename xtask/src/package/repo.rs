//! rinchmon's package repository, as the packages and the site configure it.
//!
//! The `.deb` and the `.rpm` add the repository themselves, as config files
//! under `/etc`, and the repository's site serves the same files byte for
//! byte, for the one-time commands in the README. A package installed over
//! files put there by hand then takes them over without a question, because
//! they are identical. Each file is written here, once, from the public key
//! in [`KEY`]; the site's are written by `cargo xtask repo-files`.
//!
//! The apt source carries its key inside it (`Signed-By` with the key's
//! armored text, which apt reads since 2.3.10). A conffile stays when a
//! package is removed but not purged; a separate keyring under `/usr` would
//! go, leaving a source whose key is missing, and `apt update` would then
//! fail on every run. With the key inside, the source and its key are kept
//! and purged together. RPM removes an unmodified config file with its
//! package, so the `.rpm` keeps its key as a file of its own, where dnf and
//! zypper read it.

use std::fs;
use std::path::{Path, PathBuf};

use super::{read, write};
use crate::error::{Error, io_at};

/// Where the repository is served from: the project's GitHub Pages site.
pub(crate) const SITE: &str = "https://joeleaver.github.io/rinchmon";

/// The repository's public signing key, in the source tree.
pub(crate) const KEY: &str = "packaging/repository/key.asc";

/// A file that configures the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfigFile {
    /// Where a package installs it.
    pub(crate) path: &'static str,
    /// Its name on the site, beside `index.html`.
    pub(crate) site_name: &'static str,
    /// What it says.
    pub(crate) text: String,
    /// Whether an upgrade keeps a copy the user changed. A repository file
    /// is the user's to change (to turn the repository off, say); the key
    /// is not, and a new one must arrive with the package. dpkg asks about
    /// a changed conffile whatever this says.
    pub(crate) keep_edits: bool,
}

/// The `.deb`'s: the apt source, with its key inside.
pub(crate) fn deb_files(key: &str) -> Vec<ConfigFile> {
    vec![ConfigFile {
        path: "/etc/apt/sources.list.d/rinchmon.sources",
        site_name: "rinchmon.sources",
        text: apt_sources(key),
        keep_edits: true,
    }]
}

/// The `.rpm`'s: the repository for dnf and for zypper, and the key both
/// read.
pub(crate) fn rpm_files(key: &str) -> Vec<ConfigFile> {
    vec![
        ConfigFile {
            path: "/etc/yum.repos.d/rinchmon.repo",
            site_name: "rinchmon.repo",
            text: dnf_repo(),
            keep_edits: true,
        },
        ConfigFile {
            path: "/etc/zypp/repos.d/rinchmon.repo",
            site_name: "rinchmon-zypper.repo",
            text: zypper_repo(),
            keep_edits: true,
        },
        ConfigFile {
            path: RPM_KEY,
            site_name: "key.asc",
            text: key.to_owned(),
            keep_edits: false,
        },
    ]
}

/// Where the `.rpm` installs the key, which its repository files name.
const RPM_KEY: &str = "/etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon";

/// Reads the armored public key at `path`, and fails unless it is one
/// public key block, and nothing else.
pub(crate) fn read_key(path: &Path) -> Result<String, Error> {
    let key = read(path)?;
    let lines: Vec<&str> = key.lines().collect();
    let whole = lines.first() == Some(&"-----BEGIN PGP PUBLIC KEY BLOCK-----")
        && lines.last() == Some(&"-----END PGP PUBLIC KEY BLOCK-----")
        && lines
            .iter()
            .filter(|line| line.starts_with("-----"))
            .count()
            == 2
        && key.ends_with('\n');
    if whole {
        Ok(key)
    } else {
        Err(Error::NotAPublicKey(path.to_path_buf()))
    }
}

/// Writes every package's config files into `out` by their names on the
/// site, the key read from `key`, and answers the files written.
pub(crate) fn write_site_files(key: &Path, out: &Path) -> Result<Vec<PathBuf>, Error> {
    let key = read_key(key)?;
    fs::create_dir_all(out).map_err(io_at(out))?;
    let mut written = Vec::new();
    for file in deb_files(&key).into_iter().chain(rpm_files(&key)) {
        let path = out.join(file.site_name);
        write(&path, &file.text)?;
        written.push(path);
    }
    Ok(written)
}

/// The apt source, in deb822 form. The key's lines are the field's
/// continuation lines: each indented by a space, a blank one written as
/// " ." (sources.list(5)).
fn apt_sources(key: &str) -> String {
    let mut text = format!(
        "# rinchmon's package repository: {SITE}/\n\
         # To stop updates from it, add the line \"Enabled: no\".\n\
         Types: deb\n\
         URIs: {SITE}/apt\n\
         Suites: stable\n\
         Components: main\n\
         Architectures: amd64 arm64\n\
         Signed-By:\n"
    );
    for line in key.lines() {
        text.push(' ');
        text.push_str(if line.is_empty() { "." } else { line });
        text.push('\n');
    }
    text
}

/// The repository for dnf. A repository that cannot be reached is skipped,
/// so that an outage of the site never stops the system's own updates.
fn dnf_repo() -> String {
    format!(
        "# rinchmon's package repository: {SITE}/\n\
         # To stop updates from it, set enabled=0.\n\
         [rinchmon]\n\
         name=rinchmon\n\
         baseurl={SITE}/rpm/$basearch\n\
         enabled=1\n\
         gpgcheck=1\n\
         repo_gpgcheck=1\n\
         gpgkey=file://{RPM_KEY}\n\
         skip_if_unavailable=True\n"
    )
}

/// The repository for zypper, which checks the metadata's signature and
/// each package's.
fn zypper_repo() -> String {
    format!(
        "# rinchmon's package repository: {SITE}/\n\
         # To stop updates from it, set enabled=0.\n\
         [rinchmon]\n\
         name=rinchmon\n\
         type=rpm-md\n\
         baseurl={SITE}/rpm/$basearch\n\
         enabled=1\n\
         autorefresh=1\n\
         gpgcheck=1\n\
         repo_gpgcheck=1\n\
         pkg_gpgcheck=1\n\
         gpgkey=file://{RPM_KEY}\n"
    )
}

#[cfg(test)]
#[path = "repo_tests.rs"]
mod tests;
