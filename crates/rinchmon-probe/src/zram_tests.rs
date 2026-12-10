use super::*;
use crate::test_support::{desktop, scratch, write};

fn stats(original: u64, compressed: u64, memory_used: u64) -> ZramStats {
    ZramStats {
        original,
        compressed,
        memory_used,
    }
}

#[test]
fn reads_a_real_zram_device() {
    let mut reader = ZramReader::new(&desktop());
    assert_eq!(
        reader.sample().unwrap(),
        [ZramDevice {
            name: "zram0".to_owned(),
            stats: Ok(stats(15_474_147_328, 3_965_927_041, 4_163_956_736)),
        }]
    );
}

#[test]
fn devices_are_found_in_numeric_order_among_other_disks() {
    let (dir, source) = scratch();
    write(&dir, "sys/block/zram10/mm_stat", "10 5 6 0 0 0 0\n");
    write(&dir, "sys/block/zram2/mm_stat", "4096 1024 2048\n");
    write(&dir, "sys/block/nvme0n1/stat", "0\n");
    write(&dir, "sys/block/zramfoo/mm_stat", "1 1 1\n");
    let mut reader = ZramReader::new(&source);
    let devices = reader.sample().unwrap();
    let names: Vec<_> = devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["zram2", "zram10"]);
    assert_eq!(devices[0].stats, Ok(stats(4096, 1024, 2048)));
    assert_eq!(devices[1].stats, Ok(stats(10, 5, 6)));
}

#[test]
fn no_block_directory_is_no_devices() {
    let (_dir, source) = scratch();
    assert_eq!(ZramReader::new(&source).sample().unwrap(), []);
}

#[test]
fn a_removed_device_is_dropped_and_a_new_one_waits_for_rescan() {
    let (dir, source) = scratch();
    write(&dir, "sys/block/zram0/mm_stat", "1 1 1\n");
    write(&dir, "sys/block/zram1/mm_stat", "2 2 2\n");
    let mut reader = ZramReader::new(&source);
    assert_eq!(reader.sample().unwrap().len(), 2);

    std::fs::remove_dir_all(dir.path().join("sys/block/zram0")).unwrap();
    let devices = reader.sample().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "zram1");

    write(&dir, "sys/block/zram3/mm_stat", "3 3 3\n");
    assert_eq!(reader.sample().unwrap().len(), 1, "not seen until rescan");
    reader.rescan().unwrap();
    assert_eq!(reader.sample().unwrap().len(), 2);
}

#[test]
fn a_short_mm_stat_is_an_error() {
    let mut into = ZramStats::default();
    assert_eq!(
        parse_mm_stat("1 2\n", &mut into),
        Err(ParseError::new(1, "`mem_used_total` is missing"))
    );
    assert_eq!(
        parse_mm_stat("1 x 3\n", &mut into),
        Err(ParseError::new(
            1,
            "`compr_data_size` is not a count: \"x\""
        ))
    );
}

#[test]
fn each_device_fails_on_its_own() {
    let (dir, source) = scratch();
    write(&dir, "sys/block/zram0/mm_stat", "nothing\n");
    write(&dir, "sys/block/zram1/mm_stat", "1 2 3\n");
    write(&dir, "sys/block/zram2/disksize", "0\n");
    let mut reader = ZramReader::new(&source);
    let devices = reader.sample().unwrap();
    assert_eq!(devices.len(), 3);
    assert_eq!(devices[0].stats, Err(Unavailable::Malformed { line: 1 }));
    assert_eq!(devices[1].stats, Ok(stats(1, 2, 3)));
    assert_eq!(
        devices[2].stats,
        Err(Unavailable::Unreadable(ErrorKind::NotFound)),
        "a device without mm_stat is kept"
    );

    write(&dir, "sys/block/zram3/mm_stat", "4 5 6\n");
    assert_eq!(
        reader.sample().unwrap().len(),
        3,
        "a device without mm_stat does not make every sample rescan"
    );
}

#[test]
fn the_ratio_is_original_over_memory_used() {
    assert_eq!(stats(0, 0, 0).ratio(), None);
    let ratio = stats(4096, 1000, 1024).ratio().unwrap();
    assert!((ratio - 4.0).abs() < 1e-12);
}
