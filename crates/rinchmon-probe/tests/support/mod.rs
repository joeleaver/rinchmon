//! The fixture machines the integration tests share: whole systems, each
//! complete enough for every reader, the sampler and the window to run on.

use std::path::Path;

use rinchmon_probe::Source;

/// Every whole fixture machine, by its directory under `tests/fixtures/`.
/// The window's tests run on the same machines
/// (`crates/rinchmon/tests/machines.rs`).
pub(crate) const MACHINES: [&str; 4] = [
    "desktop-32-threads",
    "vm-2-threads",
    "arm-board-openrc",
    "server-lvm-raid-luks",
];

/// The fixture machine `name`.
pub(crate) fn machine(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}
