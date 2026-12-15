//! The Debian package, made with `dpkg-deb` from the staged layout.
//!
//! The libraries the binary links come from `dpkg-shlibdeps`, run on the
//! system the package is built on, so the versions it asks for are that
//! system's: build on the oldest release the package is for (the release
//! workflow uses Ubuntu 22.04). The icon cache and the desktop database are
//! refreshed by the triggers `hicolor-icon-theme` and `desktop-file-utils`
//! hold on their directories, so the package needs no scripts.
//!
//! The package adds rinchmon's apt repository: its source is a conffile
//! (`repo`), so dpkg keeps a version the user changed, replaces one they did
//! not on upgrade, and removes it on purge. Debian keeps apt sources for
//! packages named `*-apt-source`, so the package overrides lintian's
//! `package-installs-apt-sources`, saying why.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{
    DESCRIPTION, HOMEPAGE, MAINTAINER, REVISION, SUMMARY, Staged, VERSION, libs, package_version,
    read, repo, settle, wrap, write,
};
use crate::cmd;
use crate::dist::{LICENSES, PACKAGE, THIRD_PARTY, files_under};
use crate::error::{Error, io_at};

/// The Debian archive section a system monitor belongs to.
const SECTION: &str = "admin";

/// Makes the `.deb` and answers its path.
pub(crate) fn build(staged: &Staged<'_>) -> Result<PathBuf, Error> {
    // A source tree's layout, which `dpkg-shlibdeps` expects: the package's
    // files under `debian/<package>`, beside a `debian/control`.
    let root = staged.work.join("debian").join(PACKAGE);
    fs::create_dir_all(&root).map_err(io_at(&root))?;
    cmd::run(
        Command::new("cp")
            .arg("-a")
            .arg(staged.dir.join("."))
            .arg(&root),
    )?;

    let doc = root.join("usr/share/doc").join(PACKAGE);
    fs::create_dir_all(&doc).map_err(io_at(&doc))?;
    write(&doc.join("copyright"), &copyright(staged.root)?)?;
    let changelog = doc.join("changelog.Debian");
    write(&changelog, &changelog_entry(staged.epoch)?)?;
    cmd::run(Command::new("gzip").arg("-9n").arg(&changelog))?;
    let key = repo::read_key(&staged.root.join(repo::KEY))?;
    let conffiles = repo::deb_files(&key);
    for file in &conffiles {
        let path = under(&root, file.path);
        let dir = path.parent().unwrap_or(&root);
        fs::create_dir_all(dir).map_err(io_at(dir))?;
        write(&path, &file.text)?;
    }
    let overrides = root.join("usr/share/lintian/overrides");
    fs::create_dir_all(&overrides).map_err(io_at(&overrides))?;
    let conffile_paths: Vec<&str> = conffiles.iter().map(|file| file.path).collect();
    write(
        &overrides.join(PACKAGE),
        &lintian_overrides(&conffile_paths),
    )?;
    settle(&root, staged.epoch)?;
    // Counted before `DEBIAN` exists, which is not installed.
    let installed_kib = installed_size(&root)?;

    // `dpkg-shlibdeps` knows the package's files by the `DEBIAN` beside them.
    let debian = root.join("DEBIAN");
    fs::create_dir(&debian).map_err(io_at(&debian))?;
    let depends = shlibdeps(&root.join("usr/bin").join(PACKAGE), staged.work)?;
    let fields = Fields {
        arch: staged.arch.deb,
        installed_kib,
        depends: &depends,
    };
    write(&debian.join("control"), &control(&fields))?;
    write(&debian.join("conffiles"), &listed(&conffile_paths))?;
    write(&debian.join("md5sums"), &md5sums(&root, &conffile_paths)?)?;
    // `dpkg-deb` refuses a `DEBIAN` that a strict umask left unreadable.
    settle(&debian, staged.epoch)?;

    let version = format!("{}-{REVISION}", package_version(VERSION));
    let deb = staged
        .out
        .join(format!("{PACKAGE}_{version}_{}.deb", staged.arch.deb));
    cmd::run(
        Command::new("dpkg-deb")
            .env("SOURCE_DATE_EPOCH", staged.epoch.to_string())
            .args(["--root-owner-group", "-Zxz", "--build"])
            .arg(&root)
            .arg(&deb),
    )?;
    Ok(deb)
}

