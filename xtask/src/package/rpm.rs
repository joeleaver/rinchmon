//! The RPM package, made with `rpmbuild` from the staged layout.
//!
//! The spec is written here, its `%files` from the files staged. RPM finds
//! the libraries the binary links itself; the ones it opens at run time
//! are named by soname (`libvulkan.so.1()(64bit)`), which every RPM
//! distribution provides whatever it calls the package. The icon cache and
//! the desktop database are refreshed by the file triggers Fedora and
//! openSUSE ship, so the package needs no scriptlets.
//!
//! The package adds rinchmon's repository for dnf and for zypper, and the
//! key both check it with (`repo`). The repository files are
//! `%config(noreplace)`: an upgrade keeps a file the user changed and puts
//! its own beside it as `.rpmnew`. The key is `%config`, replaced on
//! upgrade, so a new key always arrives. Erasing the package removes them
//! all (a changed one is kept as `.rpmsave`, which neither dnf nor zypper
//! reads), and the directories they are in, unless another package owns
//! those too.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{
    DESCRIPTION, HOMEPAGE, MAINTAINER, REVISION, SUMMARY, Staged, VERSION, libs, package_version,
    repo, settle, write,
};
use crate::cmd;
use crate::dist::{LICENSES, PACKAGE, THIRD_PARTY};
use crate::error::{Error, io_at};

/// The SPDX expression of rinchmon's licence.
const LICENSE: &str = "MIT OR Apache-2.0";

/// Makes the `.rpm` and answers its path.
pub(crate) fn build(staged: &Staged<'_>) -> Result<PathBuf, Error> {
    // The config files under /etc, staged apart from the layout, which
    // every format shares.
    let key = repo::read_key(&staged.root.join(repo::KEY))?;
    let config = repo::rpm_files(&key);
    let etc_root = staged.work.join("config");
    for file in &config {
        let path = etc_root.join(file.path.trim_start_matches('/'));
        let dir = path.parent().unwrap_or(&etc_root);
        fs::create_dir_all(dir).map_err(io_at(dir))?;
        write(&path, &file.text)?;
    }
    settle(&etc_root, staged.epoch)?;

    let spec_path = staged.work.join(format!("{PACKAGE}.spec"));
    let tree = Tree {
        dir: staged.dir,
        files: staged.files,
        config_dir: &etc_root,
        config: &config,
    };
    write(&spec_path, &spec(&tree, staged.epoch)?)?;

    let version = package_version(VERSION);
    let name = format!("{PACKAGE}-{version}-{REVISION}.{}.rpm", staged.arch.rpm);
    let define =
        |name: &str, value: &dyn AsRef<Path>| format!("{name} {}", value.as_ref().display());
    cmd::run(
        Command::new("rpmbuild")
            .env("SOURCE_DATE_EPOCH", staged.epoch.to_string())
            .args(["-bb", "--target", staged.arch.rpm])
            .arg("--define")
            .arg(define("_topdir", &staged.work.join("top")))
            .arg("--define")
            .arg(define("_rpmdir", &staged.out))
            .arg("--define")
            .arg(format!("_build_name_fmt {name}"))
            .arg(&spec_path),
    )?;
    Ok(staged.out.join(name))
}

/// What the package holds, as staged.
#[derive(Debug)]
struct Tree<'a> {
    /// The layout's staging directory.
    dir: &'a Path,
    /// The layout's files, as paths under `/usr`.
    files: &'a [PathBuf],
    /// The directory the config files are staged in, under their paths.
    config_dir: &'a Path,
    /// The config files, at absolute paths under `/etc`.
    config: &'a [repo::ConfigFile],
}

