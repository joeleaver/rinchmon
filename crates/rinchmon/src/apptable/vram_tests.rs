//! What rows hold in VRAM, from the sample's processes' VRAM.

use std::time::Instant;

use rinchmon_probe::Source;
use rinchmon_probe::gpu::ProcessVram;
use rinchmon_probe::sampler::Collectors;

use super::tests::{app, collectors, machine};
use super::{AppTable, VramSample, VramTotal};

/// The desktop the probe's fixtures were captured on: two GPUs.
const DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
);

/// `pid`'s resident VRAM on the GPU at `gpu`.
fn held(pid: u32, gpu: usize, resident: Option<u64>) -> ProcessVram {
    ProcessVram {
        pid,
        gpu,
        resident,
        total: None,
        shared: None,
    }
}

/// A table of the Firefox machine, its processes holding `listed` on the
/// desktop's two GPUs, and the GPUs' card names.
fn table(listed: &[ProcessVram]) -> (AppTable, [String; 2]) {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut desktop = Collectors::new(&Source::at(std::path::PathBuf::from(DESKTOP)));
    let at = Instant::now();
    let gpus_sample = desktop.take(at, false);
    let gpus = gpus_sample.gpus.expect("the desktop's GPUs");
    let cards = [0, 1].map(|at| gpus[at].card().to_owned());
    let sample = collectors.take(at, false);
    let processes = sample.processes.and_then(Result::ok);
    let mut table = AppTable::default();
    let vram = VramSample { gpus, listed };
    table.fill(processes.as_ref(), vram, at, 600, None);
    (table, cards)
}

/// The row of process `pid`.
fn row_of(table: &AppTable, pid: u32) -> u32 {
    let at = table
        .rows()
        .iter()
        .position(|row| row.pid() == Some(pid))
        .unwrap_or_else(|| panic!("a row of {pid}"));
    u32::try_from(at).expect("a row index")
}

/// What the row at `at` holds, owned.
fn vram_of(table: &AppTable, at: u32) -> Vec<(String, Option<u64>)> {
    table
        .vram(at)
        .map(|(card, bytes)| (card.to_owned(), bytes))
        .collect()
}

#[test]
fn a_row_holds_its_processes_and_those_under_them_gpu_by_gpu() {
    let listed = [
        held(900, 1, Some(50)),
        held(901, 0, Some(100)),
        held(951, 0, Some(200)),
        // A process the sample has no row for adds nothing.
        held(4242, 0, Some(1 << 30)),
    ];
    let (table, [card0, card1]) = table(&listed);
    let child = row_of(&table, 901);
    assert_eq!(vram_of(&table, child), [(card0.clone(), Some(100))]);
    assert_eq!(table.vram_total(child), VramTotal::Bytes(100));
    let window = row_of(&table, 900);
    assert_eq!(
        vram_of(&table, window),
        [(card0.clone(), Some(100)), (card1.clone(), Some(50))]
    );
    let (firefox, _) = app(&table, "firefox");
    assert_eq!(
        vram_of(&table, firefox),
        [(card0, Some(300)), (card1, Some(50))]
    );
    assert_eq!(table.vram_total(firefox), VramTotal::Bytes(350));
    let init = row_of(&table, 1);
    assert_eq!(vram_of(&table, init), Vec::new());
    assert_eq!(table.vram_total(init), VramTotal::None, "it holds none");
}

#[test]
fn a_sum_with_a_part_not_reported_is_not_known() {
    let listed = [held(901, 0, Some(100)), held(951, 0, None)];
    let (table, [card0, _]) = table(&listed);
    let (firefox, _) = app(&table, "firefox");
    assert_eq!(vram_of(&table, firefox), [(card0.clone(), None)]);
    assert_eq!(table.vram_total(firefox), VramTotal::NotReported);
    let child = row_of(&table, 901);
    assert_eq!(vram_of(&table, child), [(card0, Some(100))]);
}

#[test]
fn a_copy_holds_the_same_and_unread_processes_hold_none() {
    let (mut table, _) = table(&[held(901, 1, Some(7))]);
    let copy = table.clone();
    assert_eq!(copy, table);
    let (firefox, _) = app(&copy, "firefox");
    assert_eq!(copy.vram_total(firefox), VramTotal::Bytes(7));
    table.fill(None, VramSample::default(), Instant::now(), 600, None);
    assert!(table.rows().iter().enumerate().all(|(at, _)| {
        table
            .vram(u32::try_from(at).expect("a row index"))
            .next()
            .is_none()
    }));
}

#[test]
fn a_process_in_no_app_holds_nothing_and_breaks_nothing() {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut desktop = Collectors::new(&Source::at(std::path::PathBuf::from(DESKTOP)));
    let at = Instant::now();
    let gpus_sample = desktop.take(at, false);
    let gpus = gpus_sample.gpus.expect("the desktop's GPUs");
    let sample = collectors.take(at, false);
    let processes = sample.processes.and_then(Result::ok).expect("processes");
    let listed = [held(901, 0, Some(100)), held(951, 0, Some(200))];
    let mut table = AppTable::default();
    table.fill(
        Some(&processes),
        VramSample {
            gpus,
            listed: &listed,
        },
        at,
        600,
        None,
    );
    // Process 901 as one no app took: its place keeps the placeholder.
    let place = processes
        .processes
        .iter()
        .position(|process| process.pid() == 901)
        .expect("process 901");
    table.scratch.rows_of[place] = u32::MAX;
    table.fill_vram(&processes, gpus, &listed);
    let (firefox, _) = app(&table, "firefox");
    assert_eq!(table.vram_total(firefox), VramTotal::Bytes(200));
    assert_eq!(table.vram_total(row_of(&table, 901)), VramTotal::None);
}
