//! Measures what a sample of every process costs on this machine: each
//! optional read on its own, everything at once, and the plan a monitor
//! would use at 1 Hz.
//!
//! Run it with `cargo run --release -p rinchmon-probe --example
//! process_cost`; a number as the first argument sets the samples per plan
//! (default 20).

use std::time::{Duration, Instant};

use rinchmon_probe::apps::AppTracker;
use rinchmon_probe::process::{ProcessReader, Reads};
use rinchmon_probe::{ProbeError, Source};

/// How many rows a person might have expanded, for the plan at 1 Hz.
const EXPANDED: usize = 5;

/// One sample in this many reads the expanded rows' `smaps_rollup`, in the
/// plan at 1 Hz.
const MEMORY_EVERY: u32 = 5;

/// One sample in this many reads every working folder and cgroup again,
/// in the plan at 1 Hz.
const REFRESH_EVERY: u32 = 10;

fn main() -> Result<(), ProbeError> {
    let samples: u32 = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .unwrap_or(20)
        .max(1);
    let source = Source::live();
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &Reads::default())?;
    let threads: u32 = processes.iter().map(|process| process.stat().threads).sum();
    let kernel = processes
        .iter()
        .filter(|process| process.stat().kernel_thread)
        .count();
    // The biggest processes stand for the rows a person expanded.
    let mut biggest: Vec<(u64, u32)> = processes
        .iter()
        .map(|process| (process.ram(), process.pid()))
        .collect();
    biggest.sort_unstable_by(|a, b| b.cmp(a));
    let expanded: Vec<u32> = biggest.iter().take(EXPANDED).map(|&(_, pid)| pid).collect();
    println!(
        "{} processes ({kernel} kernel threads), {threads} threads, {samples} samples a plan\n",
        processes.len()
    );

    let plans = [
        ("stat + status", Reads::default()),
        (
            "+ cwd and cgroup",
            Reads {
                refresh: true,
                ..Reads::default()
            },
        ),
        (
            "+ every thread's schedstat",
            Reads {
                waiting: true,
                ..Reads::default()
            },
        ),
        (
            "+ every smaps_rollup",
            Reads {
                memory: true,
                ..Reads::default()
            },
        ),
        (
            "everything, every process",
            Reads {
                waiting: true,
                memory: true,
                refresh: true,
                memory_of: &[],
            },
        ),
    ];
    for (name, reads) in plans {
        let (mean, worst) = time(samples, |_| reader.sample(Instant::now(), &reads).map(drop))?;
        report(name, mean, worst);
    }
    let (mean, worst) = time(samples, |sample| {
        let reads = Reads {
            waiting: true,
            memory: false,
            memory_of: if sample % MEMORY_EVERY == 0 {
                &expanded
            } else {
                &[]
            },
            refresh: sample % REFRESH_EVERY == 0,
        };
        reader.sample(Instant::now(), &reads).map(drop)
    })?;
    report("at 1 Hz: waits, 5 rows' PSS/5 s", mean, worst);

    let mut apps = AppTracker::new(&source, 600);
    let mut grouping = Duration::ZERO;
    for _ in 0..samples {
        let at = Instant::now();
        let processes = reader.sample(at, &Reads::default())?;
        let start = Instant::now();
        apps.update(processes, at);
        grouping += start.elapsed();
    }
    println!(
        "{:<32} {:>7.2} ms a sample, {} apps",
        "grouping, cgroups and trees",
        ms(grouping / samples),
        apps.apps().len()
    );
    let read: usize = reader
        .processes()
        .iter()
        .filter(|process| {
            !process.stat().kernel_thread
                && process.memory().is_some_and(|(_, detail)| detail.is_ok())
        })
        .count();
    println!("\n{read} processes' smaps_rollup could be read without privilege");
    println!("the {EXPANDED} rows: the biggest processes, pids {expanded:?}");
    Ok(())
}

/// The mean and worst time of `samples` calls of `sample`.
fn time(
    samples: u32,
    mut sample: impl FnMut(u32) -> Result<(), ProbeError>,
) -> Result<(Duration, Duration), ProbeError> {
    let mut total = Duration::ZERO;
    let mut worst = Duration::ZERO;
    for index in 0..samples {
        let start = Instant::now();
        sample(index)?;
        let took = start.elapsed();
        total += took;
        worst = worst.max(took);
    }
    Ok((total / samples, worst))
}

fn report(name: &str, mean: Duration, worst: Duration) {
    println!(
        "{name:<32} {:>7.2} ms a sample (worst {:.2} ms)",
        ms(mean),
        ms(worst)
    );
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
