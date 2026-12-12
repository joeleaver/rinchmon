//! The rows of each part of a read, written out for the dialog.

use rinchmon_probe::detail::{
    Backing, Bound, Detail, FileKind, MAPPING_GROUPS_KEPT, THREADS_KEPT, VARIABLES_KEPT,
};

use super::view::{Fact, FileRow, LimitRow, Listed, MappingRow, ThreadRow, VariableRow};
use crate::graph::Unit;

/// `bytes` written in binary units.
#[expect(
    clippy::cast_precision_loss,
    reason = "a size is written to one decimal, far coarser than f64's exact range"
)]
pub(super) fn size(bytes: u64) -> String {
    Unit::Bytes.show(bytes as f64).to_string()
}

/// What `status` says: resident memory and its parts, and swap.
pub(super) fn status(detail: &Detail) -> Vec<Fact> {
    let status = &detail.status.value;
    vec![
        fact(
            "Resident",
            status.rss,
            "Every page it maps that is in RAM, shared pages counted in full (VmRSS).",
        ),
        fact(
            "Anonymous",
            status.rss_anon,
            "Resident memory of its own: heap, stacks and private data (RssAnon).",
        ),
        fact(
            "File-backed",
            status.rss_file,
            "Resident pages of files it maps: programs, libraries and data files (RssFile).",
        ),
        fact(
            "Shared",
            status.rss_shmem,
            "Resident shared memory it maps: tmpfs and shared memory segments (RssShmem).",
        ),
        fact(
            "Swap",
            status.swap,
            "Its memory swapped out, shared pages counted in full (VmSwap).",
        ),
    ]
}

/// What `smaps_rollup` says: proportional and unique memory.
pub(super) fn rollup(detail: &Detail) -> Vec<Fact> {
    let rollup = &detail.rollup.value;
    let mut facts = vec![
        fact(
            "Proportional (PSS)",
            rollup.pss,
            "Resident memory with each shared page divided among the processes that map it (Pss).",
        ),
        fact(
            "Unique (USS)",
            rollup.uss,
            "Resident pages no other process maps: what ending it would free (Private_Clean + Private_Dirty).",
        ),
    ];
    // From Linux 5.9 the rollup splits PSS by what backs it.
    let parts = [
        (
            "PSS, anonymous",
            rollup.pss_anon,
            "The anonymous part of PSS (Pss_Anon).",
        ),
        (
            "PSS, file-backed",
            rollup.pss_file,
            "The file-backed part of PSS (Pss_File).",
        ),
        (
            "PSS, shared",
            rollup.pss_shmem,
            "The shared-memory part of PSS (Pss_Shmem).",
        ),
    ];
    for (label, value, note) in parts {
        if let Some(value) = value {
            facts.push(fact(label, value, note));
        }
    }
    facts.push(fact(
        "Swap, proportional",
        rollup.swap_pss,
        "Its share of the memory swapped out, shared pages divided (SwapPss).",
    ));
    facts
}

/// A fact of `bytes`.
fn fact(label: &'static str, bytes: u64, note: &'static str) -> Fact {
    Fact {
        label,
        value: size(bytes),
        note,
    }
}

/// The mapping groups, largest first.
pub(super) fn mappings(detail: &Detail) -> Listed<MappingRow> {
    let mappings = &detail.mappings.value;
    let rows = mappings.groups.iter().map(|group| {
        let name = mappings.texts.get(group.name);
        MappingRow {
            name: if name.is_empty() {
                "anonymous".to_owned()
            } else {
                name.to_owned()
            },
            backing: match group.backing {
                Backing::File => "file",
                Backing::Shared => "shared",
                Backing::Anonymous => "anonymous",
                Backing::Heap => "heap",
                Backing::Stack => "stack",
                Backing::Kernel => "kernel",
            },
            count: group.count,
            size: size(group.size),
            rss: size(group.rss),
            pss: size(group.pss),
            swap: size(group.swap),
        }
    });
    let summary = format!(
        "{} of {}",
        counted(mappings.mapping_count, "mapping", "mappings"),
        counted(mappings.group_count, "name", "names")
    );
    let cut = (mappings.group_count > mappings.groups.len()).then(|| {
        format!(
            "Showing the {MAPPING_GROUPS_KEPT} largest of {} names.",
            mappings.group_count
        )
    });
    Listed::of(rows, summary, cut)
}

