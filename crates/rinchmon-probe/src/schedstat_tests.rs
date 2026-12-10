use std::time::Duration;

use super::*;
use crate::test_support::{desktop, fixture, scratch, write};

fn schedstat(text: &str) -> Result<SchedStat, ParseError> {
    let mut stat = SchedStat::default();
    parse_schedstat(text, &mut stat).map(|()| stat)
}

fn cpu(cpu: u32, running_ns: u64, waiting_ns: u64) -> CpuSched {
    CpuSched {
        cpu,
        running_ns,
        waiting_ns,
        timeslices: 0,
    }
}

fn stat(cpus: &[CpuSched]) -> SchedStat {
    SchedStat {
        version: 17,
        cpus: cpus.to_vec(),
    }
}

#[test]
fn reads_a_real_schedstat() {
    let mut reader = SchedStatReader::new(&desktop());
    let stat = reader.sample().unwrap();
    assert_eq!(stat.version, 17);
    assert_eq!(stat.cpus.len(), 32);
    assert_eq!(
        stat.cpus[0],
        CpuSched {
            cpu: 0,
            running_ns: 16_199_100_152_295,
            waiting_ns: 59_888_340_453_711,
            timeslices: 249_711_090,
        }
    );
    assert_eq!(
        stat.cpus[31],
        CpuSched {
            cpu: 31,
            running_ns: 17_967_942_444_715,
            waiting_ns: 14_154_324_851_633,
            timeslices: 181_831_131,
        }
    );
    let running: u64 = stat.cpus.iter().map(|c| c.running_ns).sum();
    let waiting: u64 = stat.cpus.iter().map(|c| c.waiting_ns).sum();
    assert_eq!(running, 626_123_827_217_199);
    assert_eq!(waiting, 577_571_594_571_921);
}

#[test]
fn domain_and_timestamp_lines_are_skipped() {
    let text = "version 17\ntimestamp 99\ncpu0 0 0 0 0 0 0 10 20 3\n\
                domain0 SMT 00000003 1 2 3\ncpu1 0 0 0 0 0 0 40 50 6\n\
                domain0 SMT 00000003 1 2 3\n";
    assert_eq!(
        schedstat(text).unwrap(),
        SchedStat {
            version: 17,
            cpus: vec![
                CpuSched {
                    cpu: 0,
                    running_ns: 10,
                    waiting_ns: 20,
                    timeslices: 3
                },
                CpuSched {
                    cpu: 1,
                    running_ns: 40,
                    waiting_ns: 50,
                    timeslices: 6
                },
            ],
        }
    );
}

#[test]
fn a_two_cpu_machine_on_version_15() {
    let mut reader = SchedStatReader::new(&fixture("two-cpus"));
    let stat = reader.sample().unwrap();
    assert_eq!(stat.version, 15);
    assert_eq!(
        stat.cpus,
        [
            CpuSched {
                cpu: 0,
                running_ns: 1_048_395_561_412,
                waiting_ns: 98_204_415_532,
                timeslices: 6_203_152,
            },
            CpuSched {
                cpu: 1,
                running_ns: 1_003_852_911_287,
                waiting_ns: 102_563_112_904,
                timeslices: 5_984_020,
            },
        ]
    );
}

#[test]
fn only_the_versions_whose_fields_are_known_are_read() {
    for version in 15..=17 {
        let text = format!("version {version}\ncpu0 0 0 0 0 0 0 1 2 3\n");
        assert_eq!(schedstat(&text).unwrap().cpus[0].waiting_ns, 2);
    }
    for version in [14, 18, 0, 99] {
        let text = format!("version {version}\ncpu0 0 0 0 0 0 0 1 2 3\n");
        let message = format!("version {version} is not one whose fields this knows (15 to 17)");
        assert_eq!(schedstat(&text), Err(ParseError::new(1, message)));
    }
}

#[test]
fn an_unknown_version_on_disk_is_a_parse_error() {
    let (dir, source) = scratch();
    // Version 14 (Linux 2.6.x) had twelve fields to a `cpu` line.
    write(
        &dir,
        "proc/schedstat",
        "version 14\ntimestamp 1\ncpu0 0 0 0 0 0 0 0 0 0 1 2 3\n",
    );
    let mut reader = SchedStatReader::new(&source);
    assert!(matches!(reader.sample(), Err(ProbeError::Parse { .. })));
}

#[test]
fn malformed_schedstat_is_an_error() {
    let cases = [
        ("", 1, "expected `version N`: \"\""),
        ("timestamp 1\n", 1, "expected `version N`: \"timestamp 1\""),
        ("version x\n", 1, "`version` is not a count: \"x\""),
        (
            "version 17\ncpuX 0 0 0 0 0 0 1 2 3\n",
            2,
            "`cpu` is not a count: \"X\"",
        ),
        (
            "version 17\ncpu0 0 0 0 0 0 0 1 2\n",
            2,
            "`timeslices` is missing",
        ),
        (
            "version 17\ncpu0 0 0 0 0 0 0 1 -2 3\n",
            2,
            "`run delay` is not a count: \"-2\"",
        ),
        (
            "version 17\ncpu1 0 0 0 0 0 0 1 2 3\ncpu1 0 0 0 0 0 0 1 2 3\n",
            3,
            "cpu1 is out of order",
        ),
        (
            "version 17\ncpu4294967296 0 0 0 0 0 0 1 2 3\n",
            2,
            "the CPU number is too large",
        ),
    ];
    for (text, line, message) in cases {
        assert_eq!(
            schedstat(text),
            Err(ParseError::new(line, message)),
            "{text:?}"
        );
    }
}

