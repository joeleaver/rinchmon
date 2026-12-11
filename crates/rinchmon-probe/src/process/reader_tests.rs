use std::io::ErrorKind;
use std::time::Duration;

use super::*;
use crate::error::Unavailable;
use crate::process::kept::live_budget;
use crate::test_support::{FakeProcess, desktop, fake_process, scratch, write};

const SESSION: u32 = 2_537_086;
const WRAPPER: u32 = 2_537_082;
const KTHREADD: u32 = 2;
const USER_MANAGER: u32 = 2_514;

fn find(processes: &[Box<Process>], pid: u32) -> &Process {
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
    let pids: Vec<u32> = processes.iter().map(|process| process.pid()).collect();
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
        Err(Unavailable::Unreadable(ErrorKind::NotFound)),
        "a kernel thread's cgroup is not read: it stays where it started"
    );
    assert!(kthreadd.status().is_ok_and(|status| status.uid == 0));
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
        .map(|process| process.pid())
        .collect();
    assert_eq!(pids, [10, 30]);
    assert_eq!(reader.ended(), [(20, 1_000)]);

    // Listed, then gone before its `stat` was read: left out, not an error.
    std::fs::remove_file(dir.path().join("proc/30/stat")).expect("removed");
    let pids: Vec<u32> = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists")
        .iter()
        .map(|process| process.pid())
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
fn resident_memory_every_sample_and_status_with_proportional_memory() {
    let (dir, source) = scratch();
    let shell = FakeProcess {
        pid: 50,
        rss_kib: 4_096,
        ..FakeProcess::default()
    };
    fake_process(&dir, &shell);
    let rollup = "Rss: 4096 kB\nPss: 2048 kB\n";
    write(&dir, "proc/50/smaps_rollup", rollup);
    let mut reader = ProcessReader::new(&source);
    let memory = Reads {
        memory_of: &[50],
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &memory).expect("lists");
    assert_eq!(processes[0].resident(), 4 << 20);
    assert_eq!(processes[0].status().map(|status| status.rss), Ok(4 << 20));
    let grown = |rss_kib| {
        fake_process(&dir, &FakeProcess { rss_kib, ..shell });
        write(&dir, "proc/50/smaps_rollup", rollup);
    };
    grown(8_192);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].resident(), 8 << 20, "from `stat`");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(4 << 20),
        "`status` is not read again on every sample"
    );
    let refresh = Reads {
        refresh: true,
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &refresh).expect("lists");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(4 << 20),
        "nor when the folders are, for a process measured"
    );
    let processes = reader.sample(Instant::now(), &memory).expect("lists");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(8 << 20),
        "but with its proportional memory"
    );
}

#[test]
fn a_process_whose_proportional_memory_cannot_be_read_has_its_swap_refreshed() {
    let (dir, source) = scratch();
    // No `smaps_rollup`: another user's process, without privilege.
    let daemon = FakeProcess {
        pid: 60,
        rss_kib: 4_096,
        ..FakeProcess::default()
    };
    fake_process(&dir, &daemon);
    let mut reader = ProcessReader::new(&source);
    let memory = Reads {
        memory_of: &[60],
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &memory).expect("lists");
    assert!(
        processes[0]
            .memory()
            .is_some_and(|(_, detail)| detail.is_err())
    );
    fake_process(
        &dir,
        &FakeProcess {
            rss_kib: 8_192,
            ..daemon
        },
    );
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].status().map(|status| status.rss), Ok(4 << 20));
    let refresh = Reads {
        refresh: true,
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &refresh).expect("lists");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(8 << 20),
        "its swap and memory parts come from `status` alone, so a refresh reads it"
    );
}

#[test]
fn a_new_program_reads_its_command_line_and_status_again() {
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
    assert!(reader.processes()[0].is_new(), "first read");
    // It ran `exec cargo build`: the same pid and start, a new name, and
    // more memory.
    fake_process(
        &dir,
        &FakeProcess {
            comm: "cargo",
            args: &["cargo", "build"],
            rss_kib: 8_192,
            ..shell
        },
    );
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].args().collect::<Vec<_>>(), ["cargo", "build"]);
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(8 << 20),
        "its `status` is read again too"
    );
    assert!(
        !processes[0].is_new(),
        "the same process, running another program"
    );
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
fn a_reader_keeps_one_file_for_each_process_it_read_and_no_more() {
    let source = Source::live();
    // The budget a reader of the live system has, which raises this
    // process's limit to make room for it, as the app's does.
    for budget in [live_budget(), 5, 0] {
        let mut reader = ProcessReader::keeping(&source, budget);
        let mut child = std::process::Command::new("sleep")
            .arg("600")
            .spawn()
            .expect("sleep runs");
        for _ in 0..2 {
            let count = reader
                .sample(Instant::now(), &Reads::default())
                .expect("lists")
                .len();
            assert_eq!(reader.files.kept.open(), count.min(budget));
            assert!(count > 5, "{count} processes");
        }
        // An ended process's file is closed on the sample after.
        let pid = child.id();
        child.kill().unwrap();
        child.wait().unwrap();
        let processes = reader
            .sample(Instant::now(), &Reads::default())
            .expect("lists");
        assert!(processes.iter().all(|process| process.pid() != pid));
        let count = processes.len();
        assert_eq!(reader.files.kept.open(), count.min(budget));
        assert_eq!(
            reader.stat_files.iter().flatten().count(),
            reader.files.kept.open()
        );
    }
}
