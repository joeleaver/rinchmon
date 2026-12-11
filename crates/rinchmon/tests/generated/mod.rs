//! A busy machine's processes, made up rather than copied: each is written
//! in the formats `proc(5)` and `Documentation/filesystems/proc.rst`
//! document (`stat`, `status`, `cmdline`, `cgroup`, `io`, `schedstat`,
//! `smaps_rollup`), so the machine's shape is set here and owes nothing to
//! the one the tests run on.
//!
//! Of every five processes two are kernel threads (`Kthread: 1`, the
//! `PF_KTHREAD` flag, an empty command line, children of `kthreadd`), as on
//! a desktop, where about 40 % are. The rest are spread over [`APPS`]
//! cgroups, each its own app: user scopes and system services. One process
//! in twenty has a command line between 32 and 64 KiB, as a Java program's
//! class path or a browser's flags make one. On each sample a hundredth of
//! them end, oldest first, and as many start, of the same mix, long command
//! lines included; some use CPU time and storage I/O.
//!
//! Kernel threads have no `io` file: without privilege it cannot be read,
//! which is how the window runs by default.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use crate::churn::files::replace;
use crate::churn::processes::run;
use crate::churn::{Mover, Random};

/// The apps the user processes are spread over, by cgroup.
pub(crate) const APPS: usize = 120;

/// Of the apps, how many are system services; the rest are user scopes.
const SERVICES: usize = 20;

/// The first pid the machine's processes take, past any fixture's: Linux
/// allows pids up to 2^22 (`PID_MAX_LIMIT`).
const FIRST_PID: u32 = 3_000_000;

/// The shortest and longest of the long command lines.
const LONG: (usize, usize) = (32 * 1_024, 64 * 1_024);

/// Clock ticks after boot the first process started at.
const BOOTED: u64 = 1_000;

/// A busy machine's processes, started and ended a sample at a time.
pub(crate) struct Generated {
    /// The processes running, oldest first.
    running: VecDeque<u32>,
    /// How many end, and as many start, on each sample.
    per_sample: usize,
    /// How many have been started: what the next one is, of the mix.
    started: u64,
}

impl Generated {
    /// Starts `count` processes under `root`'s `/proc`.
    pub(crate) fn start(root: &Path, count: usize) -> io::Result<Self> {
        let mut machine = Self {
            running: VecDeque::with_capacity(count + 1),
            per_sample: (count / 100).max(1),
            started: 0,
        };
        let proc = root.join("proc");
        for _ in 0..count {
            machine.start_one(&proc)?;
        }
        Ok(machine)
    }

    fn start_one(&mut self, proc: &Path) -> io::Result<()> {
        let serial = self.started;
        let pid = FIRST_PID + u32::try_from(serial).map_err(io::Error::other)?;
        start(proc, pid, serial)?;
        self.running.push_back(pid);
        self.started += 1;
        Ok(())
    }
}

impl Mover for Generated {
    fn step(&mut self, root: &Path, random: &mut Random) -> io::Result<()> {
        let proc = root.join("proc");
        for _ in 0..self.per_sample {
            if let Some(pid) = self.running.pop_front() {
                end(&proc, pid)?;
            }
            self.start_one(&proc)?;
        }
        // About one in fifty uses CPU time; a user process also reads and
        // writes.
        for _ in 0..(self.running.len() / 50).max(1) {
            let pick = usize::try_from(random.below(self.running.len() as u64)).unwrap_or(0);
            let Some(&pid) = self.running.get(pick) else {
                continue;
            };
            let dir = proc.join(pid.to_string());
            run(&dir, 1 + random.below(20))?;
            if dir.join("io").is_file() {
                add_io(&dir, 4_096 * random.below(256))?;
            }
        }
        Ok(())
    }
}

/// What the `serial`th process is.
#[derive(Clone, Copy)]
enum Kind {
    Kernel,
    /// A user process in app `app` (of [`APPS`]), its command line `long`
    /// bytes when it has a long one.
    User {
        app: usize,
        long: Option<usize>,
    },
}

impl Kind {
    fn of(serial: u64) -> Self {
        let wide = |value: u64| usize::try_from(value).unwrap_or(usize::MAX);
        match serial % 5 {
            0 | 1 => Self::Kernel,
            _ => Self::User {
                app: wide(serial * 7 % APPS as u64),
                long: (serial % 20 == 3)
                    .then(|| LONG.0 + wide(serial.wrapping_mul(7_919)) % (LONG.1 - LONG.0)),
            },
        }
    }
}

/// Starts the `serial`th process as `pid` under `proc`, put in place whole
/// (built under a hidden name, then renamed to its pid), as the sampler
/// sees a real process start.
fn start(proc: &Path, pid: u32, serial: u64) -> io::Result<()> {
    let building = proc.join(format!(".start-{pid}"));
    fs::create_dir(&building)?;
    let file = |name: &str, text: &str| fs::write(building.join(name), text);
    let kind = Kind::of(serial);
    let started = BOOTED + serial;
    let (comm, parent, flags) = match kind {
        // PF_KTHREAD (0x00200000) and PF_NOFREEZE; its parent is kthreadd.
        Kind::Kernel => (
            format!("kworker/{}:{}", serial % 16, serial % 7),
            2,
            0x0020_8040,
        ),
        Kind::User { app, .. } => (format!("gen-app-{app}"), 1, 0x0040_0100),
    };
    let utime = serial % 1_000;
    let rss_pages = 256 + serial % 4_096;
    file(
        "stat",
        &stat(pid, &comm, parent, flags, utime, started, rss_pages),
    )?;
    file("status", &status(pid, &comm, parent, kind, rss_pages * 4))?;
    file(
        "schedstat",
        &format!("{} {} {}\n", utime * 10_000_000, serial * 1_000, serial),
    )?;
    match kind {
        Kind::Kernel => {
            file("cmdline", "")?;
            file("cgroup", "0::/\n")?;
        }
        Kind::User { app, long } => {
            file("cmdline", &command_line(&comm, long))?;
            file("cgroup", &format!("0::{}\n", cgroup(app)))?;
            file("io", &io_counters(serial * 4_096, serial * 512))?;
            file("smaps_rollup", &smaps_rollup(rss_pages * 4))?;
            let folder = format!("/home/user/src/project-{}", serial % 40);
            std::os::unix::fs::symlink(folder, building.join("cwd"))?;
        }
    }
    fs::create_dir_all(building.join("task").join(pid.to_string()))?;
    fs::rename(&building, proc.join(pid.to_string()))
}

