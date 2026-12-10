use std::time::Duration;

use super::*;
use crate::test_support::{FakeProcess, desktop, fake_process, scratch, write};

const SESSION: u32 = 2_537_086;
const WRAPPER: u32 = 2_537_082;
const KTHREADD: u32 = 2;
const USER_MANAGER: u32 = 2_514;
const DESKTOP_APP: u32 = 1_507_891;

fn find(processes: &[Process], pid: u32) -> &Process {
    processes
        .iter()
        .find(|process| process.pid() == pid)
        .unwrap_or_else(|| panic!("process {pid} was read"))
}

#[test]
fn reads_every_captured_process_in_order_of_pid() {
    let mut reader = ProcessReader::new(&desktop());
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("the fixture's proc lists");
    let pids: Vec<u32> = processes.iter().map(Process::pid).collect();
    assert_eq!(
        pids,
        [
            2, 4, 14, 15, 18, 243, 246, 1_355, 2_514, 2_886, 1_507_891, 2_524_738, 2_524_743,
            2_537_082, 2_537_086, 2_537_115, 2_537_123, 2_574_662, 2_574_858,
        ],
        "`proc/sys`, `proc/stat` and the other files are not processes"
    );
    assert_eq!(reader.ended(), []);
}

#[test]
fn what_a_session_reads() {
    let mut reader = ProcessReader::new(&desktop());
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("the fixture's proc lists");
    let wrapper = find(processes, WRAPPER);
    assert_eq!(wrapper.comm(), "disclaimer");
    let args: Vec<&str> = wrapper.args().collect();
    assert_eq!(
        args[..3],
        [
            "/usr/lib/claude-desktop/resources/disclaimer",
            "--pgroup",
            "--"
        ]
    );
    assert_eq!(
        wrapper.cwd(),
        Ok("/home/user/dev/rinchmon/.claude/worktrees/probe-procs-4196fa")
    );
    assert_eq!(wrapper.project(), None, "the fixture holds no repository");
    assert_eq!(
        wrapper
            .cgroup()
            .map(|cgroup| cgroup.map(|cgroup| cgroup.path)),
        Ok(Some(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/app-com.anthropic.Claude-1507891.scope"
        ))
    );
    let session = find(processes, SESSION);
    assert_eq!(session.id(), (SESSION, 8_735_818));
    assert_eq!(session.stat().threads, 21);
    assert_eq!(session.status().map(|status| status.uid), Ok(1_000));
    assert_eq!(session.load().using, None, "one sample measures no rate");
    assert_eq!(session.memory(), None, "not asked for");
    assert!(session.ram() > 0);
}

#[test]
fn what_a_kernel_thread_reads() {
    let mut reader = ProcessReader::new(&desktop());
    let reads = Reads {
        memory: Some(Part::ALL),
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &reads).expect("lists");
    let kthreadd = find(processes, KTHREADD);
    assert!(kthreadd.stat().kernel_thread);
    assert_eq!(kthreadd.args().count(), 0);
    assert_eq!(
        kthreadd.cwd(),
        Err(Unavailable::Unreadable(ErrorKind::NotFound))
    );
    assert_eq!(
        kthreadd.cgroup(),
        Ok(Some(super::super::CgroupPath {
            path: "/",
            hierarchy: super::super::CgroupHierarchy::Unified,
        }))
    );
    let memory = kthreadd.memory().expect("asked for").1;
    assert_eq!(memory, Ok(&super::super::MemoryDetail::default()));
    assert_eq!((kthreadd.ram(), kthreadd.swap()), (0, 0));
}

#[test]
fn a_folder_that_cannot_be_read_is_unavailable() {
    let mut reader = ProcessReader::new(&desktop());
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    // The user's service manager does not let its user read its folder;
    // the fixture has no link for it.
    let manager = find(processes, USER_MANAGER);
    assert_eq!(
        manager.cwd(),
        Err(Unavailable::Unreadable(ErrorKind::NotFound))
    );
    assert!(manager.status().is_ok());
}

