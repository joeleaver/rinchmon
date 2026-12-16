use std::io::ErrorKind;

use super::*;
use crate::test_support::{desktop, scratch, write};

const A_DIRECTORY: Unavailable = Unavailable::Unreadable(ErrorKind::IsADirectory);

fn model(disk: &Disk) -> Option<&str> {
    disk.model.as_ref().map(|model| model.as_deref().unwrap())
}

fn find<'a>(disks: &'a [Disk], name: &str) -> &'a Disk {
    disks.iter().find(|d| d.stat.name == name).unwrap()
}

#[test]
fn reads_real_block_devices() {
    let mut reader = DiskReader::new(&desktop());
    let disks = reader.sample().unwrap();
    assert_eq!(disks.len(), 28);
    for disk in disks {
        assert!(disk.kind.is_ok() && disk.size_bytes.is_ok(), "{disk:?}");
        assert!(!matches!(disk.model, Some(Err(_))), "{disk:?}");
    }

    let nvme = find(disks, "nvme1n1");
    assert_eq!(nvme.kind, Ok(DiskKind::Disk));
    assert_eq!(
        model(nvme),
        Some("Micron MTFDKBA1T0TFH"),
        "trailing padding trimmed"
    );
    assert_eq!(nvme.size_bytes, Ok(2_000_409_264 * 512));
    assert_eq!((nvme.stat.major, nvme.stat.minor), (259, 1));
    assert_eq!(
        nvme.stat.counters,
        DiskCounters {
            reads: 21_873_533,
            read_bytes: 2_758_558_421 * 512,
            read_ms: 9_552_505,
            writes: 15_045_613,
            written_bytes: 1_417_689_253 * 512,
            write_ms: 45_412_283,
            in_flight: 0,
            io_ms: 3_326_119,
            weighted_io_ms: 55_170_313,
        }
    );

    let partition = find(disks, "nvme0n1p2");
    assert_eq!(partition.kind, Ok(DiskKind::Partition));
    assert_eq!(partition.model, None);
    assert_eq!(partition.stat.counters.in_flight, 3);

    let zram = find(disks, "zram0");
    assert_eq!(zram.kind, Ok(DiskKind::Virtual));
    assert_eq!(zram.stat.counters.in_flight, 20);
    assert_eq!(find(disks, "loop21").kind, Ok(DiskKind::Virtual));

    let whole: Vec<_> = disks
        .iter()
        .filter(|d| d.kind == Ok(DiskKind::Disk))
        .map(|d| d.stat.name.as_str())
        .collect();
    assert_eq!(whole, ["nvme0n1", "nvme1n1"]);
}

#[test]
fn rates_come_from_two_samples() {
    let earlier = DiskCounters {
        reads: 100,
        read_bytes: 1_000_000,
        writes: 10,
        written_bytes: 4_096,
        io_ms: 1_000,
        weighted_io_ms: 2_000,
        ..DiskCounters::default()
    };
    let later = DiskCounters {
        reads: 300,
        read_bytes: 3_000_000,
        writes: 10,
        written_bytes: 4_096,
        io_ms: 1_250,
        weighted_io_ms: 3_000,
        ..DiskCounters::default()
    };
    let rates = later.rates_since(&earlier, Duration::from_millis(500));
    assert!((rates.read_bytes_per_sec - 4_000_000.0).abs() < 1e-6);
    assert!((rates.reads_per_sec - 400.0).abs() < 1e-9);
    assert!(rates.written_bytes_per_sec.abs() < f64::EPSILON);
    assert!((rates.utilisation - 0.5).abs() < 1e-6);
    assert!((rates.queue_depth - 2.0).abs() < 1e-6);
}

#[test]
fn a_restarted_device_has_no_negative_rates() {
    let earlier = DiskCounters {
        read_bytes: 5_000,
        io_ms: 900,
        ..DiskCounters::default()
    };
    let rates = DiskCounters::default().rates_since(&earlier, Duration::from_secs(1));
    assert_eq!(rates, DiskRates::default());
    let none = earlier.rates_since(&DiskCounters::default(), Duration::ZERO);
    assert_eq!(none, DiskRates::default());
}

#[test]
fn a_second_parse_reuses_and_trims_the_list() {
    let mut stats = Vec::new();
    let line = |name: &str| format!("8 0 {name} 1 2 3 4 5 6 7 8 9 10 11\n");
    parse_diskstats(&(line("sda") + &line("sda1")), &mut stats).unwrap();
    parse_diskstats(&line("sdb"), &mut stats).unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].name, "sdb");
    assert_eq!(stats[0].counters.read_bytes, 3 * 512);
    assert_eq!(stats[0].counters.weighted_io_ms, 11);
}