/// The open descriptors, by number.
pub(super) fn files(detail: &Detail) -> Listed<FileRow> {
    let files = &detail.files.value;
    let rows = files.open.iter().map(|open| {
        let target = files.texts.get(open.target);
        let target = match &open.socket {
            Some(socket) => {
                let local = files.texts.get(socket.local);
                let remote = files.texts.get(socket.remote);
                // A stateless socket's state is empty; an end may be.
                let mut text = socket.protocol.to_string();
                for part in [socket.state.to_string().as_str(), local] {
                    if !part.is_empty() {
                        text.push(' ');
                        text.push_str(part);
                    }
                }
                if !remote.is_empty() {
                    text.push_str(" → ");
                    text.push_str(remote);
                }
                text
            }
            None => target.to_owned(),
        };
        FileRow {
            fd: open.fd,
            kind: match open.kind {
                FileKind::Path => "file",
                FileKind::Deleted => "deleted",
                FileKind::Pipe => "pipe",
                FileKind::Socket => "socket",
                FileKind::AnonInode => "anon",
                FileKind::Other => "other",
            },
            target,
        }
    });
    let summary = format!("{} open", files.count);
    let cut = (files.count > files.open.len()).then(|| {
        format!(
            "Showing the {} lowest-numbered of {}.",
            files.open.len(),
            files.count
        )
    });
    Listed::of(rows, summary, cut)
}

/// The threads, busiest first.
pub(super) fn threads(detail: &Detail) -> Listed<ThreadRow> {
    let threads = &detail.threads.value;
    let rows = threads.threads.iter().map(|thread| ThreadRow {
        tid: thread.tid,
        name: threads.texts.get(thread.name).to_owned(),
        state: state_word(thread.state),
        cpu: thread
            .cpu
            .map_or_else(|| "–".to_owned(), |cpu| format!("{cpu:.2}")),
    });
    let summary = counted(threads.count, "thread", "threads");
    let cut = (threads.count > threads.threads.len())
        .then(|| format!("Showing the {THREADS_KEPT} busiest of {}.", threads.count));
    Listed::of(rows, summary, cut)
}

/// A thread's state in a word.
fn state_word(state: rinchmon_probe::process::ProcessState) -> &'static str {
    use rinchmon_probe::process::ProcessState as S;
    match state {
        S::Running => "running",
        S::Sleeping => "sleeping",
        S::DiskSleep => "waiting on I/O",
        S::Stopped => "stopped",
        S::TracingStop => "traced",
        S::Zombie => "zombie",
        S::Dead => "dead",
        S::Idle => "idle",
        S::Other(_) => "other",
    }
}

/// The environment, by name.
pub(super) fn environment(detail: &Detail) -> Listed<VariableRow> {
    let environment = &detail.environment.value;
    let rows = environment.variables.iter().map(|variable| {
        let mut value = environment.texts.get(variable.value).to_owned();
        if variable.cut {
            value.push('…');
        }
        VariableRow {
            name: environment.texts.get(variable.name).to_owned(),
            value,
        }
    });
    let summary = counted(environment.count, "variable", "variables");
    let cut = (environment.count > environment.variables.len()).then(|| {
        format!(
            "Showing the first {VARIABLES_KEPT} of {}, by name.",
            environment.count
        )
    });
    Listed::of(rows, summary, cut)
}

/// The resource limits, in the kernel's order.
pub(super) fn limits(detail: &Detail) -> Listed<LimitRow> {
    let limits = &detail.limits.value;
    let rows = limits.limits.iter().map(|limit| {
        let units = limits.texts.get(limit.units);
        let bound = |bound: Bound| match bound {
            Bound::Value(bytes) if units == "bytes" => size(bytes),
            Bound::Value(_) if !units.is_empty() => format!("{bound} {units}"),
            Bound::Value(_) | Bound::Unlimited => bound.to_string(),
        };
        LimitRow {
            name: limits.texts.get(limit.name).to_owned(),
            soft: bound(limit.soft),
            hard: bound(limit.hard),
        }
    });
    let summary = counted(limits.limits.len(), "limit", "limits");
    Listed::of(rows, summary, None)
}

/// `n` and its noun, singular for one.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
