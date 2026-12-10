use std::time::Duration;

use super::*;
use crate::test_support::{desktop, scratch, write};

/// The counters every supported kernel writes.
const BASE: &str = "\
pgpgin 10
pgpgout 20
pswpin 3
pswpout 4
pgfault 1000
pgmajfault 10
";

const RECLAIM: &str = "\
pgscan_kswapd 100
pgscan_direct 50
pgsteal_kswapd 80
pgsteal_direct 40
";

fn parse(text: &str) -> Result<VmStat, ParseError> {
    let mut stat = VmStat::default();
    parse_vmstat(text, &mut stat).map(|()| stat)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn reads_a_real_vmstat() {
    let mut reader = VmStatReader::new(&desktop());
    assert_eq!(
        *reader.sample().unwrap(),
        VmStat {
            faults: 5_029_886_066,
            major_faults: 138_107_050,
            swapped_in: 113_355_575,
            swapped_out: 188_922_210,
            paged_in: 2_200_489_450 * 1024,
            paged_out: 1_648_972_741 * 1024,
            reclaim: Some(Reclaim {
                scanned_kswapd: 716_424_304,
                scanned_direct: 210_184_876,
                stolen_kswapd: 578_299_581,
                stolen_direct: 144_622_425,
            }),
            oom_kills: Some(0),
        }
    );
}

#[test]
fn reclaim_and_oom_kills_are_absent_on_old_kernels() {
    let stat = parse(BASE).unwrap();
    assert_eq!(stat.reclaim, None);
    assert_eq!(stat.oom_kills, None);
    assert_eq!(stat.paged_out, 20 * 1024);
}

#[test]
fn per_zone_and_unknown_counters_are_ignored() {
    let text = format!("{BASE}pgscan_kswapd_normal 7\npgscan_direct_throttle 9\nnr_free_pages 5\n");
    assert_eq!(parse(&text).unwrap(), parse(BASE).unwrap());
}

#[test]
fn a_missing_counter_is_named() {
    let text = BASE.replace("pswpout 4\n", "");
    assert_eq!(
        parse(&text),
        Err(ParseError::new(1, "`pswpout` is missing"))
    );
}

#[test]
fn part_of_reclaim_is_an_error() {
    let text = format!("{BASE}pgscan_kswapd 100\n");
    assert_eq!(
        parse(&text),
        Err(ParseError::new(1, "`pgscan_direct` is missing"))
    );
}

#[test]
fn a_bad_counter_names_its_line() {
    let text = BASE.replace("pgfault 1000", "pgfault -1");
    assert_eq!(
        parse(&text),
        Err(ParseError::new(5, "`pgfault` is not a count: \"-1\""))
    );
}

#[test]
fn rates_over_two_seconds() {
    let earlier = parse(&format!("{BASE}{RECLAIM}oom_kill 1\n")).unwrap();
    let later = parse(
        "pgpgin 30\npgpgout 20\npswpin 7\npswpout 4\npgfault 1300\npgmajfault 50\n\
         pgscan_kswapd 300\npgscan_direct 50\npgsteal_kswapd 280\npgsteal_direct 60\n\
         oom_kill 3\n",
    )
    .unwrap();
    let rates = later.rates_since(&earlier, Duration::from_secs(2));
    assert!(close(rates.major_faults, 20.0), "{rates:?}");
    assert!(close(rates.minor_faults, 130.0), "{rates:?}");
    assert!(close(rates.swapped_in, 2.0));
    assert!(close(rates.swapped_out, 0.0));
    assert!(close(rates.paged_in, 20.0 * 1024.0 / 2.0));
    assert!(close(rates.paged_out, 0.0));
    let reclaim = rates.reclaim.unwrap();
    assert!(close(reclaim.scanned_kswapd, 100.0));
    assert!(close(reclaim.scanned_direct, 0.0));
    assert!(close(reclaim.stolen_kswapd, 100.0));
    assert!(close(reclaim.stolen_direct, 10.0));
    assert_eq!(rates.oom_kills, Some(2));
}

#[test]
fn rates_need_both_samples_for_optional_counters() {
    let old = parse(BASE).unwrap();
    let new = parse(&format!("{BASE}{RECLAIM}oom_kill 0\n")).unwrap();
    let rates = new.rates_since(&old, Duration::from_secs(1));
    assert_eq!(rates.reclaim, None);
    assert_eq!(rates.oom_kills, None);
}

#[test]
fn a_reset_counter_and_no_time_give_zero() {
    let earlier = parse(&format!("{BASE}{RECLAIM}oom_kill 5\n")).unwrap();
    let reset = parse(&format!(
        "{}{RECLAIM}oom_kill 0\n",
        BASE.replace("pgfault 1000", "pgfault 1")
    ))
    .unwrap();
    let rates = reset.rates_since(&earlier, Duration::from_secs(1));
    assert!(close(rates.minor_faults, 0.0));
    assert_eq!(rates.oom_kills, Some(0));
    let later = parse(&BASE.replace("pgfault 1000", "pgfault 2000")).unwrap();
    let base = parse(BASE).unwrap();
    assert_eq!(later.rates_since(&base, Duration::ZERO), VmRates::default());
}

#[test]
fn a_reader_error_names_the_file() {
    let (dir, source) = scratch();
    write(&dir, "proc/vmstat", "pgfault x\n");
    let error = VmStatReader::new(&source).sample().unwrap_err();
    assert!(
        matches!(&error, ProbeError::Parse { path, .. } if path.ends_with("proc/vmstat")),
        "{error}"
    );
}
