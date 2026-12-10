use super::*;
use crate::test_support::{desktop, scratch, write};

const KIB: u64 = 1024;

/// A minimal `/proc/meminfo` with every key a kernel always writes.
const REQUIRED: &str = "\
MemTotal: 100 kB
MemFree: 10 kB
MemAvailable: 60 kB
Buffers: 1 kB
Cached: 40 kB
SwapCached: 2 kB
Active: 30 kB
Inactive: 20 kB
Active(anon): 18 kB
Inactive(anon): 7 kB
Active(file): 12 kB
Inactive(file): 13 kB
Dirty: 3 kB
Writeback: 0 kB
AnonPages: 25 kB
Mapped: 5 kB
Shmem: 4 kB
Slab: 9 kB
SReclaimable: 6 kB
SUnreclaim: 3 kB
KernelStack: 1 kB
PageTables: 2 kB
SwapTotal: 50 kB
SwapFree: 20 kB
";

fn parse(text: &str) -> Result<MemInfo, ParseError> {
    let mut info = MemInfo::default();
    parse_meminfo(text, &mut info).map(|()| info)
}

#[test]
fn reads_a_real_meminfo() {
    let mut reader = MemInfoReader::new(&desktop());
    let info = *reader.sample().unwrap();
    assert_eq!(
        info,
        MemInfo {
            total: 31_978_932 * KIB,
            free: 3_242_256 * KIB,
            available: 8_094_868 * KIB,
            buffers: 4 * KIB,
            cached: 6_086_076 * KIB,
            swap_cached: 14_800 * KIB,
            active: 8_790_232 * KIB,
            inactive: 8_833_932 * KIB,
            active_anon: 6_681_264 * KIB,
            inactive_anon: 4_884_304 * KIB,
            active_file: 2_108_968 * KIB,
            inactive_file: 3_949_628 * KIB,
            dirty: 27_380 * KIB,
            writeback: 188 * KIB,
            anon_pages: 11_532_428 * KIB,
            mapped: 1_626_212 * KIB,
            shmem: 25_064 * KIB,
            slab: 2_490_904 * KIB,
            slab_reclaimable: 1_301_448 * KIB,
            slab_unreclaimable: 1_189_456 * KIB,
            kernel_stack: 202_864 * KIB,
            page_tables: 666_792 * KIB,
            swap_total: 24_377_848 * KIB,
            swap_free: 1_661_256 * KIB,
            zswap: Some(Zswap { pool: 0, stored: 0 }),
            huge_pages: Some(HugePages {
                total: 0,
                free: 0,
                reserved: 0,
                surplus: 0,
                page_size: 2048 * KIB,
            }),
        }
    );
    assert_eq!(info.used(), (31_978_932 - 8_094_868) * KIB);
    assert_eq!(info.swap_used(), (24_377_848 - 1_661_256) * KIB);
}

#[test]
fn optional_groups_are_absent_when_the_kernel_lacks_them() {
    let info = parse(REQUIRED).unwrap();
    assert_eq!(info.zswap, None);
    assert_eq!(info.huge_pages, None);
    assert_eq!(info.total, 100 * KIB);
    assert_eq!(info.swap_free, 20 * KIB);
}

#[test]
fn unknown_keys_are_ignored() {
    let text = format!("{REQUIRED}SomeFutureKey: 12345 kB\nAnotherOne: 7\n");
    assert_eq!(parse(&text).unwrap(), parse(REQUIRED).unwrap());
}

#[test]
fn optional_groups_are_read_when_present() {
    let text = format!(
        "{REQUIRED}Zswap: 8 kB\nZswapped: 32 kB\nHugePages_Total: 4\nHugePages_Free: 3\n\
         HugePages_Rsvd: 1\nHugePages_Surp: 0\nHugepagesize: 2048 kB\n"
    );
    let info = parse(&text).unwrap();
    assert_eq!(
        info.zswap,
        Some(Zswap {
            pool: 8 * KIB,
            stored: 32 * KIB
        })
    );
    assert_eq!(
        info.huge_pages,
        Some(HugePages {
            total: 4,
            free: 3,
            reserved: 1,
            surplus: 0,
            page_size: 2 * 1024 * KIB,
        })
    );
}

#[test]
fn a_missing_required_key_is_named() {
    let text = REQUIRED.replace("Shmem: 4 kB\n", "");
    assert_eq!(parse(&text), Err(ParseError::new(1, "`Shmem` is missing")));
}

#[test]
fn half_an_optional_group_is_an_error() {
    let text = format!("{REQUIRED}Zswap: 8 kB\n");
    assert_eq!(
        parse(&text),
        Err(ParseError::new(1, "`Zswapped` is missing beside `Zswap`"))
    );
}

#[test]
fn a_bad_value_names_its_line() {
    let text = REQUIRED.replace("Buffers: 1 kB", "Buffers: lots kB");
    assert_eq!(
        parse(&text),
        Err(ParseError::new(4, "`Buffers` is not a count: \"lots\""))
    );
}

#[test]
fn an_unknown_unit_is_an_error() {
    let text = REQUIRED.replace("Dirty: 3 kB", "Dirty: 3 MB");
    assert_eq!(
        parse(&text),
        Err(ParseError::new(13, "`Dirty` has an unknown unit: \"3 MB\""))
    );
}

#[test]
fn an_amount_too_large_for_bytes_is_an_error() {
    let text = REQUIRED.replace("Cached: 40 kB", &format!("Cached: {} kB", u64::MAX / 1000));
    assert!(parse(&text).unwrap_err().message.contains("too large"));
}

#[test]
fn a_line_without_a_colon_is_an_error() {
    let text = format!("{REQUIRED}garbage\n");
    assert_eq!(
        parse(&text),
        Err(ParseError::new(25, "no `:` in \"garbage\""))
    );
}

#[test]
fn a_reader_error_names_the_file() {
    let (dir, source) = scratch();
    let mut reader = MemInfoReader::new(&source);
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
    write(&dir, "proc/meminfo", "MemTotal: 1 kB\n");
    let error = reader.sample().unwrap_err();
    assert!(
        matches!(&error, ProbeError::Parse { path, .. } if path.ends_with("proc/meminfo")),
        "{error}"
    );
}
