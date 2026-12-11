//! Measures what reading every process costs on this machine: each read on
//! its own, then the sampler's plan ([`ProcessPlan`]) at one sample a
//! second, as a monitor runs it.
//!
//! Run it with `cargo run --release -p rinchmon-probe --example
//! process_cost`. The first argument sets the samples for each read
//! (default 20), the second how many seconds the plan runs (default 60;
//! 0 leaves it out), the third how many of the biggest processes stand for
//! the rows on screen, whose waiting is read (default 20), the fourth how
//! many MiB of resident memory the plan reads proportional memory through
//! a sample, the fifth after how many seconds a process's proportional
//! memory is read again however little it moved, the sixth the most
//! processes read a sample (all three default [`MemoryPlan`]'s).

use std::time::{Duration, Instant};

use rinchmon_probe::apps::{AppTracker, CgroupReads};
use rinchmon_probe::process::{MemoryPlan, Part, Process, ProcessReader, Reads};
use rinchmon_probe::sampler::{Collectors, ProcessPlan, SharedDemand};
use rinchmon_probe::{ProbeError, Source};

fn main() -> Result<(), ProbeError> {
    let arg = |index: usize, default: u32| {
        std::env::args()
            .nth(index)
            .and_then(|arg| arg.parse().ok())
            .unwrap_or(default)
    };
    let samples = arg(1, 20).max(1);
    let seconds = arg(2, 60);
    let rows = arg(3, 20) as usize;
    let default_mib =
        u32::try_from(MemoryPlan::default().bytes_per_sample >> 20).unwrap_or(u32::MAX);
    let default_age = u32::try_from(MemoryPlan::default().max_age.as_secs()).unwrap_or(u32::MAX);
    let memory = MemoryPlan {
        bytes_per_sample: u64::from(arg(4, default_mib)) << 20,
        max_age: Duration::from_secs(u64::from(arg(5, default_age))),
        per_sample: arg(
            6,
            u32::try_from(MemoryPlan::default().per_sample).unwrap_or(u32::MAX),
        ) as usize,
        ..MemoryPlan::default()
    };
    let source = Source::live();
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &Reads::default())?;
    let threads: u32 = processes.iter().map(|process| process.stat().threads).sum();
    let kernel = processes
        .iter()
        .filter(|process| process.stat().kernel_thread)
        .count();
    println!(
        "{} processes ({kernel} kernel threads), {threads} threads\n",
        processes.len()
    );
    let on_screen = biggest(processes, rows);
    let every: Vec<u32> = processes.iter().map(|process| process.pid()).collect();
    each_read(&mut reader, samples, &every, &on_screen)?;

    let mut apps = AppTracker::new(&source, 600);
    for (reads, name) in [
        (CgroupReads::New, "grouping into apps"),
        (CgroupReads::Usage, "grouping, with cgroups' use"),
        (CgroupReads::All, "grouping, with all cgroup files"),
    ] {
        let mut grouping = Duration::ZERO;
        for _ in 0..samples {
            let at = Instant::now();
            let processes = reader.sample(at, &Reads::default())?;
            let start = Instant::now();
            apps.update(processes, at, reads);
            grouping += start.elapsed();
        }
        report(name, grouping / samples, None);
    }
    println!("  ({} apps)", apps.apps().len());
    if seconds > 0 {
        plan(&source, seconds, &on_screen, memory);
    }
    Ok(())
}

/// The pids of the `rows` processes with the most resident memory, in
/// increasing order.
fn biggest(processes: &[Box<Process>], rows: usize) -> Vec<u32> {
    let mut biggest: Vec<(u64, u32)> = processes
        .iter()
        .map(|process| (process.resident(), process.pid()))
        .collect();
    biggest.sort_unstable_by(|a, b| b.cmp(a));
    let mut pids: Vec<u32> = biggest.iter().take(rows).map(|&(_, pid)| pid).collect();
    pids.sort_unstable();
    pids
}

/// Times each read on its own.
fn each_read(
    reader: &mut ProcessReader,
    samples: u32,
    every: &[u32],
    on_screen: &[u32],
) -> Result<(), ProbeError> {
    let reads = [
        ("stat", Reads::default()),
        (
            "+ status, cwd and cgroup",
            Reads {
                refresh: true,
                ..Reads::default()
            },
        ),
        (
            "+ waiting of the rows' threads",
            Reads {
                waiting_of: on_screen,
                ..Reads::default()
            },
        ),
        (
            "+ waiting of every thread",
            Reads {
                waiting_of: every,
                ..Reads::default()
            },
        ),
        (
            "+ every smaps_rollup",
            Reads {
                memory: Some(Part::ALL),
                ..Reads::default()
            },
        ),
    ];
    for (name, reads) in reads {
        let (mean, worst) = time(samples, || reader.sample(Instant::now(), &reads).map(drop))?;
        report(name, mean, Some(worst));
    }
    let read = reader
        .processes()
        .iter()
        .filter(|process| process.memory().is_some_and(|(_, detail)| detail.is_ok()))
        .count();
    println!("  ({read} processes' smaps_rollup could be read without privilege)");
    Ok(())
}

