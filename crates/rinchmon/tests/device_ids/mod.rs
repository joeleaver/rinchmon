//! The probe's `doc-device-ids` fixture, and `mon0`: a monitor-mode
//! interface on `wlp2s0`'s device, with its address, that makes two
//! interfaces share a place (`iw dev wlp2s0 interface add mon0 type
//! monitor`). For the tests of a key that moves tier while its device
//! stays, and of a saved name that finds neither.

use std::fmt::Write as _;
use std::path::Path;

/// The probe's fixture, beside the desktop's, of a machine with one device
/// of each kind of id, `wlp2s0` among them: a Wi-Fi interface with a
/// random address, told apart by its place.
pub(crate) const DEVICE_IDS: &str = "doc-device-ids";

/// `wlp2s0`'s device, under `sys/devices`.
const PHY: &str = "pci0000:00/0000:00:1c.0/0000:02:00.0";

/// Adds `mon0` to the copied fixture at `root`: `wlp2s0`'s device and
/// address, assigned as `wlp2s0`'s is, and counters of its own.
pub(crate) fn add_monitor(root: &Path) {
    let dir = root.join("sys/class/net/mon0");
    std::fs::create_dir_all(&dir).unwrap_or_else(|error| panic!("mon0's directory: {error}"));
    std::os::unix::fs::symlink(format!("../../../devices/{PHY}"), dir.join("device"))
        .unwrap_or_else(|error| panic!("mon0's device link: {error}"));
    let wlp2s0 = root.join("sys/class/net/wlp2s0");
    for file in ["type", "addr_assign_type", "address"] {
        std::fs::copy(wlp2s0.join(file), dir.join(file))
            .unwrap_or_else(|error| panic!("one of wlp2s0's attributes: {error}"));
    }
    std::fs::write(dir.join("ifindex"), "9\n")
        .unwrap_or_else(|error| panic!("mon0's index: {error}"));
    std::fs::write(dir.join("operstate"), "up\n")
        .unwrap_or_else(|error| panic!("mon0's state: {error}"));
}

/// `/proc/net/dev`'s text `base`, with `mon0` listed when `monitor`, and
/// each interface's received bytes counted up to `round`.
pub(crate) fn net_dev(base: &str, monitor: bool, round: u64) -> String {
    let mut text = String::new();
    for line in base.lines() {
        match line.split_once(':') {
            Some((name, _)) if !name.contains('|') => {
                let bytes = 1_000 + round * 4_096;
                writeln!(text, "{name}: {bytes} 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0")
                    .unwrap_or_else(|error| panic!("a line written: {error}"));
            }
            _ => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    if monitor {
        writeln!(
            text,
            "  mon0: {} 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0",
            round * 1_024
        )
        .unwrap_or_else(|error| panic!("mon0's line written: {error}"));
    }
    text
}
