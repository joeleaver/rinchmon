//! Processes: some starting and some ending on every sample, and some of
//! those running using CPU time, as on a machine where builds and shells
//! come and go.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::files::{entries, replace};
use super::{Mover, Random};

/// The processes started by the churn that are running at once, beside
/// the fixture's own, unless a test asks for more.
pub(crate) const RUNNING: usize = 40;

/// The least processes started, and as many ended, on each sample once
/// all that run at once are.
const PER_SAMPLE: usize = 2;

/// The samples over which the churn starts all that run at once: it
/// starts a twentieth of them on each sample, and at least
/// [`PER_SAMPLE`], and ends as many once all are running.
const RAMP: usize = 20;

/// Processes given CPU time on each sample.
const BUSY: usize = 4;

/// Starts and ends processes under `/proc`, copies of the fixture's own
/// user processes under new pids, and gives running ones CPU time. A
/// process is put in place whole (built under a hidden name, then renamed
/// to its pid) and taken away whole (renamed to a hidden name, then
/// removed), so the sampler sees it all or not at all, as it sees a real
/// process start and end.
pub(crate) struct Processes {
    /// The fixture's user processes, copied for each new one.
    templates: Vec<PathBuf>,
    /// The processes the churn started that are running, oldest first.
    running: VecDeque<u32>,
    /// How many run at once before more start: one sample's starts more
    /// at most.
    most: usize,
    /// How many start, and once `most` run, end, on each sample.
    per_sample: usize,
    /// The pid the next process takes.
    next_pid: u32,
    /// The start time the next process takes, in clock ticks after boot.
    next_start: u64,
}

impl Processes {
    /// The processes of the copy at `root`: the fixture's user processes
    /// as templates, `most` of them to run at once. A fixture without any
    /// (no `/proc`, or kernel threads alone) has none to start.
    pub(crate) fn capture(root: &Path, most: usize) -> io::Result<Self> {
        let per_sample = PER_SAMPLE.max(most / RAMP);
        let mut templates = Vec::new();
        let mut highest = 0;
        for path in entries(&root.join("proc"))? {
            let Some(pid) = pid_of(&path) else {
                continue;
            };
            highest = highest.max(pid);
            let status = fs::read_to_string(path.join("status")).unwrap_or_default();
            let user = status.lines().any(|line| line.starts_with("Kthread:\t0"));
            if user && path.join("stat").is_file() {
                templates.push(path);
            }
        }
        let uptime = fs::read_to_string(root.join("proc/uptime")).unwrap_or_default();
        let seconds: f64 = uptime
            .split_ascii_whitespace()
            .next()
            .and_then(|seconds| seconds.parse().ok())
            .unwrap_or(0.0);
        Ok(Self {
            templates,
            running: VecDeque::with_capacity(most + per_sample),
            most,
            per_sample,
            next_pid: highest.saturating_add(1_000),
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "an uptime is positive and far below 2^64 ticks"
            )]
            next_start: (seconds * 100.0) as u64,
        })
    }
}

impl Mover for Processes {
    fn step(&mut self, root: &Path, random: &mut Random) -> io::Result<()> {
        if self.templates.is_empty() {
            return Ok(());
        }
        let proc = root.join("proc");
        while self.running.len() >= self.most {
            let Some(pid) = self.running.pop_front() else {
                break;
            };
            end(&proc, pid)?;
        }
        for _ in 0..self.per_sample {
            let pick = usize::try_from(random.below(self.templates.len() as u64)).unwrap_or(0);
            let pid = self.next_pid;
            start(&self.templates[pick], &proc, pid, self.next_start)?;
            self.running.push_back(pid);
            self.next_pid += 1;
            self.next_start += 1;
        }
        for _ in 0..BUSY {
            let pick = usize::try_from(random.below(self.running.len() as u64)).unwrap_or(0);
            if let Some(&pid) = self.running.get(pick) {
                run(&proc.join(pid.to_string()), 1 + random.below(50))?;
            }
        }
        Ok(())
    }
}

