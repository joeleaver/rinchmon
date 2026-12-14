//! The tarball: the staged layout under one top directory,
//! `rinchmon-<version>-<arch>-linux/usr/…`, which the Arch `-bin` package
//! and anyone packaging the build themselves start from.

use std::path::PathBuf;
use std::process::Command;

use super::Staged;
use crate::cmd;
use crate::error::Error;

/// Makes the `.tar.gz` and answers its path. Files are in name order,
/// owned by root and stamped with the commit's time, and gzip leaves its
/// own time out, so builds of one commit match byte for byte.
pub(crate) fn build(staged: &Staged<'_>) -> Result<PathBuf, Error> {
    let tarball = staged.out.join(format!("{}.tar.gz", staged.name));
    let parent = staged.dir.parent().unwrap_or(staged.dir);
    cmd::run(
        Command::new("tar")
            .args([
                "--sort=name",
                "--owner=0",
                "--group=0",
                "--numeric-owner",
                "--format=gnu",
            ])
            .arg(format!("--mtime=@{}", staged.epoch))
            .arg("--use-compress-program=gzip -9n")
            .arg("--create")
            .arg("--file")
            .arg(&tarball)
            .arg("--directory")
            .arg(parent)
            .arg(staged.name),
    )?;
    Ok(tarball)
}