#[test]
fn old_kernels_without_discard_fields_parse() {
    let mut stats = Vec::new();
    parse_diskstats("   8       0 sda 1 2 3 4 5 6 7 8 9 10 11\n\n", &mut stats).unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].counters.io_ms, 10);
}

#[test]
fn a_short_line_is_an_error() {
    let mut stats = Vec::new();
    let error = parse_diskstats(
        "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n8 1 sda1 1 2 3\n",
        &mut stats,
    )
    .unwrap_err();
    assert_eq!(error.line, 2);
    assert!(parse_diskstats("8 0\n", &mut stats).is_err());
    assert!(parse_diskstats("x 0 sda 1 2 3 4 5 6 7 8 9 10 11\n", &mut stats).is_err());
}

/// A tree with the given diskstats and sysfs files, and a reader of it.
fn tree(diskstats: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, DiskReader) {
    let (root, source) = scratch();
    write(&root, "proc/diskstats", diskstats);
    for (path, contents) in files {
        write(&root, &format!("sys/class/block/{path}"), contents);
    }
    (root, DiskReader::new(&source))
}

#[test]
fn devices_are_described_once_and_sized_every_sample() {
    let (root, mut reader) = tree(
        " 179 0 mmcblk0 1 2 3 4 5 6 7 8 9 10 11\n 7 0 loop0 1 2 3 4 5 6 7 8 9 10 11\n",
        &[
            ("mmcblk0/size", "100\n"),
            ("mmcblk0/device/name", "SD32G\n"),
            ("loop0/size", "0\n"),
        ],
    );
    let disks = reader.sample().unwrap();
    assert_eq!(disks[0].kind, Ok(DiskKind::Disk));
    assert_eq!(model(&disks[0]), Some("SD32G"), "mmc names its card");
    assert_eq!(disks[1].size_bytes, Ok(0));

    let block = root.path().join("sys/class/block");
    std::fs::write(block.join("loop0/size"), "8\n").unwrap();
    std::fs::remove_file(block.join("mmcblk0/device/name")).unwrap();
    let disks = reader.sample().unwrap();
    assert_eq!(disks[1].size_bytes, Ok(4_096), "a file was attached");
    assert_eq!(model(&disks[0]), Some("SD32G"), "looked up once");
}

#[test]
fn a_device_that_appears_is_described_and_the_rest_kept() {
    let (root, mut reader) = tree(
        "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n",
        &[("sda/device/model", "Disk A\n")],
    );
    let sda = &reader.sample().unwrap()[0];
    assert_eq!(
        sda.size_bytes,
        Err(Unavailable::Unreadable(ErrorKind::NotFound)),
        "no size file"
    );
    let handle = sda.handle;

    std::fs::remove_file(root.path().join("sys/class/block/sda/device/model")).unwrap();
    std::fs::write(
        root.path().join("proc/diskstats"),
        "8 16 sdb 1 2 3 4 5 6 7 8 9 10 11\n8 0 sda 9 2 3 4 5 6 7 8 9 10 11\n",
    )
    .unwrap();
    let disks = reader.sample().unwrap();
    assert_eq!(disks[0].stat.name, "sdb");
    assert_eq!(disks[0].kind, Ok(DiskKind::Virtual), "no device link");
    assert_eq!(model(&disks[1]), Some("Disk A"), "kept");
    assert_eq!(disks[1].stat.counters.reads, 9, "with new counters");
    assert_eq!(disks[1].handle, handle, "and its handle, at another index");
    assert_ne!(disks[0].handle, handle, "a new device has its own");
}

#[test]
fn a_new_device_under_an_old_name_is_described_again() {
    let (root, mut reader) = tree(
        "7 0 loop0 1 2 3 4 5 6 7 8 9 10 11\n",
        &[("loop0/size", "0\n")],
    );
    let loop0 = &reader.sample().unwrap()[0];
    assert_eq!(loop0.kind, Ok(DiskKind::Virtual));
    let handle = loop0.handle;
    std::fs::write(
        root.path().join("proc/diskstats"),
        "8 0 loop0 1 2 3 4 5 6 7 8 9 10 11\n",
    )
    .unwrap();
    std::fs::write(root.path().join("sys/class/block/loop0/partition"), "1\n").unwrap();
    let loop0 = &reader.sample().unwrap()[0];
    assert_eq!(loop0.kind, Ok(DiskKind::Partition));
    assert_ne!(loop0.handle, handle, "another device, so another handle");
}

