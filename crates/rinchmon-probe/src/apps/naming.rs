//! Naming apps and processes the way people think of them, not by their
//! cgroups and command lines. Every rule here is a pure function.

use crate::process::{Process, Project};

/// A process row's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label<'a> {
    /// A process working in a project its parent does not: a session,
    /// named "project › worktree", whose tag says what it runs.
    Session {
        /// The project it works in.
        project: &'a Project,
        /// What it runs, as [`Label::Program`]'s name gives it.
        runs: &'a str,
    },
    /// Any other process: its program's name, and what part it plays when
    /// the command line says (a browser's `renderer`).
    Program {
        /// The program's name.
        name: &'a str,
        /// What part it plays, if its command line says.
        role: Option<&'a str>,
    },
    /// A kernel thread: its name, and a plain tag that says what it does.
    Kernel {
        /// The kernel's name for it.
        name: &'a str,
        /// What it does, such as "kernel, writing back".
        tag: &'static str,
    },
}

/// The label of `process`, whose parent in its app's tree is `parent`.
///
/// A process is a session when it works in a project and its parent does
/// not work in a project of the same name (or it has no parent in the
/// tree). Only the name counts: a helper a session starts in the main
/// checkout of the project whose worktree it works in belongs to it.
#[must_use]
pub fn label<'a>(process: &'a Process, parent: Option<&Process>) -> Label<'a> {
    if process.stat().kernel_thread {
        return Label::Kernel {
            name: process.comm(),
            tag: kernel_tag(process.comm()),
        };
    }
    let (name, role) = program(process.args(), process.comm());
    match process.project() {
        Some(project)
            if parent
                .and_then(Process::project)
                .is_none_or(|theirs| theirs.name != project.name) =>
        {
            Label::Session {
                project,
                runs: name,
            }
        }
        _ => Label::Program { name, role },
    }
}

/// The interpreters that are shells, whose `-c` is a shell command.
const SHELLS: &[&str] = &["sh", "bash", "dash", "zsh", "fish"];

/// An interpreter's options, from its manual: those whose argument is
/// code to run rather than a script, and those whose argument comes apart
/// from them and is not the script. An option an interpreter does not
/// have here is taken as a flag.
fn options(stem: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match stem {
        // A shell's `-e` is a flag; only its `-c` takes code.
        "sh" | "bash" | "dash" | "zsh" | "fish" => (&["-c"], &["-o", "-O"]),
        "python" | "python2" | "python3" => (&["-c"], &["-X", "-W", "--check-hash-based-pycs"]),
        "node" | "nodejs" => (
            &["-e", "-p", "--eval", "--print"],
            &[
                "-r",
                "--require",
                "--import",
                "--loader",
                "--experimental-loader",
                "-C",
                "--conditions",
                "--env-file",
                "--title",
            ],
        ),
        "bun" => (
            &["-e", "-p", "--eval", "--print"],
            &["-r", "--preload", "--cwd", "-c", "--config", "--env-file"],
        ),
        "deno" => (&[], &["-c", "--config", "--import-map", "--env-file"]),
        "perl" => (&["-e", "-E"], &["-I"]),
        "ruby" => (&["-e"], &["-I", "-r", "-C"]),
        _ => (&[], &[]),
    }
}

/// Programs that run a script named in their arguments: the script names
/// the process better than they do.
const INTERPRETERS: &[&str] = &[
    "sh", "bash", "dash", "zsh", "fish", "node", "nodejs", "deno", "bun", "perl", "ruby", "python",
    "python2", "python3",
];