/// Runs the sampler's plan, reading proportional memory as `memory` says,
/// at one sample a second for `seconds`, with the waiting of `on_screen`
/// asked for, and reports what a sample costs beside
/// the system-wide collectors alone.
fn plan(source: &Source, seconds: u32, on_screen: &[u32], memory: MemoryPlan) {
    let demand = SharedDemand::default();
    demand.set(|demand| demand.waiting_of.extend_from_slice(on_screen));
    let mut system = Collectors::new(source);
    let mut with = Collectors::new(source).with_processes(
        source,
        ProcessPlan {
            memory,
            ..ProcessPlan::default()
        },
        demand,
    );
    let (mut alone, mut both) = (Duration::ZERO, Duration::ZERO);
    let (mut first, mut worst) = (Duration::ZERO, Duration::ZERO);
    let start = Instant::now();
    for second in 0..seconds {
        let due = start + Duration::from_secs(u64::from(second));
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let taking = Instant::now();
        let _sample = system.take(taking, false);
        let took = taking.elapsed();
        let taking = Instant::now();
        let sample = with.take(taking, false);
        let took_both = taking.elapsed();
        if second + 1 == seconds
            && let Some(Ok(processes)) = sample.processes
        {
            staleness(processes.processes, taking);
        }
        if second == 0 {
            first = took_both.saturating_sub(took);
        } else {
            alone += took;
            both += took_both;
            worst = worst.max(took_both.saturating_sub(took));
        }
    }
    let samples = seconds.saturating_sub(1).max(1);
    println!(
        "\nthe sampler's plan at 1 Hz, {seconds} s, {} rows' waiting:",
        on_screen.len()
    );
    report("system collectors alone", alone / samples, None);
    report(
        "processes beside them",
        both.saturating_sub(alone) / samples,
        Some(worst),
    );
    report("  the first sample", first, None);
    let busy = both.as_secs_f64() / f64::from(samples);
    println!("  everything: {:.2} % of one CPU", busy * 100.0);
}

/// How old the proportional memory of `processes` is at `at`: the median,
/// the 95th percentile and the oldest, over the processes it could be read
/// for; how many show their resident memory because it has not been read
/// yet, or cannot be; and how many are kernel threads, which have none.
fn staleness(processes: &[Box<Process>], at: Instant) {
    let mut ages: Vec<Duration> = Vec::with_capacity(processes.len());
    let (mut unread, mut unreadable, mut kernel) = (0, 0, 0);
    for process in processes {
        if process.stat().kernel_thread {
            kernel += 1;
            continue;
        }
        match process.memory() {
            Some((read, Ok(_))) => ages.push(at.saturating_duration_since(read)),
            Some((_, Err(_))) => unreadable += 1,
            None => unread += 1,
        }
    }
    ages.sort_unstable();
    let at_share =
        |share: usize| ages.get((ages.len() * share / 100).min(ages.len().saturating_sub(1)));
    println!(
        "  proportional memory of {} processes: median {:.0?} old, 95 % within {:.0?}, oldest {:.0?}; {unread} not read yet, {unreadable} that cannot be (another user's), {kernel} kernel threads without any",
        ages.len(),
        at_share(50).copied().unwrap_or_default(),
        at_share(95).copied().unwrap_or_default(),
        ages.last().copied().unwrap_or_default(),
    );
}

/// The mean and worst time of `samples` calls of `sample`.
fn time(
    samples: u32,
    mut sample: impl FnMut() -> Result<(), ProbeError>,
) -> Result<(Duration, Duration), ProbeError> {
    let mut total = Duration::ZERO;
    let mut worst = Duration::ZERO;
    for _ in 0..samples {
        let start = Instant::now();
        sample()?;
        let took = start.elapsed();
        total += took;
        worst = worst.max(took);
    }
    Ok((total / samples, worst))
}

fn report(name: &str, mean: Duration, worst: Option<Duration>) {
    match worst {
        Some(worst) => println!(
            "{name:<32} {:>7.2} ms a sample (worst {:.2} ms)",
            ms(mean),
            ms(worst)
        ),
        None => println!("{name:<32} {:>7.2} ms a sample", ms(mean)),
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
