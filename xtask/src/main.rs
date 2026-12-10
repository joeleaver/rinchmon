//! Repository tasks for rinchmon, run as `cargo xtask <task>`.
//!
//! Tasks:
//!
//! - `check-file-sizes`: fails if a Rust source file is too long.

mod file_sizes;

use std::env;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask check-file-sizes";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [task] if task == "check-file-sizes" => {
            // This crate sits directly under the workspace root.
            let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
            ExitCode::from(check_file_sizes(root, &mut io::stdout().lock()))
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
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
    use std::fs;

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