/// The pid a `/proc` entry names, if it names one.
fn pid_of(path: &Path) -> Option<u32> {
    path.file_name()?.to_str()?.parse().ok()
}

/// Starts process `pid` under `proc`: a copy of `template` with one
/// thread, started `started` ticks after boot.
fn start(template: &Path, proc: &Path, pid: u32, started: u64) -> io::Result<()> {
    let building = proc.join(format!(".start-{pid}"));
    fs::create_dir(&building)?;
    for name in ["cgroup", "cmdline", "io", "schedstat", "smaps_rollup"] {
        match fs::copy(template.join(name), building.join(name)) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if let Ok(folder) = fs::read_link(template.join("cwd")) {
        std::os::unix::fs::symlink(folder, building.join("cwd"))?;
    }
    let stat = fs::read_to_string(template.join("stat"))?;
    fs::write(building.join("stat"), new_stat(&stat, pid, started)?)?;
    let status = fs::read_to_string(template.join("status"))?;
    fs::write(building.join("status"), new_status(&status, pid))?;
    let thread = building.join("task").join(pid.to_string());
    fs::create_dir_all(&thread)?;
    if let Ok(schedstat) = fs::read(template.join("schedstat")) {
        fs::write(thread.join("schedstat"), schedstat)?;
    }
    fs::rename(&building, proc.join(pid.to_string()))
}

/// Ends process `pid` under `proc`.
fn end(proc: &Path, pid: u32) -> io::Result<()> {
    let gone = proc.join(format!(".end-{pid}"));
    fs::rename(proc.join(pid.to_string()), &gone)?;
    fs::remove_dir_all(gone)
}

/// Gives the process at `dir` `ticks` more of user time.
pub(crate) fn run(dir: &Path, ticks: u64) -> io::Result<()> {
    let stat = fs::read_to_string(dir.join("stat"))?;
    let (head, fields) = split_stat(&stat)?;
    let mut fields: Vec<String> = fields.split_ascii_whitespace().map(str::to_owned).collect();
    // `utime` is the 14th field; the 3rd is the first after the name.
    let utime: u64 = fields
        .get(11)
        .and_then(|utime| utime.parse().ok())
        .unwrap_or(0);
    fields[11] = (utime + ticks).to_string();
    replace(&dir.join("stat"), &format!("{head} {}\n", fields.join(" ")))
}

/// A copy of `stat` for process `pid`, with one thread, started `started`
/// ticks after boot.
fn new_stat(stat: &str, pid: u32, started: u64) -> io::Result<String> {
    let (head, fields) = split_stat(stat)?;
    let (_, name) = head
        .split_once(' ')
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a stat starts with its pid"))?;
    let mut fields: Vec<&str> = fields.split_ascii_whitespace().collect();
    let (threads, started) = ("1".to_owned(), started.to_string());
    // `num_threads` is the 20th field and `starttime` the 22nd.
    if fields.len() > 19 {
        fields[17] = &threads;
        fields[19] = &started;
    }
    let mut out = String::with_capacity(stat.len() + 16);
    write!(out, "{pid} {name} {}", fields.join(" ")).map_err(io::Error::other)?;
    out.push('\n');
    Ok(out)
}

/// A copy of `status` for process `pid`, with one thread.
fn new_status(status: &str, pid: u32) -> String {
    let mut out = String::with_capacity(status.len() + 16);
    for line in status.lines() {
        match line.split_once(':').map(|(key, _)| key) {
            Some(key @ ("Pid" | "Tgid")) => {
                out.push_str(key);
                out.push_str(":\t");
                out.push_str(&pid.to_string());
            }
            Some("Threads") => out.push_str("Threads:\t1"),
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

/// A `stat` line cut after its name, which may hold spaces and brackets:
/// the pid and name, and the fields after.
fn split_stat(stat: &str) -> io::Result<(&str, &str)> {
    let end = stat
        .rfind(')')
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a stat ends its name"))?;
    Ok((&stat[..=end], stat[end + 1..].trim()))
}