/// A program's name and the part it plays, from its arguments `args`, or
/// from `comm` when it has none (a kernel thread, a zombie).
///
/// - The name is the last component of the first argument, so
///   `/usr/lib/firefox/firefox` is `firefox`. A program that rewrote its
///   arguments into one line with spaces (`setproctitle`) is named by its
///   first word; empty arguments, which pad such a line, are passed over.
/// - An interpreter (a shell, `node`, `python3`…) is named by the script it
///   runs: `node /x/bin/playwright-mcp` is `playwright-mcp`, `sh -c
///   "kobayban-mcp --flag"` is `kobayban-mcp`, and `python3 -m http.server`
///   is `http.server`. With no script it keeps its own name, and so does a
///   shell whose command (`-c`) starts with a builtin (`source`, `cd`,
///   `eval`, a `{` group…): the programs it runs are its children, which
///   name themselves. Variable assignments and `exec`, `env`, `nohup`,
///   `command` and `time` before the program are passed over.
/// - A wrapper that runs a command after `--`, with nothing but options
///   before it, is named by that command: `timeout-wrapper --kill
///   -- /usr/bin/tool` is `tool`. (`cargo run -- x` is still `cargo`.)
/// - A program that rewrote its arguments keeps its role: Electron apps
///   write `app --type=renderer …` as one line.
/// - A Chromium-based program's helper processes say their part with
///   `--type=`: the role of `chrome --type=renderer` is `renderer`.
#[must_use]
pub fn program<'a>(
    args: impl Iterator<Item = &'a str>,
    comm: &'a str,
) -> (&'a str, Option<&'a str>) {
    // A rewritten title is padded with NULs to the old length: empty
    // arguments say nothing.
    let mut args = args.filter(|arg| !arg.is_empty());
    let Some(first) = args.next() else {
        return (comm, None);
    };
    let mut rest = args.peekable();
    let rewritten = rest.peek().is_none() && first.contains(' ');
    let full_first = first;
    let first = if rewritten {
        first.split(' ').next().unwrap_or(first)
    } else {
        first
    };
    let own = base_name(first).trim_end_matches(':');
    if rewritten {
        let role = full_first
            .split(' ')
            .find_map(|word| word.strip_prefix("--type="));
        return (if own.is_empty() { comm } else { own }, role);
    }
    let mut role = None;
    let mut script = None;
    let interpreter = is_interpreter(own);
    let mut takes_module = false;
    let mut takes_command = false;
    let mut takes_value = false;
    let stem = interpreter_stem(own);
    let shell = SHELLS.contains(&stem);
    let (code_options, value_options) = options(stem);
    // `Some(true)` once a `--` has followed nothing but options.
    let mut wrapped = Some(false);
    let mut command = None;
    for arg in rest {
        match wrapped {
            Some(true) => {
                command = command.or(Some(base_name(arg)));
            }
            Some(false) if arg == "--" => wrapped = Some(true),
            Some(false) if !arg.starts_with('-') => wrapped = None,
            _ => {}
        }
        if let Some(part) = arg.strip_prefix("--type=") {
            role = Some(part);
        }
        if !interpreter || script.is_some() {
            continue;
        }
        if takes_value {
            takes_value = false;
        } else if takes_command {
            // Only a shell's command is a shell command: `python3 -c` is
            // code.
            script = Some(if shell {
                shell_command(arg).unwrap_or("")
            } else {
                ""
            });
        } else if takes_module {
            script = Some(arg);
        } else if code_options.contains(&arg) {
            takes_command = true;
        } else if arg == "-m" && matches!(stem, "python" | "python2" | "python3") {
            takes_module = true;
        } else if value_options.contains(&arg) {
            takes_value = true;
        } else if arg == "run" && matches!(stem, "deno" | "bun") {
            // `deno run main.ts`: the subcommand comes before the script.
        } else if !arg.starts_with('-') {
            script = Some(base_name(arg));
        }
    }
    let name = script
        .or(command)
        .filter(|name| !name.is_empty())
        .unwrap_or(own);
    (if name.is_empty() { comm } else { name }, role)
}

/// Words that start a shell command without naming a program in it.
const SHELL_BUILTINS: &[&str] = &[
    "source", ".", ":", "cd", "pushd", "export", "set", "unset", "eval", "shopt", "builtin",
    "alias", "unalias", "true", "false", "test", "[", "[[", "if", "for", "while", "until", "case",
    "!", "trap", "umask", "ulimit", "local", "declare", "typeset", "read", "wait", "shift", "exit",
    "return", "getopts", "echo", "printf",
];