#[test]
fn a_missing_diskstats_is_a_read_error() {
    let (_root, source) = scratch();
    let mut reader = DiskReader::new(&source);
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
}

#[test]
fn a_slash_in_a_name_is_a_bang_in_sysfs() {
    let (_root, mut reader) = tree(
        "104 0 cciss/c0d0 1 2 3 4 5 6 7 8 9 10 11\n",
        &[
            ("cciss!c0d0/size", "16\n"),
            ("cciss!c0d0/device/model", "LOGICAL VOLUME\n"),
        ],
    );
    let disk = &reader.sample().unwrap()[0];
    assert_eq!(disk.stat.name, "cciss/c0d0");
    assert_eq!(disk.kind, Ok(DiskKind::Disk));
    assert_eq!(disk.size_bytes, Ok(8_192));
}

#[test]
fn a_garbled_size_is_unavailable_and_the_rest_are_read() {
    let (root, mut reader) = tree(
        "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n8 16 sdb 1 2 3 4 5 6 7 8 9 10 11\n",
        &[("sda/size", "big\n"), ("sdb/size", "8\n")],
    );
    let disks = reader.sample().unwrap();
    assert_eq!(disks[0].size_bytes, Err(Unavailable::Malformed { line: 1 }));
    assert_eq!(disks[0].stat.counters.reads, 1, "its counters are read");
    assert_eq!(disks[1].size_bytes, Ok(4_096));

    write(&root, "sys/class/block/sda/size", "2\n");
    let disks = reader.sample().unwrap();
    assert_eq!(disks[0].size_bytes, Ok(1_024), "mended, it reads again");
}

#[test]
fn an_unreadable_model_or_kind_is_unavailable_and_the_rest_are_read() {
    let (_root, mut reader) = tree(
        "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n8 16 sdb 1 2 3 4 5 6 7 8 9 10 11\n",
        &[
            ("sda/size", "8\n"),
            ("sda/device/model/x", ""),
            ("sdb", "not a directory\n"),
        ],
    );
    let disks = reader.sample().unwrap();
    assert_eq!(disks[0].kind, Ok(DiskKind::Disk));
    assert_eq!(disks[0].model, Some(Err(A_DIRECTORY)));
    assert_eq!(disks[0].size_bytes, Ok(4_096));
    let not_a_directory = Unavailable::Unreadable(ErrorKind::NotADirectory);
    assert_eq!(disks[1].kind, Err(not_a_directory));
    assert_eq!(disks[1].model, None);
    assert_eq!(disks[1].size_bytes, Err(not_a_directory));
    assert_eq!(disks[1].stat.counters.reads, 1, "its counters are read");
}

#[test]
fn a_hidden_multipath_path_is_not_a_disk_the_user_sees() {
    // A namespace reached through two controllers under native multipath:
    // the multipath disk, and its two hidden paths, all in diskstats.
    let (_root, mut reader) = tree(
        " 259 0 nvme0n1 1 2 3 4 5 6 7 8 9 10 11\n \
         259 1 nvme0c0n1 1 2 3 4 5 6 7 8 9 10 11\n \
         259 2 nvme0c1n1 1 2 3 4 5 6 7 8 9 10 11\n",
        &[
            ("nvme0n1/size", "100\n"),
            ("nvme0n1/hidden", "0\n"),
            ("nvme0n1/device/model", "Shared NVMe\n"),
            ("nvme0c0n1/size", "100\n"),
            ("nvme0c0n1/hidden", "1\n"),
            ("nvme0c0n1/device/model", "Shared NVMe\n"),
            ("nvme0c1n1/size", "100\n"),
            ("nvme0c1n1/hidden", "1\n"),
            ("nvme0c1n1/device/model", "Shared NVMe\n"),
        ],
    );
    let disks = reader.sample().unwrap();
    assert_eq!(find(disks, "nvme0n1").kind, Ok(DiskKind::Disk));
    for path in ["nvme0c0n1", "nvme0c1n1"] {
        let disk = find(disks, path);
        assert_eq!(disk.kind, Ok(DiskKind::Hidden), "{path}");
        assert_eq!(disk.model, None, "{path}");
        assert_eq!(disk.identity, Identity::default(), "{path}");
    }
}
