use super::*;
use crate::test_support::desktop;

fn captured(pid: u32, name: &str) -> String {
    std::fs::read_to_string(desktop().proc_path(format!("{pid}/{name}"))).expect("a captured file")
}

#[test]
fn stat_of_a_claude_code_session() {
    let text = captured(2_537_086, "stat");
    let (stat, comm) = parse_stat(&text).expect("a valid stat");
    assert_eq!(comm, "claude");
    assert_eq!(
        stat,
        ProcStat {
            state: ProcessState::Running,
            ppid: 2_537_082,
            session: 2_537_082,
            kernel_thread: false,
            user_ticks: 851,
            system_ticks: 147,
            nice: 0,
            threads: 21,
            start_ticks: 8_735_818,
            rss_pages: 47_343,
            blkio_ticks: 0,
        }
    );
    assert_eq!(stat.cpu_ticks(), 998);
}

#[test]
fn stat_of_a_kernel_thread() {
    let text = captured(2, "stat");
    let (stat, comm) = parse_stat(&text).expect("a valid stat");
    assert_eq!(comm, "kthreadd");
    assert!(stat.kernel_thread);
    assert_eq!(stat.ppid, 0);
}

#[test]
fn every_captured_stat_parses() {
    let proc_dir = desktop().proc_path("");
    let mut seen = 0;
    for entry in std::fs::read_dir(proc_dir).expect("the fixture's proc") {
        let entry = entry.expect("an entry");
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let stat = captured(pid, "stat");
        let (parsed, _) = parse_stat(&stat).expect("a valid stat");
        let status = parse_status(&captured(pid, "status")).expect("a valid status");
        if parsed.kernel_thread {
            assert_eq!(status, Status::default(), "kernel thread {pid}");
        } else {
            assert_eq!(status.uid, 1_000, "process {pid}");
        }
        seen += 1;
    }
    assert!(seen >= 19, "only {seen} captured processes");
}

#[test]
fn a_name_with_spaces_and_parentheses() {
    let text = "42 (a (b) c) S 1 42 42 0 -1 4194304 0 0 0 0 7 3 0 0 20 -5 2 0 99 0 0";
    let (stat, comm) = parse_stat(text).expect("a valid stat");
    assert_eq!(comm, "a (b) c");
    assert_eq!(stat.state, ProcessState::Sleeping);
    assert_eq!(stat.nice, -5);
    assert_eq!(stat.threads, 2);
    assert_eq!(stat.start_ticks, 99);
    assert_eq!(stat.rss_pages, 0);
    assert_eq!(stat.blkio_ticks, 0, "fewer than 42 fields");
}

#[test]
fn a_broken_stat_is_an_error() {
    assert!(parse_stat("42 no parentheses S 1").is_err());
    assert!(parse_stat("42 (x)").is_err(), "no state");
    assert!(parse_stat("42 (x) S one").is_err(), "ppid is not a number");
    assert!(parse_stat("42 (x) S 1 2 3").is_err(), "cut short");
}

#[test]
fn status_of_a_claude_code_session() {
    let status = parse_status(&captured(2_537_086, "status")).expect("a valid status");
    assert_eq!(status.uid, 1_000);
    assert!(status.rss > 0);
    assert_eq!(
        status.rss,
        status.rss_anon + status.rss_file + status.rss_shmem
    );
}

#[test]
fn status_of_a_kernel_thread_has_no_memory() {
    let status = parse_status(&captured(2, "status")).expect("a valid status");
    assert_eq!(status, Status::default());
}

#[test]
fn status_without_uid_or_units_is_an_error() {
    assert!(parse_status("Name:\tx\n").is_err());
    assert!(parse_status("Uid:\t1\t2\t3\t4\nVmRSS:\t12\n").is_err());
    let status = parse_status("Uid:\t1\t2\t3\t4\nVmRSS:\t12 kB\n").expect("valid");
    assert_eq!((status.uid, status.rss), (2, 12 * 1_024));
}

#[test]
fn schedstat_of_a_claude_code_session() {
    let sched = parse_schedstat(&captured(2_537_086, "schedstat")).expect("valid");
    assert_eq!(
        sched,
        SchedStat {
            run_ns: 7_407_599_223,
            wait_ns: 2_178_543_899,
        }
    );
    assert!(parse_schedstat("1 2").is_err());
}

#[test]
fn smaps_rollup_of_a_claude_code_session() {
    let detail = parse_smaps_rollup(&captured(2_537_086, "smaps_rollup")).expect("valid");
    assert_eq!(
        detail,
        MemoryDetail {
            rss: 192_528 * 1_024,
            pss: 62_672 * 1_024,
            pss_anon: 58_224 * 1_024,
            pss_file: 4_448 * 1_024,
            pss_shmem: 0,
            swap: 11_152 * 1_024,
            swap_pss: 11_152 * 1_024,
        }
    );
    assert_eq!(
        parse_smaps_rollup("").expect("valid"),
        MemoryDetail::default()
    );
    assert!(parse_smaps_rollup("Pss: 12 pages\n").is_err());
}

fn unified(path: &str) -> CgroupPath<'_> {
    CgroupPath {
        path,
        hierarchy: CgroupHierarchy::Unified,
    }
}

fn systemd_v1(path: &str) -> CgroupPath<'_> {
    CgroupPath {
        path,
        hierarchy: CgroupHierarchy::SystemdV1,
    }
}

#[test]
fn cgroup_takes_the_unified_line() {
    assert_eq!(
        parse_cgroup(&captured(1_507_891, "cgroup")),
        Some(unified(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/app-com.anthropic.Claude-1507891.scope"
        ))
    );
    assert_eq!(parse_cgroup(&captured(2, "cgroup")), Some(unified("/")));
    assert_eq!(parse_cgroup(""), None, "the process ended");
}

/// The layouts `cgroups(7)` and systemd's cgroup documentation describe.
#[test]
fn cgroup_on_v1_and_hybrid_systems() {
    let unit = "/user.slice/user-1001.slice/user@1001.service/app.slice/app-x-1.scope";
    let legacy = format!("12:memory:/user.slice\n3:cpu,cpuacct:/\n1:name=systemd:{unit}\n");
    assert_eq!(
        parse_cgroup(&legacy),
        Some(systemd_v1(unit)),
        "cgroup v1 alone"
    );
    let hybrid = format!("12:memory:/user.slice\n1:name=systemd:{unit}\n0::{unit}\n");
    assert_eq!(
        parse_cgroup(&hybrid),
        Some(unified(unit)),
        "v2 used as well"
    );
    let unused_v2 = format!("1:name=systemd:{unit}\n0::/\n");
    assert_eq!(
        parse_cgroup(&unused_v2),
        Some(systemd_v1(unit)),
        "v2 mounted, but systemd places processes in v1"
    );
    assert_eq!(
        parse_cgroup("12:cpu:/x\n4:memory:/x\n"),
        None,
        "cgroup v1 without systemd"
    );
}

#[test]
fn states_from_their_letters() {
    for (letter, state) in [
        (b'D', ProcessState::DiskSleep),
        (b'Z', ProcessState::Zombie),
        (b'T', ProcessState::Stopped),
        (b't', ProcessState::TracingStop),
        (b'X', ProcessState::Dead),
        (b'I', ProcessState::Idle),
        (b'W', ProcessState::Other(b'W')),
    ] {
        assert_eq!(ProcessState::from_letter(letter), state);
    }
}