/// Words that come before the program a shell command runs.
const SHELL_PREFIXES: &[&str] = &["exec", "env", "nohup", "command", "time"];

/// The program the shell command `script` starts with; `None` when it
/// starts with a builtin, a group, or something not a program's name.
fn shell_command(script: &str) -> Option<&str> {
    for word in script.split_ascii_whitespace() {
        let word = word.trim_start_matches('\\');
        if SHELL_PREFIXES.contains(&word) || is_assignment(word) {
            continue;
        }
        let word = word.trim_end_matches(';');
        let opens = word.starts_with(['(', '{', '$', '\'', '"', '`', '<', '>']);
        if word.is_empty() || opens || SHELL_BUILTINS.contains(&word) {
            return None;
        }
        return Some(base_name(word));
    }
    None
}

/// Whether `word` is a shell variable assignment, `NAME=value`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

fn is_interpreter(name: &str) -> bool {
    INTERPRETERS.contains(&interpreter_stem(name))
}

/// An interpreter's name without its version: `python3.12` is `python3`.
fn interpreter_stem(name: &str) -> &str {
    name.split_once('.').map_or(name, |(stem, _)| stem)
}

/// The last component of a path.
fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What a kernel thread named `comm` does, as a plain tag.
///
/// A kernel worker (`kworker/3:1-events`) names the work queue it is
/// running after its `-`, so its tag can change from one sample to the
/// next; one with no queue is idle.
#[must_use]
pub fn kernel_tag(comm: &str) -> &'static str {
    if let Some(worker) = comm.strip_prefix("kworker/") {
        return match worker.split_once('-') {
            Some((_, queue)) => work_queue_tag(queue),
            None => "kernel, idle worker",
        };
    }
    let stem = comm.split(['/', ':']).next().unwrap_or(comm);
    match stem {
        "kthreadd" => "kernel, starting threads",
        "ksoftirqd" => "kernel, deferred interrupts",
        "migration" => "kernel, balancing CPUs",
        "idle_inject" => "kernel, cooling CPUs",
        "cpuhp" => "kernel, CPU hotplug",
        "kswapd0" | "kswapd1" | "kswapd2" | "kswapd3" => "kernel, reclaiming memory",
        "kcompactd0" | "kcompactd1" => "kernel, compacting memory",
        "khugepaged" => "kernel, huge pages",
        "ksmd" => "kernel, merging pages",
        "oom_reaper" => "kernel, out of memory",
        "irq" => "kernel, interrupts",
        "psimon" => "kernel, pressure monitor",
        "watchdogd" | "khungtaskd" => "kernel, watchdog",
        "kauditd" => "kernel, audit",
        "xfsaild" | "jbd2" | "kdevtmpfs" | "ecryptfs-kthread" => "kernel, file system",
        "hwrng" => "kernel, random numbers",
        "krfcommd" => "kernel, network",
        "kprobe-optimizer" => "kernel, tracing",
        "pool_workqueue_release" => "kernel, deferred work",
        _ if stem.starts_with("scsi_eh") => "kernel, disk I/O",
        _ if stem.starts_with("rcu") => "kernel, read-copy-update",
        _ if stem.starts_with("card") && stem.contains("-crtc") => "kernel, graphics",
        _ if stem.starts_with("btrfs") || stem.starts_with("ext4") => "kernel, file system",
        _ if stem.starts_with("nvme") => "kernel, disk I/O",
        _ if stem.starts_with("zswap") || stem.starts_with("zram") => "kernel, compressed swap",
        _ => "kernel",
    }
}

