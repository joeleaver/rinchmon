//! [`GpuReader`]: finds the cards and reads them all on each sample,
//! taking the busy share of a card whose driver gives none from its DRM
//! clients.

use std::path::PathBuf;
use std::time::Instant;

use super::clients::Clients;
use super::name::PciIds;
use super::nvml::{self, LibraryState, Opener};
use super::{BusySource, Gpu, is_card};
use crate::error::{ProbeError, Unavailable};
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
    /// Which cards' clients to read in this sample.
    wanted: Vec<bool>,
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
            buf: String::new(),
            gpus: Vec::new(),
            scanned: false,
            library: LibraryState::default(),
            open,
            clients: Clients::new(source),
            wanted: Vec::new(),
        }
    }

    /// Finds the cards again; the next sample reads them.
    ///
    /// A card whose files cannot be read is kept, those of its readings
    /// [`Unavailable`].
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the class directory exists but cannot be
    /// listed.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        self.gpus.clear();
        self.library.retry();
        let mut pci_ids = PciIds::new(&self.source);
        for name in sysfs::list_dir(&self.dir)? {
            if is_card(&name) {
                let card_dir = self.dir.join(&name);
                self.gpus.push(Gpu::discover(name, &card_dir, &mut pci_ids));
            }
        }
        self.clients.reset(self.gpus.len());
        self.scanned = true;
        Ok(())
    }

    /// Reads every card now, `at`, in the order of their numbers. Power
    /// taken from an energy counter is the power over the time since the
    /// last sample.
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
        self.wanted.clear();
        for gpu in &mut self.gpus {
            gpu.sample(at, &mut self.library, self.open, &mut self.buf);
            self.wanted.push(gpu.wants_clients());
        }
        let gpus = &self.gpus;
        self.clients.sample(at, &self.wanted, |node| {
            gpus.iter()
                .position(|gpu| gpu.nodes.iter().any(|n| n == node))
        });
        for (index, gpu) in self.gpus.iter_mut().enumerate() {
            if self.wanted[index] {
                gpu.readings.busy = self.clients.busy(index).map(Ok);
                gpu.busy_source = gpu.readings.busy.is_some().then_some(BusySource::Clients);
            }
        }
        Ok(&self.gpus)
    }
}
