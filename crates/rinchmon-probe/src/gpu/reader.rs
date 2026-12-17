//! [`GpuReader`]: finds the cards and reads them all on each sample,
//! taking the busy share of a card whose driver gives none from its DRM
//! clients.

use std::path::PathBuf;
use std::time::Instant;

use super::Gpu;
use super::clients::{Clients, Want};
use super::discover::is_card;
use super::name::PciIds;
use super::nvml::{self, LibraryState, Opener};
use super::vram::{self, ProcessVram};
use crate::error::{ProbeError, Unavailable};
use crate::place::DeviceTree;
use crate::source::Source;
use crate::sysfs;

/// Reads every GPU on each [`sample`](Self::sample).
///
/// The cards and their hwmon chips are found on the first sample and kept:
/// a steady sample reads only the value files, into one reused buffer, and
/// allocates nothing. Call [`rescan`](Self::rescan) to find them again after
/// a card is added or its driver reloaded.
#[derive(Debug)]
pub struct GpuReader {
    dir: PathBuf,
    /// The source, for its PCI ID database, read again on each rescan.
    source: Source,
    /// Its device tree, where each card's device is found.
    tree: DeviceTree,
    buf: String,
    gpus: Vec<Gpu>,
    scanned: bool,
    /// NVML, for the cards bound to `nvidia`.
    library: LibraryState,
    /// How NVML is opened: not at all for a source other than the live
    /// system, since it reads the hardware rather than the source's files.
    open: Opener,
    /// The cards' DRM clients, for the busy share of a card whose driver
    /// gives none.
    clients: Clients,
    /// What this sample does with each card's clients.
    wants: Vec<Want>,
    /// The `power/runtime_status` of each card read through NVML, read
    /// again just before it is opened.
    served: Vec<PathBuf>,
    /// The buffer those are read into.
    check_buf: String,
    /// The VRAM each process holds on each card, at the last sample.
    process_vram: Vec<ProcessVram>,
    /// How many times the cards were found: see [`generation`](Self::generation).
    generation: u64,
}

/// The opener for a source that is not the live system: there is no
/// library to read it with.
fn no_library() -> Result<Box<dyn nvml::Library>, Unavailable> {
    Err(Unavailable::NoLibrary(nvml::NVML))
}

