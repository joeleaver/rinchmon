//! The RPM package, made with `rpmbuild` from the staged layout.
//!
//! The spec is written here, its `%files` from the files staged. RPM finds
//! the libraries the binary links itself; the ones it opens at run time
//! are named by soname (`libvulkan.so.1()(64bit)`), which every RPM
//! distribution provides whatever it calls the package. The icon cache and
//! the desktop database are refreshed by the file triggers Fedora and
//! openSUSE ship, so the package needs no scriptlets.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::{
    DESCRIPTION, HOMEPAGE, MAINTAINER, REVISION, SUMMARY, Staged, VERSION, libs, package_version,
    write,
};
use crate::cmd;
use crate::dist::{LICENSES, PACKAGE, THIRD_PARTY};
use crate::error::Error;

/// The SPDX expression of rinchmon's licence.
const LICENSE: &str = "MIT OR Apache-2.0";

/// Makes the `.rpm` and answers its path.
pub(crate) fn build(staged: &Staged<'_>) -> Result<PathBuf, Error> {
    let spec_path = staged.work.join(format!("{PACKAGE}.spec"));
    write(&spec_path, &spec(staged.dir, staged.files, staged.epoch)?)?;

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

/// The spec that packages the layout staged in `dir`, whose files are
/// `files`.
fn spec(dir: &Path, files: &[PathBuf], epoch: i64) -> Result<String, Error> {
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
        String::new(),
        "%files".to_owned(),
    ]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spec_lists_the_staged_files_and_marks_the_licences() {
        let files = [
            PathBuf::from("/usr/bin/rinchmon"),
            PathBuf::from("/usr/share/licenses/rinchmon/LICENSE-MIT"),
            PathBuf::from("/usr/share/licenses/rinchmon/THIRD-PARTY-LICENSES"),
        ];
        let spec = spec(Path::new("/stage"), &files, 1_765_000_000).unwrap();
        assert!(spec.contains("\n/usr/bin/rinchmon\n"));
        assert!(spec.contains("\n%license /usr/share/licenses/rinchmon/LICENSE-MIT\n"));
        assert!(spec.contains("\n%license /usr/share/licenses/rinchmon/THIRD-PARTY-LICENSES\n"));
        assert!(spec.contains("\n%dir /usr/share/licenses/rinchmon\n"));
        assert!(spec.contains("cp -a '/stage/.' %{buildroot}/"));
    }

    #[test]
    fn opened_libraries_are_named_by_soname() {
        let spec = spec(Path::new("/stage"), &[], 1_765_000_000).unwrap();
        assert!(spec.contains("\nRequires: libxkbcommon.so.0()(64bit)\n"));
        assert!(spec.contains("\nRecommends: libvulkan.so.1()(64bit)\n"));
        assert!(!spec.contains("Recommends: libxkbcommon.so.0"));
        assert!(spec.contains("\n* Sat Dec 06 2025 "), "{spec}");
    }
}