#[test]
fn a_shorter_file_drops_the_cpus_it_lost() {
    let mut stat = SchedStat::default();
    parse_schedstat(
        "version 17\ncpu0 0 0 0 0 0 0 1 2 3\ncpu1 0 0 0 0 0 0 4 5 6\n",
        &mut stat,
    )
    .unwrap();
    parse_schedstat("version 17\ncpu0 0 0 0 0 0 0 7 8 9\n", &mut stat).unwrap();
    assert_eq!(
        stat.cpus,
        [CpuSched {
            cpu: 0,
            running_ns: 7,
            waiting_ns: 8,
            timeslices: 9
        }]
    );
}

#[test]
fn waiting_counts_threads() {
    let second = 1_000_000_000;
    let earlier = stat(&[cpu(0, 0, 0), cpu(1, 0, 0)]);
    // Over two seconds: two threads waited throughout on CPU 0, and one
    // for half the time on CPU 1.
    let later = stat(&[cpu(0, 2 * second, 4 * second), cpu(1, second, second)]);
    let waiting = later.waiting_since(&earlier, Duration::from_secs(2));
    assert!((waiting - 2.5).abs() < f32::EPSILON);
}

#[test]
fn only_cpus_in_both_samples_count() {
    let second = 1_000_000_000;
    // CPU 1 went offline and CPU 2 came online between the two.
    let earlier = stat(&[cpu(0, 0, 0), cpu(1, 50 * second, 50 * second)]);
    let later = stat(&[cpu(0, second, second), cpu(2, 90 * second, 90 * second)]);
    let waiting = later.waiting_since(&earlier, Duration::from_secs(1));
    assert!((waiting - 1.0).abs() < f32::EPSILON);
}

#[test]
fn counters_going_backwards_or_no_interval_give_nothing() {
    let earlier = stat(&[cpu(0, 100, 100)]);
    let later = stat(&[cpu(0, 50, 50)]);
    assert!(later.waiting_since(&earlier, Duration::from_secs(1)).abs() < f32::EPSILON);
    assert!(earlier.waiting_since(&later, Duration::ZERO).abs() < f32::EPSILON);
}

#[test]
fn a_missing_file_is_a_read_error() {
    let (_dir, source) = scratch();
    let mut reader = SchedStatReader::new(&source);
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
}

#[test]
fn a_changed_file_is_read_again() {
    let (dir, source) = scratch();
    write(
        &dir,
        "proc/schedstat",
        "version 17\ncpu0 0 0 0 0 0 0 1 2 3\n",
    );
    let mut reader = SchedStatReader::new(&source);
    let earlier = reader.sample().unwrap().clone();
    write(
        &dir,
        "proc/schedstat",
        "version 17\ncpu0 0 0 0 0 0 0 1000000001 2000000002 3\n",
    );
    let waiting = reader
        .sample()
        .unwrap()
        .waiting_since(&earlier, Duration::from_secs(1));
    assert!((waiting - 2.0).abs() < f32::EPSILON);
}

#[test]
fn for_a_sampler_a_kernel_without_the_file_never_provides_it() {
    let (dir, source) = scratch();
    let mut reader = SchedStatReader::new(&source);
    assert_eq!(reader.sample_item().err(), Some(Unavailable::NotProvided));
    // Not read again: a kernel built without it never grows it.
    write(
        &dir,
        "proc/schedstat",
        "version 15\ncpu0 0 0 0 0 0 0 1 2 3\n",
    );
    assert_eq!(reader.sample_item().err(), Some(Unavailable::NotProvided));
}

#[test]
fn for_a_sampler_an_unknown_version_is_not_provided() {
    let (dir, source) = scratch();
    write(
        &dir,
        "proc/schedstat",
        "version 99\ncpu0 0 0 0 0 0 0 1 2 3\n",
    );
    let mut reader = SchedStatReader::new(&source);
    assert_eq!(reader.sample_item().err(), Some(Unavailable::NotProvided));
}

#[test]
fn for_a_sampler_a_malformed_cpu_line_passes() {
    let (dir, source) = scratch();
    write(&dir, "proc/schedstat", "version 15\ncpu0 0 0\n");
    let mut reader = SchedStatReader::new(&source);
    assert_eq!(
        reader.sample_item().err(),
        Some(Unavailable::Malformed { line: 2 })
    );
    write(
        &dir,
        "proc/schedstat",
        "version 15\ncpu0 0 0 0 0 0 0 1 2 3\n",
    );
    assert_eq!(reader.sample_item().map(|stat| stat.cpus.len()), Ok(1));
}
