use super::*;
use crate::test_support::fixture;

/// The fixture's boot time, from its `btime` line.
const BTIME: u64 = 1_796_831_220;

#[test]
fn reads_a_real_proc_stat() {
    let mut reader = StatReader::new(&fixture("desktop-32-threads"));
    let stat = reader.sample().unwrap();
    assert_eq!(
        stat.total,
        CpuTimes {
            user: 19_780_192,
            nice: 2_865_082,
            system: 2_586_442,
            idle: 73_597_723,
            iowait: 1_169_304,
            irq: 0,
            softirq: 53_636,
            steal: 0,
        }
    );
    assert_eq!(stat.cores.len(), 32);
    assert_eq!(stat.cores[31].id, 31);
    assert_eq!(stat.cores[31].times.user, 557_485);
    assert_eq!(stat.context_switches, 2_566_597_160);
    assert_eq!(stat.forks, 2_668_480);
    assert_eq!(stat.procs_running, 3);
    assert_eq!(stat.procs_blocked, 0);
    assert_eq!(stat.boot_time, Some(BTIME));
}

#[test]
fn a_second_parse_replaces_the_cores() {
    let mut stat = KernelStat::default();
    parse_stat(
        "cpu 1 2 3 4 5 6 7 8\ncpu0 1 2 3 4 5 6 7 8\ncpu1 1 2 3 4 5 6 7 8\nbtime 1700000000\n",
        &mut stat,
    )
    .unwrap();
    parse_stat("cpu 1 2 3 4 5 6 7 8\ncpu1 9 2 3 4 5 6 7 8\n", &mut stat).unwrap();
    assert_eq!(stat.cores.len(), 1);
    assert_eq!(stat.boot_time, None, "no `btime` line this time");
    assert_eq!(
        stat.cores[0].id, 1,
        "an offline core leaves a gap in the ids"
    );
    assert_eq!(stat.cores[0].times.user, 9);
}

#[test]
fn guest_fields_are_ignored() {
    let mut stat = KernelStat::default();
    parse_stat("cpu 1 2 3 4 5 6 7 8 900 1000\n", &mut stat).unwrap();
    assert_eq!(stat.total.total(), 36);
}

#[test]
fn a_missing_aggregate_line_is_an_error() {
    let mut stat = KernelStat::default();
    let error = parse_stat("cpu0 1 2 3 4 5 6 7 8\n", &mut stat).unwrap_err();
    assert!(error.message.contains("aggregate"), "{error}");
}

#[test]
fn a_short_cpu_line_names_its_line_and_field() {
    let mut stat = KernelStat::default();
    let error = parse_stat("cpu 1 2 3 4 5 6 7 8\ncpu0 1 2 3\n", &mut stat).unwrap_err();
    assert_eq!(error, ParseError::new(2, "`idle` is missing"));
}

#[test]
fn a_non_numeric_counter_is_an_error() {
    let mut stat = KernelStat::default();
    let error = parse_stat("cpu 1 2 3 4 5 6 7 8\nctxt many\n", &mut stat).unwrap_err();
    assert_eq!(error.line, 2);
    assert!(error.message.contains("ctxt"), "{error}");
}

#[test]
fn a_bad_core_name_is_an_error() {
    let mut stat = KernelStat::default();
    let error = parse_stat("cpu 1 2 3 4 5 6 7 8\ncpuX 1 2 3 4 5 6 7 8\n", &mut stat).unwrap_err();
    assert_eq!(error.line, 2);
}

#[test]
fn a_parse_error_from_the_reader_names_the_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("proc")).unwrap();
    std::fs::write(dir.path().join("proc/stat"), "nothing useful\n").unwrap();
    let mut reader = StatReader::new(&Source::at(dir.path()));
    let error = reader.sample().unwrap_err();
    assert!(
        matches!(&error, ProbeError::Parse { path, .. } if path.ends_with("proc/stat")),
        "{error}"
    );
}

#[test]
fn usage_splits_the_interval_by_state() {
    let earlier = CpuTimes::default();
    let later = CpuTimes {
        user: 40,
        nice: 10,
        system: 10,
        idle: 20,
        iowait: 10,
        irq: 5,
        softirq: 5,
        steal: 0,
    };
    let usage = later.usage_since(&earlier);
    assert!((usage.user - 0.4).abs() < 1e-6);
    assert!((usage.nice - 0.1).abs() < 1e-6);
    assert!(
        (usage.system - 0.2).abs() < 1e-6,
        "irq and softirq count as system"
    );
    assert!((usage.iowait - 0.1).abs() < 1e-6);
    assert!((usage.busy() - 0.7).abs() < 1e-6);
}

#[test]
fn usage_with_no_elapsed_time_is_zero() {
    let times = CpuTimes {
        user: 5,
        ..CpuTimes::default()
    };
    assert_eq!(times.usage_since(&times), CpuUsage::default());
}

#[test]
fn a_counter_that_went_backwards_counts_as_no_time() {
    let earlier = CpuTimes {
        user: 100,
        idle: 100,
        ..CpuTimes::default()
    };
    let later = CpuTimes {
        user: 10,
        idle: 110,
        ..CpuTimes::default()
    };
    let usage = later.usage_since(&earlier);
    assert_eq!(usage.user, 0.0);
    assert_eq!(usage.busy(), 0.0);
}
