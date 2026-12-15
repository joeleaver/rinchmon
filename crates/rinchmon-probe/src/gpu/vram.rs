//! How much of each GPU's own memory (VRAM) each process holds.
//!
//! Two sources, as the card's driver allows:
//!
//! - **DRM clients' `fdinfo`** (`gpu/fdinfo.rs`): each open DRM file writes
//!   the bytes its buffers hold in each memory region the driver names
//!   (`Documentation/gpu/drm-usage-stats.rst`). Which of those regions are
//!   the GPU's own memory is not in that document: each driver names its
//!   own. [`VramNames::of`] holds the drivers whose names are known, from
//!   their source; a region of any other driver, or any other region, is
//!   not counted as VRAM. A driver with no VRAM of its own (an integrated
//!   GPU's, the drivers of ARM GPUs, which write only the region `memory`,
//!   the name the document reserves for system memory) has no per-process
//!   VRAM to show.
//! - **NVML**, for NVIDIA's proprietary driver, which writes no memory in
//!   `fdinfo`: the processes the library lists as running compute or
//!   graphics work on the GPU, with the GPU memory it says each uses
//!   (`gpu/nvml.rs`).
//!
//! What each covers:
//!
//! - From `fdinfo`, only the processes this user may read (their owner's,
//!   or everyone's when run as root), as for the busy share from clients
//!   (`gpu/clients.rs`). Another user's process (a display server run as
//!   root, another user's session) is not listed, so the processes listed
//!   need not add up to the card's VRAM in use. Which it was is what the
//!   scan found: [`ProcessVramSource::AllClients`] when it followed the
//!   descriptors of another user's process and met none it could not
//!   read, [`ProcessVramSource::YourClients`] otherwise (another user's
//!   process could not be read, or none was seen, as with `/proc` mounted
//!   `hidepid=invisible`). A process is listed from the scan after it
//!   opens the GPU.
//! - From NVML, every process the library lists, whoever runs it, by its
//!   pid as the library gives it: the pid in the initial pid namespace,
//!   which is not the one a process in a container is known by inside it.
//!
//! **Counting.** A DRM file is counted once, however many descriptors
//! share it (`drm-client-id`, which the document says tells duplicated and
//! shared descriptors apart), with the process of lowest pid holding it
//! (a child given it by `fork`, or one passed it). A buffer shared between DRM
//! files, as a window's buffer is between an application and the display
//! server, is counted in full in each file that holds a handle to it, as
//! the document's `drm-resident-` and `drm-shared-` keys define them: the
//! figures of several processes can count one buffer more than once.
//! [`ProcessVram::shared`] says how much of a process's figure is such
//! buffers, where the driver writes it.

use super::fdinfo::Region;

/// Which of a driver's memory regions, as its clients' `fdinfo` names
/// them, are the GPU's own memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VramNames {
    /// One region of this name.
    Exactly(&'static str),
    /// Regions of this name followed by a number, one per memory of the
    /// device (a tile's, or a region's instance).
    Numbered(&'static str),
}

impl VramNames {
    /// The VRAM regions of `driver`, from the driver's source. `None` for a
    /// driver not known to write any: its regions are not taken as VRAM.
    pub(crate) fn of(driver: Option<&str>) -> Option<Self> {
        match driver? {
            // `drivers/gpu/drm/amd/amdgpu/amdgpu_fdinfo.c`: the placements
            // `cpu`, `gtt` and `vram`, and the GPU's small on-chip memories
            // (`gds`, `gws`, `oa`) and apertures (`doorbell`, `mmioremap`).
            "amdgpu" => Some(Self::Exactly("vram")),
            // `drivers/gpu/drm/xe/xe_drm_client.c` and
            // `Documentation/gpu/xe/xe-drm-usage-stats.rst`: `system`,
            // `gtt`, `stolen`, and `vram0`, `vram1` for each tile's VRAM.
            "xe" => Some(Self::Numbered("vram")),
            // `drivers/gpu/drm/i915/i915_drm_client.c` writes each region's
            // `uabi_name` (`intel_memory_region.c`): `system0`, the stolen
            // regions, and `local0`, `local1` for the device's memory.
            "i915" => Some(Self::Numbered("local")),
            _ => None,
        }
    }

    /// Whether `region` is one of them.
    fn contains(self, region: &str) -> bool {
        match self {
            Self::Exactly(name) => region == name,
            Self::Numbered(prefix) => region.strip_prefix(prefix).is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
            }),
        }
    }

    /// What one client holds in these regions, summed: `None` when it
    /// writes none of them. A key written for none of them is `None`.
    pub(crate) fn sum(self, regions: &[Region]) -> Option<Holding> {
        let mut holding: Option<Holding> = None;
        for region in regions.iter().filter(|r| self.contains(&r.name)) {
            let into = holding.get_or_insert_default();
            into.resident = add(into.resident, region.resident);
            into.total = add(into.total, region.total);
            into.shared = add(into.shared, region.shared);
        }
        holding
    }
}

