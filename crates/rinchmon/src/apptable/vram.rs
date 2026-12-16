//! What each row's processes hold in VRAM, GPU by GPU, kept apart from
//! the rows: few processes hold any, so the many rows do not carry room
//! for it.
//!
//! A row's VRAM is its processes' and those under them, as its other
//! figures are: a process row's is its own and its descendants', an app
//! row's all its processes'. Each figure is resident VRAM
//! ([`ProcessVram::resident`]); a sum with a part not reported is not
//! known, rather than shown short.

use rinchmon_probe::gpu::{Gpu, ProcessVram};
use rinchmon_probe::room::make_room;
use rinchmon_probe::sampler::Processes;

use super::{AppTable, Text};

/// What a sample says of the VRAM its processes hold: the GPUs, and
/// each process's VRAM on them. The default has none.
#[derive(Debug, Default, Clone, Copy)]
pub struct VramSample<'a> {
    /// The sample's GPUs.
    pub gpus: &'a [Gpu],
    /// Each process's VRAM on them
    /// ([`Sample::process_vram`](rinchmon_probe::sampler::Sample::process_vram)).
    pub listed: &'a [ProcessVram],
}

/// What a row holds in VRAM on all GPUs together.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum VramTotal {
    /// None: its processes hold none, or none that could be read.
    #[default]
    None,
    /// Some, but a GPU does not report a part of it.
    NotReported,
    /// This many bytes.
    Bytes(u64),
}

/// What a row holds on one GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Held {
    /// The row's index.
    row: u32,
    /// The GPU, by its place in the table's GPUs.
    gpu: u16,
    /// Its resident VRAM there, in bytes; `None` when a part is not
    /// reported.
    resident: Option<u64>,
}

/// The VRAM tables keep: each row's on each GPU, and the GPUs.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Vram {
    /// What rows hold, in order of row, then of GPU.
    held: Vec<Held>,
    /// Each GPU's card name ([`Gpu::card`]), in the sample's order, in
    /// the table's text.
    cards: Vec<Text>,
}

impl Vram {
    /// Copies `source`'s into this one's buffers.
    pub(super) fn copy_from(&mut self, source: &Self) {
        self.held.clear();
        make_room(&mut self.held, source.held.len());
        self.held.extend_from_slice(&source.held);
        self.cards.clear();
        make_room(&mut self.cards, source.cards.len());
        self.cards.extend_from_slice(&source.cards);
    }

    /// The part of `held` that is row `at`'s.
    fn of(&self, at: u32) -> &[Held] {
        let start = self.held.partition_point(|held| held.row < at);
        let end = start + self.held[start..].partition_point(|held| held.row == at);
        &self.held[start..end]
    }
}

/// Two parts of a figure together: not known if either is not.
fn add(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    Some(a?.saturating_add(b?))
}

impl AppTable {
    /// Forgets what rows held: the processes could not be read.
    pub(super) fn clear_vram(&mut self) {
        self.vram.held.clear();
        self.vram.cards.clear();
    }

    /// Notes what each row holds in VRAM, from `listed`, the sample's
    /// processes' VRAM on `gpus`. Run once the sample's rows are written,
    /// before the ended rows are added back (they hold none).
    pub(super) fn fill_vram(
        &mut self,
        sample: &Processes<'_>,
        gpus: &[Gpu],
        listed: &[ProcessVram],
    ) {
        self.clear_vram();
        let vram = &mut self.vram;
        make_room(&mut vram.cards, gpus.len());
        for gpu in gpus {
            vram.cards.push(Text::written(&mut self.text, |text| {
                text.push_str(gpu.card());
            }));
        }
        let row_of = |pid: u32| {
            let at = sample
                .processes
                .binary_search_by_key(&pid, |process| process.pid())
                .ok()?;
            // A process put in no app's rows keeps the placeholder: it has
            // no row to hold its VRAM, and adds none.
            self.scratch
                .rows_of
                .get(at)
                .copied()
                .filter(|&row| row != u32::MAX)
        };
        // Each entry is added to its process's row and every row above.
        let wanted: usize = listed
            .iter()
            .filter_map(|entry| row_of(entry.pid))
            .map(|row| usize::from(self.rows[row as usize].depth) + 1)
            .sum();
        make_room(&mut vram.held, wanted);
        for entry in listed {
            let (Some(row), Ok(gpu)) = (row_of(entry.pid), u16::try_from(entry.gpu)) else {
                continue;
            };
            let mut at = Some(row);
            while let Some(row) = at {
                vram.held.push(Held {
                    row,
                    gpu,
                    resident: entry.resident,
                });
                at = self.rows[row as usize].parent;
            }
        }
        vram.held.sort_unstable_by_key(|held| (held.row, held.gpu));
        vram.held.dedup_by(|later, kept| {
            let same = (later.row, later.gpu) == (kept.row, kept.gpu);
            if same {
                kept.resident = add(kept.resident, later.resident);
            }
            same
        });
    }

    /// What the row at `at` holds in VRAM: on each GPU it holds any on,
    /// that GPU's card name ([`Gpu::card`]) and its resident bytes there,
    /// `None` when a part of them is not reported. Empty for a row whose
    /// processes hold none, or none that could be read.
    pub fn vram(&self, at: u32) -> impl Iterator<Item = (&str, Option<u64>)> {
        self.vram.of(at).iter().map(|held| {
            let card = self
                .vram
                .cards
                .get(usize::from(held.gpu))
                .map_or("", |card| self.text(*card));
            (card, held.resident)
        })
    }

    /// What the row at `at` holds in VRAM on all GPUs together.
    #[must_use]
    pub fn vram_total(&self, at: u32) -> VramTotal {
        let held = self.vram.of(at);
        if held.is_empty() {
            return VramTotal::None;
        }
        held.iter()
            .try_fold(0u64, |sum, held| Some(sum.saturating_add(held.resident?)))
            .map_or(VramTotal::NotReported, VramTotal::Bytes)
    }
}

#[cfg(test)]
impl AppTable {
    /// Notes that the row `id` holds `resident` bytes on the GPU whose
    /// card is `card`: tables for tests of what reads them.
    pub(crate) fn add_vram(&mut self, id: super::RowId, card: &str, resident: Option<u64>) {
        let (row, _) = self.find(id).expect("a row of that identity");
        let known = self.vram.cards.iter().position(|at| self.text(*at) == card);
        let gpu = known.unwrap_or_else(|| {
            let text = Text::written(&mut self.text, |text| text.push_str(card));
            self.vram.cards.push(text);
            self.vram.cards.len() - 1
        });
        self.vram.held.push(Held {
            row,
            gpu: u16::try_from(gpu).expect("a few GPUs"),
            resident,
        });
        self.vram
            .held
            .sort_unstable_by_key(|held| (held.row, held.gpu));
    }
}
