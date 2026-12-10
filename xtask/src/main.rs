//! Repository tasks for rinchmon, run as `cargo xtask <task>`.
//!
//! Tasks:
//!
//! - `check-file-sizes`: fails if a Rust source file is too long.

mod file_sizes;

use std::env;
use std::io;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask check-file-sizes";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [task] if task == "check-file-sizes" => check_file_sizes(),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn check_file_sizes() -> ExitCode {
    // This crate sits directly under the workspace root.
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    match file_sizes::check(root, &mut io::stdout().lock()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("check-file-sizes: {error}");
            ExitCode::FAILURE
        }
    }
}