#[test]
fn memory_is_read_only_for_the_rows_asked_for() {
    let mut reader = ProcessReader::new(&desktop());
    let at = Instant::now();
    let reads = Reads {
        memory_of: &[SESSION],
        ..Reads::default()
    };
    let processes = reader.sample(at, &reads).expect("lists");
    let (read_at, detail) = find(processes, SESSION).memory().expect("asked for");
    assert_eq!(read_at, at);
    assert_eq!(detail.map(|detail| detail.pss), Ok(62_672 * 1_024));
    assert!(
        processes
            .iter()
            .filter(|process| process.pid() != SESSION)
            .all(|process| process.memory().is_none())
    );
}

#[test]
fn waiting_sums_every_thread() {
    let mut reader = ProcessReader::new(&desktop());
    let reads = Reads {
        waiting_of: &[DESKTOP_APP],
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    let processes = reader
        .sample(at + Duration::from_secs(1), &reads)
        .expect("lists");
    let app = find(processes, DESKTOP_APP);
    assert_eq!(app.load().waiting, Some(0.0), "the same files twice");
    assert_eq!(app.load().io, None, "delay accounting is off");
    assert_eq!(app.load().using, Some(0.0));
    assert_eq!(
        find(processes, SESSION).load().waiting,
        None,
        "only the processes asked for"
    );
}

#[test]
fn waiting_and_using_as_threads_worth() {
    let (dir, source) = scratch();
    let busy = FakeProcess {
        pid: 300,
        threads: 2,
        ..FakeProcess::default()
    };
    fake_process(&dir, &busy);
    write(&dir, "proc/300/task/300/schedstat", "0 1000000000 1\n");
    write(&dir, "proc/300/task/301/schedstat", "0 0 1\n");
    write(&dir, "proc/sys/kernel/task_delayacct", "0\n");
    let mut reader = ProcessReader::new(&source);
    let reads = Reads {
        waiting_of: &[300],
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    // In two seconds: 2 s of CPU (one thread's worth), and the two threads
    // waited 1 s and 2 s for a CPU (one and a half threads' worth).
    let ticks = rustix::param::clock_ticks_per_second() * 2;
    fake_process(
        &dir,
        &FakeProcess {
            cpu_ticks: ticks,
            ..busy
        },
    );
    write(&dir, "proc/300/task/300/schedstat", "0 2000000000 2\n");
    write(&dir, "proc/300/task/301/schedstat", "0 2000000000 2\n");
    let processes = reader
        .sample(at + Duration::from_secs(2), &reads)
        .expect("lists");
    let load = processes[0].load();
    assert_eq!(load.using, Some(1.0));
    assert_eq!(load.waiting, Some(1.5));

    // Waits that cannot be read are unknown, not zero.
    std::fs::remove_dir_all(dir.path().join("proc/300/task")).expect("removed");
    let processes = reader
        .sample(at + Duration::from_secs(3), &reads)
        .expect("lists");
    assert_eq!(processes[0].load().waiting, None);
}

#[test]
fn io_waits_with_delay_accounting_on() {
    let (dir, source) = scratch();
    let process = FakeProcess {
        pid: 300,
        ..FakeProcess::default()
    };
    fake_process(&dir, &process);
    write(&dir, "proc/sys/kernel/task_delayacct", "1\n");
    let mut reader = ProcessReader::new(&source);
    let reads = Reads {
        waiting_of: &[300],
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    // Field 42 of `stat`: blocked on I/O for a second.
    let stat_path = dir.path().join("proc/300/stat");
    let stat = std::fs::read_to_string(&stat_path).expect("written");
    let mut fields: Vec<String> = stat.split(' ').map(str::to_owned).collect();
    fields[41] = rustix::param::clock_ticks_per_second().to_string();
    std::fs::write(&stat_path, fields.join(" ")).expect("written");
    let processes = reader
        .sample(at + Duration::from_secs(1), &reads)
        .expect("lists");
    assert_eq!(processes[0].load().io, Some(1.0));
}

#[test]
fn a_process_that_ends_is_left_out_and_listed() {
    let (dir, source) = scratch();
    for pid in [10, 20, 30] {
        fake_process(
            &dir,
            &FakeProcess {
                pid,
                ..FakeProcess::default()
            },
        );
    }
    let mut reader = ProcessReader::new(&source);
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    std::fs::remove_dir_all(dir.path().join("proc/20")).expect("removed");
    let pids: Vec<u32> = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists")
        .iter()
        .map(Process::pid)
        .collect();
    assert_eq!(pids, [10, 30]);
    assert_eq!(reader.ended(), [(20, 1_000)]);

    // Listed, then gone before its `stat` was read: left out, not an error.
    std::fs::remove_file(dir.path().join("proc/30/stat")).expect("removed");
    let pids: Vec<u32> = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists")
        .iter()
        .map(Process::pid)
        .collect();
    assert_eq!(pids, [10]);
    assert_eq!(reader.ended(), [(30, 1_000)]);
}

#[test]
fn a_reused_pid_is_a_new_process() {
    let (dir, source) = scratch();
    let first = FakeProcess {
        pid: 40,
        comm: "make",
        args: &["make", "all"],
        cpu_ticks: 500,
        cgroup: "/system.slice/a.service",
        cwd: Some("/a"),
        ..FakeProcess::default()
    };
    fake_process(&dir, &first);
    let mut reader = ProcessReader::new(&source);
    let at = Instant::now();
    reader.sample(at, &Reads::default()).expect("lists");
    fake_process(
        &dir,
        // The same name: only the new start time says it is another process.
        &FakeProcess {
            args: &["make", "install"],
            cgroup: "/system.slice/b.service",
            cwd: Some("/b"),
            start_ticks: 2_000,
            cpu_ticks: 3,
            ..first
        },
    );
    let processes = reader
        .sample(at + Duration::from_secs(1), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].id(), (40, 2_000));
    assert_eq!(processes[0].args().collect::<Vec<_>>(), ["make", "install"]);
    assert_eq!(
        processes[0]
            .cgroup()
            .map(|cgroup| cgroup.map(|cgroup| cgroup.path)),
        Ok(Some("/system.slice/b.service"))
    );
    assert_eq!(processes[0].cwd(), Ok("/b"));
    assert_eq!(
        processes[0].load().using,
        None,
        "nothing to measure against"
    );
    assert_eq!(reader.ended(), [(40, 1_000)]);
}

#[test]
fn resident_memory_every_sample_and_status_on_refresh() {
    let (dir, source) = scratch();
    let shell = FakeProcess {
        pid: 50,
        rss_kib: 4_096,
        ..FakeProcess::default()
    };
    fake_process(&dir, &shell);
    let mut reader = ProcessReader::new(&source);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].resident(), 4 << 20);
    assert_eq!(processes[0].status().map(|status| status.rss), Ok(4 << 20));
    let grown = FakeProcess {
        rss_kib: 8_192,
        ..shell
    };
    fake_process(&dir, &grown);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].resident(), 8 << 20, "from `stat`");
    assert_eq!(processes[0].ram(), 8 << 20);
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(4 << 20),
        "`status` is not read again until a refresh"
    );
    let refresh = Reads {
        refresh: true,
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &refresh).expect("lists");
    assert_eq!(processes[0].status().map(|status| status.rss), Ok(8 << 20));
}

