//! Records the processes whose threads report more run delay than they can
//! have had: the kernel's over-count that the app tree's Waiting column
//! bounds ([`rinchmon_probe::process::run_delay`]).
//!
//! Each interval it reads every thread of every process (`schedstat` for
//! the run delay, `stat` for the state), and for each process whose
//! threads' run delays grew by more than threads × interval, it prints
//! every thread that waited: its growth, and its state at this read and
//! at the one before. A thread that was asleep (`S`) at the read before
//! and reports more than the interval was not waiting for a CPU then, so
//! some of its report is the over-count.
//!
//! It is a tool for capturing evidence, not part of the app: reading every
//! thread each interval costs several percent of a CPU on a busy machine.
//! See `docs/run-delay-recorder.md` for how to run it.
//!
//! Run it with `cargo run --release -p rinchmon-probe --example
//! run_delay_recorder`. The first argument is the interval in milliseconds
//! (default 1000), the second how many seconds to run (default 0: until
//! stopped).

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write as _};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rinchmon_probe::process::run_delay::RunDelays;
use rinchmon_probe::process::{ProcessState, parse_schedstat, parse_stat};

/// One thread at a read.
#[derive(Debug, Clone, Copy)]
struct Thread {
    tid: u32,
    delay_ns: u64,
    state: ProcessState,
}

/// One process at a read: its name, and its threads in order of tid.
#[derive(Debug, Default)]
struct Read {
    comm: String,
    threads: Vec<Thread>,
    delays: RunDelays,
}

fn main() -> io::Result<()> {
    let arg = |index: usize, default: u64| {
        std::env::args()
            .nth(index)
            .and_then(|arg| arg.parse().ok())
            .unwrap_or(default)
    };
    let interval = Duration::from_millis(arg(1, 1000).max(10));
    let seconds = arg(2, 0);
    let stop = (seconds > 0).then(|| Instant::now() + Duration::from_secs(seconds));

    let out = io::stdout();
    let mut out = out.lock();
    writeln!(
        out,
        "# run_delay recorder: kernel {}, uptime {}, interval {} ms",
        fs::read_to_string("/proc/sys/kernel/osrelease")
            .unwrap_or_default()
            .trim(),
        fs::read_to_string("/proc/uptime")
            .unwrap_or_default()
            .split_whitespace()
            .next()
            .unwrap_or("?"),
        interval.as_millis(),
    )?;
    writeln!(
        out,
        "# each flagged process: time, pid, name, threads, reported s, bound s;"
    )?;
    writeln!(
        out,
        "# then each thread that waited: tid, growth s, state before, state now"
    )?;
    out.flush()?;

    let mut earlier: HashMap<u32, Read> = HashMap::new();
    let mut then = Instant::now();
    read_all(&mut earlier);
    let mut flagged = 0u64;
    loop {
        std::thread::sleep(interval.saturating_sub(then.elapsed()));
        let at = Instant::now();
        let mut now = HashMap::with_capacity(earlier.len());
        read_all(&mut now);
        let elapsed = at - then;
        for (pid, read) in &now {
            if let Some(before) = earlier.get(pid)
                && report(&mut out, *pid, read, before, elapsed)?
            {
                flagged += 1;
            }
        }
        out.flush()?;
        earlier = now;
        then = at;
        if stop.is_some_and(|stop| at >= stop) {
            break;
        }
    }
    writeln!(out, "# done: {flagged} flagged")?;
    Ok(())
}

/// Reads every process and its threads into `reads`. A process or thread
/// that ends while it is read is left out.
fn read_all(reads: &mut HashMap<u32, Read>) {
    let Ok(entries) = fs::read_dir("/proc") else {
        return;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        let mut read = Read::default();
        if read_process(pid, &mut read) {
            reads.insert(pid, read);
        }
    }
}

/// Reads process `pid`'s threads into `read`; `false` when it has none
/// that could be read (it ended, or the kernel has no `schedstat`).
fn read_process(pid: u32, read: &mut Read) -> bool {
    let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else {
        return false;
    };
    for task in tasks.flatten() {
        let Some(tid) = task.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        let base = format!("/proc/{pid}/task/{tid}");
        let Some(sched) = fs::read_to_string(format!("{base}/schedstat"))
            .ok()
            .and_then(|text| parse_schedstat(&text).ok())
        else {
            continue;
        };
        let stat = fs::read_to_string(format!("{base}/stat")).unwrap_or_default();
        let (state, comm) = match parse_stat(&stat) {
            Ok((stat, comm)) => (stat.state, comm),
            Err(_) => (ProcessState::Other(b'?'), "?"),
        };
        if tid == pid || read.comm.is_empty() {
            comm.clone_into(&mut read.comm);
        }
        read.threads.push(Thread {
            tid,
            delay_ns: sched.wait_ns,
            state,
        });
    }
    read.threads.sort_unstable_by_key(|thread| thread.tid);
    for thread in &read.threads {
        read.delays.push(thread.tid, thread.delay_ns);
    }
    !read.threads.is_empty()
}

/// Prints process `pid` if its threads report more than they can have
/// waited in `interval` since `before`, as the app tree's check decides
/// it; `true` when it did.
fn report(
    out: &mut impl io::Write,
    pid: u32,
    now: &Read,
    before: &Read,
    interval: Duration,
) -> io::Result<bool> {
    let waited = now.delays.waited_since(&before.delays, interval);
    if !waited.bounded {
        return Ok(false);
    }
    let mut grown: Vec<(Thread, Option<ProcessState>, u64)> = now
        .threads
        .iter()
        .map(|thread| {
            let earlier = before
                .threads
                .binary_search_by_key(&thread.tid, |t| t.tid)
                .ok()
                .map(|index| before.threads[index]);
            let growth = match earlier {
                Some(then) if then.delay_ns <= thread.delay_ns => thread.delay_ns - then.delay_ns,
                _ => thread.delay_ns,
            };
            (*thread, earlier.map(|then| then.state), growth)
        })
        .filter(|&(_, _, growth)| growth > 0)
        .collect();
    grown.sort_unstable_by_key(|&(_, _, growth)| std::cmp::Reverse(growth));
    let reported: u64 = grown.iter().map(|&(_, _, growth)| growth).sum();
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    writeln!(
        out,
        "{}.{:03} pid {pid} {} threads {} reported {:.3} s bound {:.3} s",
        time.as_secs(),
        time.subsec_millis(),
        now.comm,
        now.threads.len(),
        seconds(reported),
        seconds(waited.ns),
    )?;
    for (thread, state_before, growth) in grown {
        writeln!(
            out,
            "  tid {} grew {:.3} s state {} -> {}",
            thread.tid,
            seconds(growth),
            state_before.map_or("new".to_owned(), letter),
            letter(thread.state),
        )?;
    }
    Ok(true)
}

/// `ns` nanoseconds as seconds.
#[expect(
    clippy::cast_precision_loss,
    reason = "a printed figure needs no more than f64's precision"
)]
fn seconds(ns: u64) -> f64 {
    ns as f64 / 1e9
}

/// The kernel's letter for `state`.
fn letter(state: ProcessState) -> String {
    match state {
        ProcessState::Running => "R".into(),
        ProcessState::Sleeping => "S".into(),
        ProcessState::DiskSleep => "D".into(),
        ProcessState::Zombie => "Z".into(),
        ProcessState::Stopped => "T".into(),
        ProcessState::TracingStop => "t".into(),
        ProcessState::Dead => "X".into(),
        ProcessState::Idle => "I".into(),
        ProcessState::Other(byte) => char::from(byte).to_string(),
    }
}
