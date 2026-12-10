//! Pure parsers for the files under `/proc/<pid>/`.

use crate::error::ParseError;
use crate::parse::counter;

/// The kernel's flag for a kernel thread (`PF_KTHREAD`) in the `flags`
/// field of `/proc/<pid>/stat`.
const PF_KTHREAD: u64 = 0x0020_0000;

/// What a process is doing, from the state letter of `/proc/<pid>/stat`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ProcessState {
    /// Running or ready to run (`R`).
    Running,
    /// Asleep until something wakes it (`S`).
    #[default]
    Sleeping,
    /// Asleep and not to be interrupted, usually waiting for I/O (`D`).
    DiskSleep,
    /// Ended, waiting for its parent to collect it (`Z`).
    Zombie,
    /// Stopped by a signal (`T`).
    Stopped,
    /// Stopped by a debugger (`t`).
    TracingStop,
    /// Dying (`X`).
    Dead,
    /// A kernel thread with nothing to do (`I`).
    Idle,
    /// A letter this list does not know, as the kernel wrote it.
    Other(u8),
}

impl ProcessState {
    fn from_letter(letter: u8) -> Self {
        match letter {
            b'R' => Self::Running,
            b'S' => Self::Sleeping,
            b'D' => Self::DiskSleep,
            b'Z' => Self::Zombie,
            b'T' => Self::Stopped,
            b't' => Self::TracingStop,
            b'X' | b'x' => Self::Dead,
            b'I' => Self::Idle,
            other => Self::Other(other),
        }
    }
}

/// The fields of `/proc/<pid>/stat` (or `/proc/<pid>/task/<tid>/stat`) the
/// probe uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcStat {
    /// What it is doing.
    pub state: ProcessState,
    /// Its parent's pid: 0 for the first process and for the kernel's
    /// thread starter.
    pub ppid: u32,
    /// Whether it is a kernel thread, with no user code and no memory of
    /// its own.
    pub kernel_thread: bool,
    /// Clock ticks spent running its own code, every thread together.
    pub user_ticks: u64,
    /// Clock ticks spent in the kernel on its behalf, every thread
    /// together.
    pub system_ticks: u64,
    /// Its nice value, from -20 (favoured) to 19 (yielding).
    pub nice: i8,
    /// How many threads it has.
    pub threads: u32,
    /// When it started, in clock ticks after boot. With the pid, this tells
    /// a process apart from a later one that reuses its pid.
    pub start_ticks: u64,
    /// Clock ticks it spent blocked on block I/O, counted only while the
    /// kernel's delay accounting is on (`kernel.task_delayacct`, off by
    /// default). In a process's own file this counts its main thread
    /// alone.
    pub blkio_ticks: u64,
}

impl ProcStat {
    /// Clock ticks it has run, its own code and the kernel's together.
    #[must_use]
    pub fn cpu_ticks(&self) -> u64 {
        self.user_ticks + self.system_ticks
    }
}

/// Parses `/proc/<pid>/stat` into the fields the probe uses, and the
/// command name (`comm`) it gives.
///
/// The name sits between the first `(` and the last `)`, since it may hold
/// spaces and parentheses itself.
///
/// # Errors
///
/// A [`ParseError`] when the name's parentheses are missing, or a field the
/// probe uses is missing or not a number. Kernels before 2.6.20 write fewer
/// than 42 fields; the I/O delay is then 0.
pub fn parse_stat(text: &str) -> Result<(ProcStat, &str), ParseError> {
    let open = text
        .find('(')
        .ok_or_else(|| ParseError::new(1, "no `(` before the command name"))?;
    let close = text
        .rfind(')')
        .filter(|&close| close > open)
        .ok_or_else(|| ParseError::new(1, "no `)` after the command name"))?;
    let name = &text[open + 1..close];
    // Fields from the third (the state), numbered as `proc(5)` numbers them.
    let mut fields = text[close + 1..].split_ascii_whitespace();
    let state = fields
        .next()
        .and_then(|state| state.bytes().next())
        .map(ProcessState::from_letter)
        .ok_or_else(|| ParseError::new(1, "`state` is missing"))?;
    let mut number = 3;
    // The field numbered `wanted`; fields are asked for in increasing order.
    let mut field = |wanted: usize| {
        let mut value = None;
        while number < wanted {
            value = fields.next();
            number += 1;
        }
        value
    };
    let ppid = counter(field(4), 1, "ppid")?;
    let flags = counter(field(9), 1, "flags")?;
    let user_ticks = counter(field(14), 1, "utime")?;
    let system_ticks = counter(field(15), 1, "stime")?;
    let nice = signed(field(19), "nice")?;
    let threads = counter(field(20), 1, "num_threads")?;
    let start_ticks = counter(field(22), 1, "starttime")?;
    let blkio_ticks = match field(42) {
        None => 0,
        blkio => counter(blkio, 1, "delayacct_blkio_ticks")?,
    };
    let stat = ProcStat {
        state,
        ppid: narrow(ppid, "ppid")?,
        kernel_thread: flags & PF_KTHREAD != 0,
        user_ticks,
        system_ticks,
        nice: i8::try_from(nice).map_err(|_| ParseError::new(1, "`nice` is out of range"))?,
        threads: narrow(threads, "num_threads")?,
        start_ticks,
        blkio_ticks,
    };
    Ok((stat, name))
}