#[test]
fn a_new_program_reads_its_command_line_again() {
    let (dir, source) = scratch();
    let shell = FakeProcess {
        pid: 50,
        comm: "bash",
        args: &["bash"],
        ..FakeProcess::default()
    };
    fake_process(&dir, &shell);
    let mut reader = ProcessReader::new(&source);
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    // It ran `exec cargo build`: the same pid and start, a new name.
    fake_process(
        &dir,
        &FakeProcess {
            comm: "cargo",
            args: &["cargo", "build"],
            ..shell
        },
    );
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].args().collect::<Vec<_>>(), ["cargo", "build"]);
    assert_eq!(reader.ended(), []);
}

#[test]
fn unreadable_files_make_their_values_unavailable() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 60,
            ..FakeProcess::default()
        },
    );
    for name in ["status", "cmdline", "cgroup"] {
        std::fs::remove_file(dir.path().join(format!("proc/60/{name}"))).expect("removed");
    }
    let mut reader = ProcessReader::new(&source);
    let reads = Reads {
        memory: Some(Part::ALL),
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &reads).expect("lists");
    let missing = Err(Unavailable::Unreadable(ErrorKind::NotFound));
    let process = &processes[0];
    assert_eq!(process.status().map(|_| ()), missing);
    assert_eq!(process.cmdline().map(|_| ()), missing);
    assert_eq!(process.cgroup().map(|_| ()), missing);
    assert_eq!(process.cwd().map(|_| ()), missing);
    assert_eq!(process.memory().expect("asked for").1.map(|_| ()), missing);
    assert_eq!(process.ram(), 1 << 20, "the resident memory in `stat`");
}