impl GpuReader {
    /// A reader of `source`'s `sys/class/drm`, naming cards from its PCI ID
    /// database under `usr/share/` when they do not name themselves.
    ///
    /// The cards bound to `nvidia` are read through NVML, only for the live
    /// system ([`Source::live`]); in any other source they report each
    /// reading as [`Unavailable::NoLibrary`], as on a system without it.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        let open = if source.is_live() {
            nvml::open_nvml
        } else {
            no_library
        };
        Self::with_opener(source, open)
    }

    /// A reader that opens its management library with `open`.
    pub(super) fn with_opener(source: &Source, open: Opener) -> Self {
        Self {
            dir: source.sys_path("class/drm"),
            source: source.clone(),
            tree: DeviceTree::new(source.sys_path("devices")),
            buf: String::new(),
            gpus: Vec::new(),
            scanned: false,
            library: LibraryState::default(),
            open,
            clients: Clients::new(source),
            wants: Vec::new(),
            served: Vec::new(),
            check_buf: String::new(),
            process_vram: Vec::new(),
            generation: 0,
        }
    }

    /// Finds the cards again; the next sample reads them.
    ///
    /// A card whose files cannot be read is kept, those of its readings
    /// [`Unavailable`]. A card found before keeps its [handle](Gpu::handle)
    /// when it is the same card ([`Gpu::is_same_card`]): by its PCI slot
    /// and ids, so also under another number after its driver reloads; by
    /// where its device is, for one with no slot; by its name only for a
    /// card with no device. One not found before, or that cannot be told
    /// apart, gets a new handle.
    ///
    /// So a card swapped in between two scans, in the same slot and of the
    /// same make and model (the same PCI vendor and device ids),
    /// keeps the old card's handle: nothing the kernel shows tells the two
    /// apart. Its history carries on the old card's line.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the class directory exists but cannot be
    /// listed. The cards found before are then kept as they were, with
    /// their handles, and read on the next sample as before.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        let names = sysfs::list_dir(&self.dir)?;
        let mut known = std::mem::take(&mut self.gpus);
        let mut pci_ids = PciIds::new(&self.source);
        for name in names {
            if is_card(&name) {
                let card_dir = self.dir.join(&name);
                let mut gpu = Gpu::discover(name, &card_dir, &self.tree, &mut pci_ids);
                if let Some(at) = known.iter().position(|was| gpu.is_same_card(was)) {
                    gpu.handle = known.swap_remove(at).handle;
                }
                self.gpus.push(gpu);
            }
        }
        self.clients.reset(self.gpus.len());
        self.process_vram.clear();
        self.served.clear();
        for gpu in self.gpus.iter().filter(|gpu| gpu.has_library()) {
            self.served.push(gpu.runtime_status().to_path_buf());
        }
        self.scanned = true;
        self.generation += 1;
        Ok(())
    }

    /// How many times the cards were found ([`rescan`](Self::rescan)):
    /// while it stays the same, each card is at the same place in the list.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Reads every card now, `at`, in the order of their numbers. Power
    /// taken from an energy counter is the power over the time since it
    /// was last read.
    ///
    /// Nothing is read that would keep a card awake (`gpu/pace.rs`): a
    /// card under runtime PM has its values held between reads made no
    /// more often than its autosuspend delay allows
    /// ([`Gpu::read_every`]), and NVML is open only while every card bound
    /// to `nvidia` is awake, and kept open after a read only while none of
    /// them can runtime suspend.
    ///
    /// # Errors
    ///
    /// The errors of [`rescan`](Self::rescan) on the first sample. A card
    /// attribute or sensor that cannot be read or parsed is
    /// [`Unavailable`]; the rest are read as usual.
    pub fn sample(&mut self, at: Instant) -> Result<&[Gpu], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        self.check(at);
        self.read(at);
        Ok(&self.gpus)
    }

    /// Reads, `at`, which cards sleep and their runtime-PM policies.
    pub(super) fn check(&mut self, at: Instant) {
        for gpu in &mut self.gpus {
            gpu.check(at, &mut self.buf);
        }
    }

    /// Reads, `at`, what each card's sleep and pace allow.
    pub(super) fn read(&mut self, at: Instant) {
        let served = || self.gpus.iter().filter(|gpu| gpu.has_library());
        let checked = served().all(Gpu::may_open_library);
        let may_hold = served().all(Gpu::may_hold_library);
        let library_every = if may_hold {
            None
        } else {
            served().filter_map(Gpu::pace_every).max()
        };
        let one_asleep = !served().all(Gpu::is_awake);
        for gpu in self.gpus.iter_mut().filter(|gpu| gpu.has_library()) {
            gpu.set_library_pace(library_every, one_asleep);
        }
        let (paths, buf) = (&self.served, &mut self.check_buf);
        let mut may_open = || {
            checked
                && paths
                    .iter()
                    .all(|path| sysfs::is_suspended(path, buf) == Ok(false))
        };
        self.wants.clear();
        for gpu in &mut self.gpus {
            gpu.read(
                at,
                &mut self.library,
                self.open,
                &mut may_open,
                &mut self.buf,
            );
            self.wants.push(gpu.clients_want());
        }
        if !may_hold && self.library.is_open() {
            self.library.close();
            for gpu in &mut self.gpus {
                gpu.library_closed();
            }
        }
        let gpus = &self.gpus;
        self.clients.sample(at, &self.wants, |node| {
            gpus.iter()
                .position(|gpu| gpu.nodes.iter().any(|n| n == node))
        });
        for (index, gpu) in self.gpus.iter_mut().enumerate() {
            if self.wants[index] == Want::Read && gpu.takes_client_busy() {
                gpu.set_client_busy(self.clients.busy(index));
            }
            gpu.finish(at, self.clients.read(index));
        }
        self.process_vram.clear();
        let gpus = &self.gpus;
        self.clients.vram(
            |card| gpus.get(card).and_then(Gpu::vram_names),
            &mut self.process_vram,
        );
        for (index, gpu) in self.gpus.iter_mut().enumerate() {
            let clients_vram = self.clients.writes_vram(index);
            gpu.list_process_vram(index, clients_vram, &mut self.process_vram);
        }
        vram::merge(&mut self.process_vram);
    }

    /// The GPUs, as the last [`sample`](Self::sample) left them.
    #[must_use]
    pub fn gpus(&self) -> &[Gpu] {
        &self.gpus
    }

    /// The VRAM each process held on each GPU at the last sample, one entry
    /// per process and GPU, sorted by pid and then GPU. Only processes
    /// with a figure are listed: a GPU whose
    /// [`process_vram`](Gpu::process_vram) is `None` has none, and one
    /// whose figures come from its DRM clients has only the processes
    /// rinchmon can read (see [`ProcessVramSource`](super::ProcessVramSource)).
    /// Its figures are held between reads of a card under runtime PM, as
    /// its own values are: while they are held, an entry can name a
    /// process that has ended since, under a pid the kernel may have given
    /// another process by then, until the card's next read.
    #[must_use]
    pub fn process_vram(&self) -> &[ProcessVram] {
        &self.process_vram
    }

    /// Whether its library is open.
    #[cfg(test)]
    pub(super) fn library_is_open(&self) -> bool {
        self.library.is_open()
    }
}