/// Two optional figures together: `None` only when both are.
fn add(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (a, b) => a.or(b),
    }
}

/// Bytes held in a GPU's own memory, by one DRM client or one process.
/// Each is `None` when the driver does not write it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Holding {
    resident: Option<u64>,
    total: Option<u64>,
    shared: Option<u64>,
}

impl Holding {
    /// Bytes resident, as NVML gives them for a process.
    pub(crate) fn resident(bytes: Option<u64>) -> Self {
        Self {
            resident: bytes,
            ..Self::default()
        }
    }
}

/// Where a GPU's [`ProcessVram`] figures come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessVramSource {
    /// Its DRM clients' `fdinfo`, of only the processes this user can
    /// read: some other user's could not be read, or none was seen.
    YourClients,
    /// Its DRM clients' `fdinfo`, of every process: rinchmon read another
    /// user's and none failed it (it runs as root, or with the privilege
    /// to trace every process).
    AllClients,
    /// Its management library (NVML): every process it lists.
    Library,
}

/// The memory one process holds in one GPU's own memory (VRAM), as
/// [`GpuReader::process_vram`](super::GpuReader::process_vram) lists it.
/// How the figures are counted, and which processes are listed, is in the
/// module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessVram {
    /// The process.
    pub pid: u32,
    /// The GPU, by its place in the list
    /// [`GpuReader::sample`](super::GpuReader::sample) returns.
    pub gpu: usize,
    /// Bytes of its buffers in VRAM now (`drm-resident-`; NVML's used GPU
    /// memory). `None` when the driver does not say.
    pub resident: Option<u64>,
    /// Bytes of all its buffers meant for VRAM, whether there now or not
    /// (`drm-total-`). `None` when the driver does not say (NVML).
    pub total: Option<u64>,
    /// Bytes of those buffers shared with another DRM file
    /// (`drm-shared-`), which are counted in that file's figure too. `None`
    /// when the driver does not say (NVML).
    pub shared: Option<u64>,
}

impl ProcessVram {
    /// What `pid` holds on GPU `gpu`.
    pub(crate) fn new(pid: u32, gpu: usize, holding: Holding) -> Self {
        Self {
            pid,
            gpu,
            resident: holding.resident,
            total: holding.total,
            shared: holding.shared,
        }
    }
}

/// Sorts `list` by process and GPU, and makes each process's entries on
/// one GPU one, their figures added. Allocates nothing.
pub(crate) fn merge(list: &mut Vec<ProcessVram>) {
    list.sort_unstable_by_key(|entry| (entry.pid, entry.gpu));
    list.dedup_by(|later, kept| {
        let same = later.pid == kept.pid && later.gpu == kept.gpu;
        if same {
            kept.resident = add(kept.resident, later.resident);
            kept.total = add(kept.total, later.total);
            kept.shared = add(kept.shared, later.shared);
        }
        same
    });
}

#[cfg(test)]
#[path = "vram_tests.rs"]
mod tests;
