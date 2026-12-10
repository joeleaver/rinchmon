use std::path::Path;

use super::*;

fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

fn find<'a>(disks: &'a [Disk], name: &str) -> &'a Disk {
    disks.iter().find(|d| d.stat.name == name).unwrap()
}

#[test]
fn reads_real_block_devices() {
    let mut reader = DiskReader::new(&fixture("desktop-32-threads"));
    let disks = reader.sample().unwrap();
    assert_eq!(disks.len(), 28);

    let nvme = find(disks, "nvme1n1");
    assert_eq!(nvme.kind, DiskKind::Disk);
    assert_eq!(
        nvme.model.as_deref(),
        Some("Micron MTFDKBA1T0TFH"),
        "trailing padding trimmed"
    );
    assert_eq!(nvme.size_bytes, Some(2_000_409_264 * 512));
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
    assert_eq!(partition.kind, DiskKind::Partition);
    assert_eq!(partition.model, None);
    assert_eq!(partition.stat.counters.in_flight, 3);

    let zram = find(disks, "zram0");
    assert_eq!(zram.kind, DiskKind::Virtual);
    assert_eq!(zram.stat.counters.in_flight, 20);
    assert_eq!(find(disks, "loop21").kind, DiskKind::Virtual);

    let whole: Vec<_> = disks
        .iter()
        .filter(|d| d.kind == DiskKind::Disk)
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

/// A tree with one line of diskstats and the given sysfs files.
fn tree(diskstats: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("proc")).unwrap();
    std::fs::write(root.path().join("proc/diskstats"), diskstats).unwrap();
    for (path, contents) in files {
        let path = root.path().join("sys/class/block").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    root
}

#[test]
fn devices_are_described_once_and_sized_every_sample() {
    let root = tree(
        " 179 0 mmcblk0 1 2 3 4 5 6 7 8 9 10 11\n 7 0 loop0 1 2 3 4 5 6 7 8 9 10 11\n",
        &[
            ("mmcblk0/size", "100\n"),
            ("mmcblk0/device/name", "SD32G\n"),
            ("loop0/size", "0\n"),
        ],
    );
    let mut reader = DiskReader::new(&Source::at(root.path()));
    let disks = reader.sample().unwrap();
    assert_eq!(disks[0].kind, DiskKind::Disk);
    assert_eq!(
        disks[0].model.as_deref(),
        Some("SD32G"),
        "mmc names its card"
    );
    assert_eq!(disks[1].size_bytes, Some(0));

    let block = root.path().join("sys/class/block");
    std::fs::write(block.join("loop0/size"), "8\n").unwrap();
    std::fs::remove_file(block.join("mmcblk0/device/name")).unwrap();
    let disks = reader.sample().unwrap();
    assert_eq!(disks[1].size_bytes, Some(4_096), "a file was attached");
    assert_eq!(disks[0].model.as_deref(), Some("SD32G"), "looked up once");
}

#[test]
fn a_device_that_appears_is_described_and_the_rest_kept() {
    let root = tree(
        "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n",
        &[("sda/device/model", "Disk A\n")],
    );
    let mut reader = DiskReader::new(&Source::at(root.path()));
    assert_eq!(reader.sample().unwrap()[0].size_bytes, None, "no size file");

    std::fs::remove_file(root.path().join("sys/class/block/sda/device/model")).unwrap();
    std::fs::write(
        root.path().join("proc/diskstats"),
        "8 16 sdb 1 2 3 4 5 6 7 8 9 10 11\n8 0 sda 9 2 3 4 5 6 7 8 9 10 11\n",
    )
    .unwrap();
    let disks = reader.sample().unwrap();
    assert_eq!(disks[0].stat.name, "sdb");
    assert_eq!(disks[0].kind, DiskKind::Virtual, "no device link");
    assert_eq!(disks[1].model.as_deref(), Some("Disk A"), "kept");
    assert_eq!(disks[1].stat.counters.reads, 9, "with new counters");
}

#[test]
fn a_new_device_under_an_old_name_is_described_again() {
    let root = tree(
        "7 0 loop0 1 2 3 4 5 6 7 8 9 10 11\n",
        &[("loop0/size", "0\n")],
    );
    let mut reader = DiskReader::new(&Source::at(root.path()));
    assert_eq!(reader.sample().unwrap()[0].kind, DiskKind::Virtual);
    std::fs::write(
        root.path().join("proc/diskstats"),
        "8 0 loop0 1 2 3 4 5 6 7 8 9 10 11\n",
    )
    .unwrap();
    std::fs::write(root.path().join("sys/class/block/loop0/partition"), "1\n").unwrap();
    assert_eq!(reader.sample().unwrap()[0].kind, DiskKind::Partition);
}

#[test]
fn a_missing_diskstats_is_a_read_error() {
    let root = tempfile::tempdir().unwrap();
    let mut reader = DiskReader::new(&Source::at(root.path()));
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
}

#[test]
fn a_slash_in_a_name_is_a_bang_in_sysfs() {
    let root = tree(
        "104 0 cciss/c0d0 1 2 3 4 5 6 7 8 9 10 11\n",
        &[
            ("cciss!c0d0/size", "16\n"),
            ("cciss!c0d0/device/model", "LOGICAL VOLUME\n"),
        ],
    );
    let mut reader = DiskReader::new(&Source::at(root.path()));
    let disk = &reader.sample().unwrap()[0];
    assert_eq!(disk.stat.name, "cciss/c0d0");
    assert_eq!(disk.kind, DiskKind::Disk);
    assert_eq!(disk.size_bytes, Some(8_192));
}
