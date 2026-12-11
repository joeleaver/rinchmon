//! Prints this machine's apps and the tree of processes in each, named as
//! rinchmon names them, with what each uses.
//!
//! Run it with `cargo run --release -p rinchmon-probe --example apps`; an
//! app's name as the first argument prints that app alone, and `--all`
//! prints every process of every app rather than the first few.

use std::time::{Duration, Instant};

use rinchmon_probe::apps::{AppKind, AppTracker, CgroupReads, Label, Node, Totals, label};
use rinchmon_probe::process::{Part, Process, ProcessReader, Reads};
use rinchmon_probe::{ProbeError, Source};

/// How many rows of each app's tree to print, without `--all`.
const ROWS: usize = 12;

fn main() -> Result<(), ProbeError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let all = args.iter().any(|arg| arg == "--all");
    let only = args.iter().find(|arg| !arg.starts_with("--"));
    let source = Source::live();
    let mut reader = ProcessReader::new(&source);
    let mut tracker = AppTracker::new(&source, 600);
    let every: Vec<u32> = reader
        .sample(Instant::now(), &Reads::default())?
        .iter()
        .map(|process| process.pid())
        .collect();
    let reads = Reads {
        waiting_of: &every,
        memory: Some(Part::ALL),
        ..Reads::default()
    };
    // Two samples, a second apart, so CPU and waiting are rates.
    let at = Instant::now();
    reader.sample(at, &reads)?;
    std::thread::sleep(Duration::from_secs(1));
    let at = Instant::now();
    let processes = reader.sample(at, &reads)?;
    tracker.update(processes, at, CgroupReads::All);

    let mut order: Vec<usize> = (0..tracker.apps().len()).collect();
    order.sort_by_key(|&app| std::cmp::Reverse(tracker.apps()[app].totals().ram));
    for app_index in order {
        let app = &tracker.apps()[app_index];
        if only.is_some_and(|only| only != app.name()) {
            continue;
        }
        let kind = match app.kind() {
            AppKind::Unit(kind) => format!("{kind:?}"),
            AppKind::Processes => "processes".to_owned(),
            AppKind::Kernel => "kernel".to_owned(),
        };
        println!("{}  [{kind}]  {}", app.name(), totals(app.totals()));
        let mut rows = 0;
        print_tree(
            tracker.nodes(),
            processes,
            app.first_root(),
            1,
            &mut rows,
            if all { usize::MAX } else { ROWS },
        );
        if rows > ROWS && !all {
            println!("    … {} more", rows - ROWS);
        }
    }
    Ok(())
}

fn print_tree(
    nodes: &[Node],
    processes: &[Box<Process>],
    first: Option<usize>,
    depth: usize,
    rows: &mut usize,
    limit: usize,
) {
    let mut at = first;
    while let Some(index) = at {
        let node = &nodes[index];
        let process = &processes[index];
        *rows += 1;
        if *rows <= limit {
            let parent = node.parent.map(|parent| &*processes[parent]);
            println!(
                "{:indent$}{}  ({})  {}",
                "",
                describe(label(process, parent)),
                process.pid(),
                totals(&node.subtree),
                indent = depth * 2
            );
        }
        print_tree(nodes, processes, node.first_child, depth + 1, rows, limit);
        at = node.next_sibling;
    }
}

fn describe(label: Label<'_>) -> String {
    match label {
        Label::Session { project, runs } => match &project.worktree {
            Some(worktree) => format!("{} › {worktree}  [{runs}]", project.name),
            None => format!("{}  [{runs}]", project.name),
        },
        Label::Program {
            name,
            role: Some(role),
        } => format!("{name}  [{role}]"),
        Label::Program { name, role: None } => name.to_owned(),
        Label::Kernel { name, tag } => format!("{name}  [{tag}]"),
    }
}

fn totals(totals: &Totals) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "megabytes to one decimal for a person to read"
    )]
    let ram = totals.ram as f64 / 1_048_576.0;
    format!(
        "{} proc, {} thr, {}{:.1} MiB, cpu {:.2}, waiting {}",
        totals.processes,
        totals.threads,
        if totals.resident_only > 0 { "~" } else { "" },
        ram,
        totals.using,
        totals
            .waiting
            .map_or_else(|| "?".to_owned(), |waiting| format!("{waiting:.2}"))
    )
}
