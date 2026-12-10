use super::*;
use crate::test_support::{desktop, scratch, write};

const HEADER: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

fn parse(text: &str) -> Result<Vec<SwapDevice>, ParseError> {
    let mut devices = Vec::new();
    parse_swaps(text, &mut devices).map(|()| devices)
}

fn device(path: &str, kind: SwapKind, size: u64, used: u64, priority: i32) -> SwapDevice {
    SwapDevice {
        path: path.to_owned(),
        kind,
        size: size * 1024,
        used: used * 1024,
        priority,
    }
}

#[test]
fn reads_real_swaps() {
    let mut reader = SwapsReader::new(&desktop());
    assert_eq!(
        reader.sample().unwrap(),
        [
            device("/swapfile", SwapKind::File, 8_388_604, 7_115_600, -1),
            device(
                "/dev/zram0",
                SwapKind::Partition,
                15_989_244,
                15_600_452,
                100
            ),
        ]
    );
}

#[test]
fn no_swap_is_no_devices() {
    assert_eq!(parse(HEADER).unwrap(), []);
    assert_eq!(parse("").unwrap(), []);
}

#[test]
fn escaped_paths_are_decoded() {
    let text = format!("{HEADER}/mnt/my\\040swap\\134file file 4 0 -2\n");
    assert_eq!(
        parse(&text).unwrap(),
        [device("/mnt/my swap\\file", SwapKind::File, 4, 0, -2)]
    );
}

#[test]
fn a_second_parse_reuses_and_trims_the_list() {
    let mut devices = Vec::new();
    parse_swaps(
        &format!("{HEADER}/dev/sda2 partition 8 1 -2\n/swapfile file 4 2 -3\n"),
        &mut devices,
    )
    .unwrap();
    let storage = devices[0].path.as_ptr();
    parse_swaps(
        &format!("{HEADER}/dev/sdb1 partition 16 0 5\n"),
        &mut devices,
    )
    .unwrap();
    assert_eq!(
        devices,
        [device("/dev/sdb1", SwapKind::Partition, 16, 0, 5)]
    );
    assert_eq!(
        devices[0].path.as_ptr(),
        storage,
        "the path's storage is reused"
    );
}

#[test]
fn malformed_lines_name_their_line() {
    let cases = [
        ("/dev/sda2 disk 8 1 -2", "unknown type \"disk\""),
        ("/dev/sda2", "`type` is missing"),
        ("/dev/sda2 partition x 1 -2", "`size` is not a count: \"x\""),
        ("/dev/sda2 partition 8", "`used` is missing"),
        ("/dev/sda2 partition 8 1", "`priority` is missing"),
        (
            "/dev/sda2 partition 8 1 high",
            "`priority` is not a number: \"high\"",
        ),
        ("/bad\\04 file 8 1 -2", "bad escape in \"/bad\\\\04\""),
        ("/bad\\400 file 8 1 -2", "bad escape in \"/bad\\\\400\""),
        ("/bad\\+12 file 8 1 -2", "bad escape in \"/bad\\\\+12\""),
    ];
    for (line, message) in cases {
        let text = format!("{HEADER}{line}\n");
        assert_eq!(parse(&text), Err(ParseError::new(2, message)), "{line:?}");
    }
}

#[test]
fn a_reader_error_names_the_file() {
    let (dir, source) = scratch();
    write(&dir, "proc/swaps", "/x nonsense\n");
    let error = SwapsReader::new(&source).sample().unwrap_err();
    assert!(
        matches!(&error, ProbeError::Parse { path, .. } if path.ends_with("proc/swaps")),
        "{error}"
    );
}
