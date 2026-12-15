//! Repository tasks for rinchmon, run as `cargo xtask <task>`.
//!
//! Tasks:
//!
//! - `check-file-sizes`: fails if a Rust source file is too long.
//! - `dist`: builds the release binary and installs rinchmon's one install
//!   layout into a staging directory ([`dist`]).
//! - `package`: makes the `.deb`, `.rpm` and tarball from that layout
//!   ([`package`]).
//! - `check-release`: fails unless a tag and everything that names the
//!   version agree ([`release`]).
//! - `repo-files`: writes the package repository's config files, as its
//!   site serves them ([`package::repo`]).
//!
//! `docs/packaging.md` says how they fit together.

mod cli;
mod cmd;
mod dist;
mod error;
mod file_sizes;
mod package;
mod release;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cli::Task;
use error::{Error, io_at};

fn main() -> ExitCode {
    let task = match cli::parse(env::args_os().skip(1).collect()) {
        Ok(task) => task,
        Err(problem) => {
            eprintln!("{problem}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    // This crate sits directly under the workspace root.
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    let result = match task {
        Task::CheckFileSizes => {
            return ExitCode::from(check_file_sizes(root, &mut io::stdout().lock()));
        }
        Task::Dist { prefix, destdir } => dist_task(root, prefix, destdir),
        Task::Package { out, formats } => package_task(root, out, &formats),
        Task::CheckRelease { tag } => {
            release::check(root, &tag).map(|()| println!("{tag} is ready to package"))
        }
        Task::RepoFiles { out, key } => {
            let key = key.unwrap_or_else(|| root.join(package::repo::KEY));
            package::repo::write_site_files(&key, &out).map(|written| {
                for path in written {
                    println!("{}", path.display());
                }
            })
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `dist`: builds, and installs the layout at `prefix` (`/usr` if not
/// given) into `destdir` (`target/stage`, emptied first, if not given).
fn dist_task(root: &Path, prefix: Option<PathBuf>, destdir: Option<PathBuf>) -> Result<(), Error> {
    let prefix = prefix.unwrap_or_else(|| PathBuf::from("/usr"));
    let destdir = if let Some(destdir) = destdir {
        std::path::absolute(&destdir).map_err(io_at(&destdir))?
    } else {
        // The default staging directory is this task's alone: start it
        // afresh, so nothing from an earlier layout stays in it.
        let stage = dist::target_dir(root)?.join("stage");
        if stage.exists() {
            fs::remove_dir_all(&stage).map_err(io_at(&stage))?;
        }
        stage
    };
    let built = dist::build(root)?;
    let layout = dist::Layout {
        prefix: &prefix,
        destdir: &destdir,
    };
    let files = dist::install(root, &built, layout)?;
    println!(
        "installed {} files under {}",
        files.len(),
        destdir.display()
    );
    Ok(())
}

/// `package`: makes `formats` in `out` (`target/packages` if not given).
fn package_task(
    root: &Path,
    out: Option<PathBuf>,
    formats: &[package::Format],
) -> Result<(), Error> {
    // Absolute, as the tools the formats are made with run elsewhere.
    let out = match out {
        Some(out) => std::path::absolute(&out).map_err(io_at(&out))?,
        None => dist::target_dir(root)?.join("packages"),
    };
    for written in package::run(root, &out, formats)? {
        println!("{}", written.display());
    }
    Ok(())
}

/// Runs the check on the tree at `root` and returns the exit status: 0 only
/// if the whole tree was read and nothing in it is over the limit.
fn check_file_sizes(root: &Path, report: &mut impl Write) -> u8 {
    match file_sizes::check(root, report) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(error) => {
            eprintln!("check-file-sizes: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exit_status_is_zero_only_for_a_tree_that_passes() {
        let tree = tempfile::tempdir().expect("create a temporary directory");
        let status = |root: &Path| check_file_sizes(root, &mut Vec::new());
        assert_eq!(status(tree.path()), 0);

        let long = "\n".repeat(file_sizes::MAX_LINES + 1);
        fs::write(tree.path().join("long.rs"), long).expect("write file");
        assert_eq!(status(tree.path()), 1);

        assert_eq!(status(&tree.path().join("missing")), 1);
    }
}