#[test]
fn a_missing_proc_is_an_error() {
    let (_dir, source) = scratch();
    let mut reader = ProcessReader::new(&source);
    assert!(matches!(
        reader.sample(Instant::now(), &Reads::default()),
        Err(ProbeError::Read { .. })
    ));
}

#[test]
fn the_project_of_a_session_in_a_worktree() {
    let (dir, source) = scratch();
    let worktree = "/home/user/dev/rinchmon/.claude/worktrees/probe-procs";
    write(
        &dir,
        "home/user/dev/rinchmon/.git/HEAD",
        "ref: refs/heads/main\n",
    );
    write(
        &dir,
        "home/user/dev/rinchmon/.claude/worktrees/probe-procs/.git",
        "gitdir: /home/user/dev/rinchmon/.git/worktrees/probe-procs\n",
    );
    std::fs::create_dir_all(dir.path().join("home/user/dev/rinchmon/crates/probe")).expect("made");
    let session = FakeProcess {
        pid: 70,
        cwd: Some(worktree),
        ..FakeProcess::default()
    };
    fake_process(&dir, &session);
    fake_process(
        &dir,
        &FakeProcess {
            pid: 71,
            cwd: Some("/home/user/dev/rinchmon/crates/probe"),
            ..FakeProcess::default()
        },
    );
    fake_process(
        &dir,
        &FakeProcess {
            pid: 72,
            cwd: Some("/home/user"),
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    let project = processes[0].project().expect("in a repository");
    assert_eq!(project.name, "rinchmon");
    assert_eq!(project.worktree.as_deref(), Some("probe-procs"));
    let project = processes[1].project().expect("in a repository");
    assert_eq!(
        (project.name.as_str(), project.worktree.as_ref()),
        ("rinchmon", None)
    );
    assert_eq!(processes[2].project(), None);

    // It moved out; the folder is read again on a refresh.
    fake_process(
        &dir,
        &FakeProcess {
            cwd: Some("/home/user"),
            ..session
        },
    );
    let refresh = Reads {
        refresh: true,
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &refresh).expect("lists");
    assert_eq!(processes[0].cwd(), Ok("/home/user"));
    assert_eq!(processes[0].project(), None);
}

#[test]
fn waiting_not_asked_for_is_forgotten() {
    let mut reader = ProcessReader::new(&desktop());
    let asked = Reads {
        waiting_of: &[DESKTOP_APP],
        ..Reads::default()
    };
    let at = Instant::now();
    for second in [0, 1] {
        reader
            .sample(at + Duration::from_secs(second), &asked)
            .expect("lists");
    }
    assert!(
        find(reader.processes(), DESKTOP_APP)
            .load()
            .waiting
            .is_some(),
        "known while asked for"
    );
    reader
        .sample(at + Duration::from_secs(2), &Reads::default())
        .expect("lists");
    assert_eq!(
        find(reader.processes(), DESKTOP_APP).load().waiting,
        None,
        "not left standing"
    );
    reader
        .sample(at + Duration::from_secs(3), &asked)
        .expect("lists");
    assert_eq!(
        find(reader.processes(), DESKTOP_APP).load().waiting,
        None,
        "nothing current to take the next read against"
    );
}