/// What the control file says that is found at build time.
#[derive(Debug)]
struct Fields<'a> {
    /// Debian's name for the architecture.
    arch: &'a str,
    /// The installed size, in KiB, as `dpkg-gencontrol` counts it.
    installed_kib: u64,
    /// The packages the linked libraries need, from `dpkg-shlibdeps`.
    depends: &'a str,
}

/// The control file.
fn control(fields: &Fields<'_>) -> String {
    let mut depends = vec![fields.depends.to_owned()];
    depends.extend(
        libs::packages(true, |l| l.deb)
            .into_iter()
            .map(str::to_owned),
    );
    // The icons go in its directories, and are found through its index.
    depends.push("hicolor-icon-theme".to_owned());
    let recommends = libs::packages(false, |l| l.deb).join(", ");
    let mut text = format!(
        "Package: {PACKAGE}\n\
         Version: {}-{REVISION}\n\
         Architecture: {}\n\
         Maintainer: {MAINTAINER}\n\
         Installed-Size: {}\n\
         Depends: {}\n\
         Recommends: {recommends}\n\
         Section: {SECTION}\n\
         Priority: optional\n\
         Homepage: {HOMEPAGE}\n\
         Description: {SUMMARY}\n",
        package_version(VERSION),
        fields.arch,
        fields.installed_kib,
        depends.join(", "),
    );
    let paragraphs: Vec<Vec<String>> = DESCRIPTION.iter().map(|p| wrap(p, 72)).collect();
    for (index, lines) in paragraphs.iter().enumerate() {
        if index > 0 {
            text.push_str(" .\n");
        }
        for line in lines {
            text.push(' ');
            text.push_str(line);
            text.push('\n');
        }
    }
    text
}

/// The machine-readable copyright file (DEP-5): MIT in full, and Apache
/// 2.0 by the copy every Debian system has.
fn copyright(root: &Path) -> Result<String, Error> {
    let mit = read(&root.join("LICENSE-MIT"))?;
    let holder = mit
        .lines()
        .find_map(|line| line.strip_prefix("Copyright (c) "))
        .ok_or_else(|| Error::Mismatch {
            what: "LICENSE-MIT's copyright line".to_owned(),
            expected: "Copyright (c) <year> <holder>".to_owned(),
            found: "none".to_owned(),
        })?;
    let mut text = format!(
        "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n\
         Upstream-Name: {PACKAGE}\n\
         Upstream-Contact: {MAINTAINER}\n\
         Source: {HOMEPAGE}\n\
         Comment: The binary is built from the Rust crates listed, with their\n \
         licences, in /usr/share/licenses/{PACKAGE}/{THIRD_PARTY}.\n \
         rinchmon's own licence files ({}) are installed beside it.\n\
         \n\
         Files: *\n\
         Copyright: {holder}\n\
         License: MIT or Apache-2.0\n\
         \n\
         License: MIT\n",
        LICENSES.join(", "),
    );
    // A blank line in a field's text is written as " ." (Debian Policy 5.6.13).
    for line in mit
        .lines()
        .skip_while(|line| !line.starts_with("Permission"))
    {
        text.push(' ');
        text.push_str(if line.is_empty() { "." } else { line });
        text.push('\n');
    }
    text.push_str(
        "\nLicense: Apache-2.0\n \
         On Debian systems, the complete text of the Apache License, Version 2.0,\n \
         can be found in /usr/share/common-licenses/Apache-2.0.\n",
    );
    Ok(text)
}

/// The Debian changelog's one entry, dated `epoch`.
fn changelog_entry(epoch: i64) -> Result<String, Error> {
    let date = jiff::Timestamp::from_second(epoch)
        .map_err(|_| Error::BadEpoch(epoch.to_string()))?
        .strftime("%a, %d %b %Y %H:%M:%S +0000");
    let version = package_version(VERSION);
    Ok(format!(
        "{PACKAGE} ({version}-{REVISION}) unstable; urgency=medium\n\n  \
         * Release {VERSION}: {HOMEPAGE}/releases/tag/v{VERSION}\n\n \
         -- {MAINTAINER}  {date}\n"
    ))
}