/// Ends process `pid` under `proc`: taken away whole.
fn end(proc: &Path, pid: u32) -> io::Result<()> {
    let gone = proc.join(format!(".end-{pid}"));
    fs::rename(proc.join(pid.to_string()), &gone)?;
    fs::remove_dir_all(gone)
}

/// App `app`'s cgroup: a user scope, or for the last [`SERVICES`], a
/// system service.
fn cgroup(app: usize) -> String {
    if app >= APPS - SERVICES {
        format!("/system.slice/gen-service-{app}.service")
    } else {
        format!("/user.slice/user-1000.slice/user@1000.service/app.slice/app-gen-{app}.scope")
    }
}

/// A command line, each argument ended by a NUL: a short one, or `long`
/// bytes of a class path.
fn command_line(comm: &str, long: Option<usize>) -> String {
    let Some(long) = long else {
        return format!("/usr/bin/{comm}\0--profile\0default\0");
    };
    let mut text = String::with_capacity(long + 64);
    text.push_str("/usr/lib/jvm/bin/java\0-cp\0");
    let mut jar = 0;
    while text.len() < long {
        let _ = write!(text, "/usr/share/java/lib-{jar}.jar:");
        jar += 1;
    }
    text.truncate(long);
    text.push_str("\0org.example.Main\0");
    text
}

/// `/proc/<pid>/stat`: fields as `proc(5)` numbers them, the rest zero.
fn stat(
    pid: u32,
    comm: &str,
    parent: u32,
    flags: u64,
    utime: u64,
    started: u64,
    rss: u64,
) -> String {
    // Fields 3 to 52.
    let mut fields = vec![String::from("0"); 50];
    let mut set = |number: usize, value: String| fields[number - 3] = value;
    set(3, "S".into());
    set(4, parent.to_string());
    set(5, pid.to_string());
    set(6, pid.to_string());
    set(8, "-1".into());
    set(9, flags.to_string());
    set(14, utime.to_string());
    set(18, "20".into());
    set(20, "1".into());
    set(22, started.to_string());
    set(24, rss.to_string());
    format!("{pid} ({comm}) {}\n", fields.join(" "))
}

/// `/proc/<pid>/status`: a kernel thread's names no memory and user 0.
fn status(pid: u32, comm: &str, parent: u32, kind: Kind, rss_kib: u64) -> String {
    let (uid, kthread) = match kind {
        Kind::Kernel => (0, 1),
        Kind::User { .. } => (1_000, 0),
    };
    let mut text = format!(
        "Name:\t{comm}\nUmask:\t0022\nState:\tS (sleeping)\nTgid:\t{pid}\nNgid:\t0\n\
         Pid:\t{pid}\nPPid:\t{parent}\nTracerPid:\t0\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n\
         Gid:\t{uid}\t{uid}\t{uid}\t{uid}\nKthread:\t{kthread}\n"
    );
    if kthread == 0 {
        let anon = rss_kib * 3 / 4;
        let _ = write!(
            text,
            "VmRSS:\t{rss_kib} kB\nRssAnon:\t{anon} kB\nRssFile:\t{} kB\n\
             RssShmem:\t0 kB\nVmSwap:\t0 kB\n",
            rss_kib - anon
        );
    }
    text.push_str("Threads:\t1\n");
    text
}

/// `/proc/<pid>/smaps_rollup` of a process `rss_kib` resident.
fn smaps_rollup(rss_kib: u64) -> String {
    let pss = rss_kib * 4 / 5;
    format!(
        "00400000-7ffc0000 ---p 00000000 00:00 0                              [rollup]\n\
         Rss: {rss_kib} kB\nPss: {pss} kB\nPss_Anon: {pss} kB\nPss_File: 0 kB\n\
         Pss_Shmem: 0 kB\nSwap: 0 kB\nSwapPss: 0 kB\n"
    )
}

/// `/proc/<pid>/io`.
fn io_counters(read: u64, written: u64) -> String {
    format!(
        "rchar: {read}\nwchar: {written}\nsyscr: 0\nsyscw: 0\nread_bytes: {read}\n\
         write_bytes: {written}\ncancelled_write_bytes: 0\n"
    )
}

/// Adds `bytes` to what the process at `dir` read and wrote.
fn add_io(dir: &Path, bytes: u64) -> io::Result<()> {
    let old = fs::read_to_string(dir.join("io"))?;
    let counter = |key: &str| {
        old.lines()
            .find_map(|line| line.strip_prefix(key)?.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    let text = io_counters(
        counter("read_bytes:") + bytes,
        counter("write_bytes:") + bytes / 2,
    );
    replace(&dir.join("io"), &text)
}