/// The spec that packages `tree`.
fn spec(tree: &Tree<'_>, epoch: i64) -> Result<String, Error> {
    let (dir, files) = (tree.dir, tree.files);
    let date = jiff::Timestamp::from_second(epoch)
        .map_err(|_| Error::BadEpoch(epoch.to_string()))?
        .strftime("%a %b %d %Y");
    let soname = |l: &libs::Library| format!("{}()(64bit)", l.soname);
    let requires: Vec<_> = libs::OPENED
        .iter()
        .filter(|l| l.need == libs::Need::Always)
        .map(soname)
        .collect();
    let recommends: Vec<_> = libs::OPENED
        .iter()
        .filter(|l| l.need != libs::Need::Always)
        .map(soname)
        .collect();

    let version = package_version(VERSION);
    let mut spec = vec![
        "# Written by `cargo xtask package`, which stages the files it packages.".to_owned(),
        "%global debug_package %{nil}".to_owned(),
        "%global _build_id_links none".to_owned(),
        "%global use_source_date_epoch_as_buildtime 1".to_owned(),
        "%global clamp_mtime_to_source_date_epoch 1".to_owned(),
        // The header records the build host, which is a container's random
        // name in CI; a fixed one keeps builds of one commit alike.
        "%global _buildhost reproducible".to_owned(),
        String::new(),
        format!("Name: {PACKAGE}"),
        format!("Version: {version}"),
        format!("Release: {REVISION}"),
        format!("Summary: {SUMMARY}"),
        format!("License: {LICENSE}"),
        format!("URL: {HOMEPAGE}"),
        "# The icons go in its directories, and are found through its index.".to_owned(),
        "Requires: hicolor-icon-theme".to_owned(),
    ];
    spec.extend(
        requires
            .iter()
            .map(|library| format!("Requires: {library}")),
    );
    spec.extend(
        recommends
            .iter()
            .map(|library| format!("Recommends: {library}")),
    );

    spec.extend([String::new(), "%description".to_owned()]);
    for (index, paragraph) in DESCRIPTION.iter().enumerate() {
        if index > 0 {
            spec.push(String::new());
        }
        spec.extend(super::wrap(paragraph, 72));
    }

    spec.extend([
        String::new(),
        "%install".to_owned(),
        format!("cp -a '{}/.' %{{buildroot}}/", dir.display()),
        format!("cp -a '{}/.' %{{buildroot}}/", tree.config_dir.display()),
        String::new(),
        "%files".to_owned(),
    ]);
    spec.extend(config_lines(tree.config));
    let licenses = Path::new("/usr/share/licenses").join(PACKAGE);
    spec.push(format!("%dir {}", licenses.display()));
    for file in files {
        let is_license = file.parent() == Some(licenses.as_path())
            && file
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| LICENSES.contains(&n) || n == THIRD_PARTY);
        let marker = if is_license { "%license " } else { "" };
        spec.push(format!("{marker}{}", file.display()));
    }

    spec.extend([
        String::new(),
        "%changelog".to_owned(),
        format!("* {date} {MAINTAINER} - {version}-{REVISION}"),
        format!("- Release {VERSION}"),
        String::new(),
    ]);
    Ok(spec.join("\n"))
}

/// The `%files` lines of the config files, and of the directories they are
/// in below `/etc`. Those directories belong to dnf, zypper or the system
/// on each distribution, but to no one package rinchmon could depend on
/// everywhere, so the package owns them too, as RPM allows: they are
/// removed with it only when nothing else is in them.
fn config_lines(config: &[repo::ConfigFile]) -> Vec<String> {
    let dirs: BTreeSet<&Path> = config
        .iter()
        .flat_map(|file| Path::new(file.path).ancestors().skip(1))
        .filter(|dir| dir.starts_with("/etc") && *dir != Path::new("/etc"))
        .collect();
    let mut lines: Vec<String> = dirs
        .iter()
        .map(|dir| format!("%dir {}", dir.display()))
        .collect();
    lines.extend(config.iter().map(|file| {
        if file.keep_edits {
            format!("%config(noreplace) {}", file.path)
        } else {
            format!("%config {}", file.path)
        }
    }));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree<'a>(files: &'a [PathBuf], config: &'a [repo::ConfigFile]) -> Tree<'a> {
        Tree {
            dir: Path::new("/stage"),
            files,
            config_dir: Path::new("/config"),
            config,
        }
    }

    #[test]
    fn the_spec_lists_the_staged_files_and_marks_the_licences() {
        let files = [
            PathBuf::from("/usr/bin/rinchmon"),
            PathBuf::from("/usr/share/licenses/rinchmon/LICENSE-MIT"),
            PathBuf::from("/usr/share/licenses/rinchmon/THIRD-PARTY-LICENSES"),
        ];
        let spec = spec(&tree(&files, &[]), 1_765_000_000).unwrap();
        assert!(spec.contains("\n/usr/bin/rinchmon\n"));
        assert!(spec.contains("\n%license /usr/share/licenses/rinchmon/LICENSE-MIT\n"));
        assert!(spec.contains("\n%license /usr/share/licenses/rinchmon/THIRD-PARTY-LICENSES\n"));
        assert!(spec.contains("\n%dir /usr/share/licenses/rinchmon\n"));
        assert!(spec.contains("cp -a '/stage/.' %{buildroot}/"));
        assert!(spec.contains("cp -a '/config/.' %{buildroot}/"));
    }

    #[test]
    fn repository_files_keep_edits_and_their_directories_are_owned() {
        let config = repo::rpm_files("key");
        let spec = spec(&tree(&[], &config), 1_765_000_000).unwrap();
        for line in [
            "%config(noreplace) /etc/yum.repos.d/rinchmon.repo",
            "%config(noreplace) /etc/zypp/repos.d/rinchmon.repo",
            "%config /etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon",
            "%dir /etc/yum.repos.d",
            "%dir /etc/zypp",
            "%dir /etc/zypp/repos.d",
            "%dir /etc/pki",
            "%dir /etc/pki/rpm-gpg",
        ] {
            assert!(spec.lines().any(|l| l == line), "{line} missing:\n{spec}");
        }
        assert!(!spec.lines().any(|l| l == "%dir /etc"));
    }

    #[test]
    fn opened_libraries_are_named_by_soname() {
        let spec = spec(&tree(&[], &[]), 1_765_000_000).unwrap();
        assert!(spec.contains("\nRequires: libxkbcommon.so.0()(64bit)\n"));
        assert!(spec.contains("\nRecommends: libvulkan.so.1()(64bit)\n"));
        assert!(!spec.contains("Recommends: libxkbcommon.so.0"));
        assert!(spec.contains("\n* Sat Dec 06 2025 "), "{spec}");
    }
}