/// The packages the libraries `binary` links need, as `dpkg-shlibdeps`
/// finds them on this system. `binary` is under `tree/debian/<package>`.
fn shlibdeps(binary: &Path, tree: &Path) -> Result<String, Error> {
    // It reads the package's name from the source tree's control file.
    write(
        &tree.join("debian/control"),
        &format!("Source: {PACKAGE}\n\nPackage: {PACKAGE}\nArchitecture: any\n"),
    )?;
    let mut arg = std::ffi::OsString::from("-e");
    arg.push(binary);
    let output = cmd::output(
        Command::new("dpkg-shlibdeps")
            .current_dir(tree)
            .arg("-O")
            .arg(arg),
    )?;
    parse_shlibdeps(&output).ok_or(Error::Shlibdeps { output })
}

/// The dependencies in `dpkg-shlibdeps -O`'s output.
fn parse_shlibdeps(output: &str) -> Option<String> {
    output
        .lines()
        .find_map(|line| line.strip_prefix("shlibs:Depends="))
        .map(str::to_owned)
        .filter(|depends| !depends.is_empty())
}

/// `path`, absolute, as it is staged under `root`.
fn under(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim_start_matches('/'))
}

/// The package's lintian overrides. Debian keeps apt sources for packages
/// named `*-apt-source`, which a user installs to add a repository; this
/// one adds its own, so that a downloaded `.deb` brings later releases as
/// updates, as the owner chose (docs/packaging.md, "Repositories").
fn lintian_overrides(sources: &[&str]) -> String {
    let mut text = String::from(
        "# rinchmon adds its own apt repository, so that a downloaded .deb brings\n\
         # later releases as updates. It is a conffile, and the user's to change.\n",
    );
    for source in sources {
        text.push_str(PACKAGE);
        text.push_str(": package-installs-apt-sources [");
        text.push_str(source.trim_start_matches('/'));
        text.push_str("]\n");
    }
    text
}

/// `paths`, a line each, as the `conffiles` control file lists them.
fn listed(paths: &[&str]) -> String {
    let mut text = String::new();
    for path in paths {
        text.push_str(path);
        text.push('\n');
    }
    text
}

/// The `md5sums` control file: each file's MD5 and its path, which
/// `debsums` and `dpkg --verify` check an installed package against.
/// Conffiles are left out, as `dh_md5sums` leaves them: dpkg keeps their
/// sums itself, and the user may change them.
fn md5sums(root: &Path, conffiles: &[&str]) -> Result<String, Error> {
    let files: Vec<PathBuf> = files_under(root)?
        .into_iter()
        .filter(|path| !path.starts_with("DEBIAN"))
        .filter(|path| {
            !conffiles
                .iter()
                .any(|conffile| Path::new(conffile).strip_prefix("/") == Ok(path.as_path()))
        })
        .collect();
    cmd::output(
        Command::new("md5sum")
            .current_dir(root)
            .arg("--")
            .args(&files),
    )
}

/// The installed size in KiB, counted as `dpkg-gencontrol` does: each
/// file's size rounded up to a KiB, and one for each directory.
fn installed_size(root: &Path) -> Result<u64, Error> {
    let mut kib = 0;
    for relative in files_under(root)? {
        let path = root.join(relative);
        kib += fs::metadata(&path)
            .map_err(io_at(&path))?
            .len()
            .div_ceil(1024);
    }
    Ok(kib + count_dirs(root)?)
}

fn count_dirs(dir: &Path) -> Result<u64, Error> {
    let mut count = 0;
    for entry in fs::read_dir(dir).map_err(io_at(dir))? {
        let path = entry.map_err(io_at(dir))?.path();
        if fs::symlink_metadata(&path).map_err(io_at(&path))?.is_dir() {
            count += 1 + count_dirs(&path)?;
        }
    }
    Ok(count)
}

#[cfg(test)]
#[path = "deb_tests.rs"]
mod tests;