fn signed(field: Option<&str>, name: &str) -> Result<i64, ParseError> {
    let field = field.ok_or_else(|| ParseError::new(1, format!("`{name}` is missing")))?;
    field
        .parse()
        .map_err(|_| ParseError::new(1, format!("`{name}` is not a number: {field:?}")))
}

fn narrow(value: u64, name: &str) -> Result<u32, ParseError> {
    u32::try_from(value).map_err(|_| ParseError::new(1, format!("`{name}` is out of range")))
}

/// The fields of `/proc/<pid>/status` the probe uses. Sizes are in bytes.
///
/// A kernel thread has no memory of its own: its sizes are 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    /// The effective user id it runs as: the user `ps` shows.
    pub uid: u32,
    /// Resident memory (`VmRSS`): every page it maps that is in RAM, shared
    /// pages counted in full.
    pub rss: u64,
    /// The resident pages of its own anonymous memory (`RssAnon`).
    pub rss_anon: u64,
    /// The resident pages of files it maps (`RssFile`).
    pub rss_file: u64,
    /// The resident pages of shared memory it maps (`RssShmem`).
    pub rss_shmem: u64,
    /// Its anonymous memory swapped out (`VmSwap`), shared pages counted
    /// in full.
    pub swap: u64,
}

/// Parses `/proc/<pid>/status`.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the `Uid` line is missing, or a
/// line the probe uses is malformed.
pub fn parse_status(text: &str) -> Result<Status, ParseError> {
    let mut status = Status::default();
    let mut saw_uid = false;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "Uid" => {
                // Real, effective, saved and file-system ids.
                let effective = value.split_ascii_whitespace().nth(1);
                status.uid = narrow(counter(effective, number, "Uid")?, "Uid")?;
                saw_uid = true;
                continue;
            }
            "VmRSS" => &mut status.rss,
            "RssAnon" => &mut status.rss_anon,
            "RssFile" => &mut status.rss_file,
            "RssShmem" => &mut status.rss_shmem,
            "VmSwap" => &mut status.swap,
            _ => continue,
        };
        *slot = kibibytes(value, number, key)?;
    }
    if saw_uid {
        Ok(status)
    } else {
        Err(ParseError::new(1, "no `Uid` line"))
    }
}

/// A size written as `   1234 kB`, in bytes.
fn kibibytes(value: &str, line: usize, name: &str) -> Result<u64, ParseError> {
    let mut fields = value.split_ascii_whitespace();
    let count = counter(fields.next(), line, name)?;
    match fields.next() {
        Some("kB") => Ok(count.saturating_mul(1024)),
        _ => Err(ParseError::new(line, format!("`{name}` is not in kB"))),
    }
}

/// What `/proc/<pid>/schedstat` (or a thread's) says: how long the thread
/// has run, and how long it waited, runnable, for a CPU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SchedStat {
    /// Nanoseconds spent running.
    pub run_ns: u64,
    /// Nanoseconds spent runnable but waiting for a CPU: the run-queue
    /// delay.
    pub wait_ns: u64,
}

/// Parses `/proc/<pid>/schedstat`: three counts on one line.
///
/// # Errors
///
/// A [`ParseError`] when a count is missing or not a number.
pub fn parse_schedstat(text: &str) -> Result<SchedStat, ParseError> {
    let mut fields = text.split_ascii_whitespace();
    let run_ns = counter(fields.next(), 1, "run time")?;
    let wait_ns = counter(fields.next(), 1, "wait time")?;
    counter(fields.next(), 1, "time slices")?;
    Ok(SchedStat { run_ns, wait_ns })
}

/// What `/proc/<pid>/smaps_rollup` says of a process's memory, in bytes.
///
/// The proportional figures (PSS) divide each shared page among the
/// processes that map it, so they add up across processes without counting
/// a page twice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryDetail {
    /// Resident memory, shared pages counted in full.
    pub rss: u64,
    /// Its proportional share of resident memory.
    pub pss: u64,
    /// The anonymous part of [`pss`](Self::pss).
    pub pss_anon: u64,
    /// The part of [`pss`](Self::pss) that maps files.
    pub pss_file: u64,
    /// The shared-memory part of [`pss`](Self::pss).
    pub pss_shmem: u64,
    /// Its memory swapped out, shared pages counted in full.
    pub swap: u64,
    /// Its proportional share of the swapped-out memory.
    pub swap_pss: u64,
}

/// Parses `/proc/<pid>/smaps_rollup`. A kernel thread's is empty: no
/// memory.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a size the probe uses is
/// malformed.
pub fn parse_smaps_rollup(text: &str) -> Result<MemoryDetail, ParseError> {
    let mut detail = MemoryDetail::default();
    for (index, line) in text.lines().enumerate() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "Rss" => &mut detail.rss,
            "Pss" => &mut detail.pss,
            "Pss_Anon" => &mut detail.pss_anon,
            "Pss_File" => &mut detail.pss_file,
            "Pss_Shmem" => &mut detail.pss_shmem,
            "Swap" => &mut detail.swap,
            "SwapPss" => &mut detail.swap_pss,
            _ => continue,
        };
        *slot = kibibytes(value, index + 1, key)?;
    }
    Ok(detail)
}

/// The cgroup v2 path in `/proc/<pid>/cgroup`: the line `0::<path>`.
/// `None` on a system with only cgroup v1, or for a process that has ended
/// (its file is empty).
#[must_use]
pub fn parse_cgroup(text: &str) -> Option<&str> {
    text.lines().find_map(|line| line.strip_prefix("0::"))
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
