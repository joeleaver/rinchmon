//! Measures what reading every process costs on this machine: each read on
//! its own, then the sampler's plan ([`ProcessPlan`]) at one sample a
//! second, as a monitor runs it.
//!
//! Run it with `cargo run --release -p rinchmon-probe --example
//! process_cost`. The first argument sets the samples for each read
//! (default 20), the second how many seconds the plan runs (default 60;
//! 0 leaves it out), the third how many of the biggest processes stand for
//! the rows on screen, whose waiting is read (default 20).

use std::time::{Duration, Instant};

use rinchmon_probe::apps::{AppTracker, CgroupReads};
use rinchmon_probe::process::{Part, Process, ProcessReader, Reads};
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
    let every: Vec<u32> = processes.iter().map(Process::pid).collect();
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
        plan(&source, seconds, &on_screen);
    }
    Ok(())
}

/// The pids of the `rows` processes with the most resident memory, in
/// increasing order.
fn biggest(processes: &[Process], rows: usize) -> Vec<u32> {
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

/// Runs the sampler's plan at one sample a second for `seconds`, with the
/// waiting of `on_screen` asked for, and reports what a sample costs beside
/// the system-wide collectors alone.
fn plan(source: &Source, seconds: u32, on_screen: &[u32]) {
    let demand = SharedDemand::default();
    demand.set(|demand| demand.waiting_of.extend_from_slice(on_screen));
    let mut system = Collectors::new(source);
    let mut with = Collectors::new(source).with_processes(source, ProcessPlan::default(), demand);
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
        let _sample = with.take(taking, false);
        let took_both = taking.elapsed();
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