/// What a kernel worker running the work queue `queue` does.
fn work_queue_tag(queue: &str) -> &'static str {
    let prefixes: &[(&[&str], &'static str)] = &[
        (&["flush-", "writeback", "wb_"], "kernel, writing back"),
        (
            &["xfs", "btrfs", "ext4", "jbd2", "quota", "fsnotify", "inode"],
            "kernel, file system",
        ),
        (
            &[
                "kblockd", "nvme", "scsi", "blk", "dm-", "md", "dio/", "ata", "kthrotld",
            ],
            "kernel, disk I/O",
        ),
        (
            &[
                "ttm", "gfx", "sdma", "comp_", "vcn", "jpeg", "amdgpu", "dm_", "i915", "nouveau",
                "drm",
            ],
            "kernel, graphics",
        ),
        (
            &[
                "rtw", "iwl", "ath", "mt76", "mld", "netns", "ipv6", "inet", "hci", "napi",
                "cfg80211", "ib", "kstrp",
            ],
            "kernel, network",
        ),
        (&["iou"], "kernel, io_uring"),
        (&["rcu", "kvfree_rcu"], "kernel, read-copy-update"),
        (
            &["mm_", "slub", "vmstat", "kcompact", "lru", "memcg"],
            "kernel, memory",
        ),
        (
            &["events", "pool_workqueue", "sync_wq"],
            "kernel, deferred work",
        ),
        (&["tpm"], "kernel, security chip"),
    ];
    prefixes
        .iter()
        .find(|(starts, _)| starts.iter().any(|start| queue.starts_with(start)))
        .map_or("kernel, deferred work", |(_, tag)| tag)
}

/// The desktop entry id a systemd unit's name carries, and whether a
/// Flatpak launched it, by the naming systemd documents for desktop
/// environments: `app[-<launcher>]-<id>-<random>.scope` and
/// `app[-<launcher>]-<id>[@<random>].service`, where a `-` in the id is
/// escaped as `\x2d` and the launcher has none (`app-gnome-org.gnome.Nautilus-2345.scope`,
/// `app-flatpak-org.mozilla.firefox-12.scope`). `None` for a unit that
/// does not follow it. A launcher that leaves a `-` in the id unescaped
/// breaks the naming, and the id is read as what follows that `-`.
#[must_use]
pub fn desktop_id(unit: &str) -> Option<(String, bool)> {
    let rest = unit.strip_prefix("app-")?;
    let named = if let Some(scope) = rest.strip_suffix(".scope") {
        // A scope always ends in its random part.
        scope.rsplit_once('-')?.0
    } else {
        let service = rest.strip_suffix(".service")?;
        service.split_once('@').map_or(service, |(named, _)| named)
    };
    // What is left is `[<launcher>-]<id>`, and only the launcher's `-` is
    // not escaped.
    let (launcher, id) = match named.split_once('-') {
        Some((launcher, id)) => (Some(launcher), id),
        None => (None, named),
    };
    (!id.is_empty()).then(|| (unescape(id), launcher == Some("flatpak")))
}

/// A unit's name for display: without its type, its instance after `@`,
/// and systemd's escapes: `plasma-kwin_wayland.service` is
/// `plasma-kwin_wayland`, `postrinch-runner@1.service` is
/// `postrinch-runner`.
#[must_use]
pub fn unit_name(unit: &str) -> String {
    let stem = unit
        .strip_suffix(".service")
        .or_else(|| unit.strip_suffix(".scope"))
        .unwrap_or(unit);
    let stem = stem.split_once('@').map_or(stem, |(name, _)| name);
    unescape(stem)
}

/// The name an app with desktop entry `id` has when its desktop entry
/// cannot be found: the last part of a reverse-DNS id
/// (`com.anthropic.Claude` is `Claude`), else the id.
#[must_use]
pub fn fallback_name(id: &str) -> &str {
    let parts = id.split('.').count();
    if parts >= 3 {
        id.rsplit('.').next().unwrap_or(id)
    } else {
        id
    }
}

/// Undoes systemd's `\xNN` escapes.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("\\x") {
        out.push_str(&rest[..at]);
        let code = rest
            .get(at + 2..at + 4)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .filter(u8::is_ascii);
        if let Some(code) = code {
            out.push(char::from(code));
            rest = &rest[at + 4..];
        } else {
            out.push_str("\\x");
            rest = &rest[at + 2..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "naming_tests.rs"]
mod tests;
