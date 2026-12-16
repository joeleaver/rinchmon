//! What a DRM client's `/proc/<pid>/fdinfo/<fd>` says of its engines and
//! its memory, as `Documentation/gpu/drm-usage-stats.rst` lays it out, and
//! the share of its engines it kept busy between two reads.
//!
//! The keys read, as the document names them:
//!
//! - `drm-client-id`: one number per open DRM file. Several descriptors (a
//!   `dup`, a child after `fork`) can share one; each is counted once.
//! - `drm-engine-<class>: <ns> ns`: busy time on the engines of `class`
//!   (i915: `render`, `copy`, `video`, `video-enhance`).
//! - `drm-cycles-<class>` and `drm-total-cycles-<class>`: busy cycles, out
//!   of the GPU's cycles in the same time (xe: `rcs`, `bcs`, `vcs`, `vecs`,
//!   `ccs`). Cycles are used only with their total: a driver may write
//!   busy cycles alone, beside the time (msm, panfrost), and those cannot
//!   be set against wall time, so the time is used then.
//! - `drm-engine-capacity-<class>`: how many engines of the class there
//!   are; 1 when not written.
//! - `drm-resident-<region>`: the bytes of the client's buffers whose
//!   backing store is in the memory region `region`, as the driver names
//!   it (amdgpu: `vram`, `gtt`, `cpu`; xe: `vram0`, `system`). Its older
//!   name `drm-memory-<region>`, which the document gives as a deprecated
//!   alias that amdgpu still writes, is read when the new one is not.
//! - `drm-total-<region>`: the bytes of all the client's buffers in the
//!   region, shared and private, whether backed or not.
//! - `drm-shared-<region>`: the bytes of those shared with another DRM
//!   file, which hold more than one handle.
//!
//! A memory value is bytes, or carries the unit `KiB` or `MiB`, the only
//! ones the document allows. A value in any other unit is skipped, not
//! guessed at.

use std::time::Instant;

/// What one client's `fdinfo` says of one class of engines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Engine {
    /// The class, as the driver names it (`render`, `rcs`).
    pub(crate) class: String,
    /// The engines of the class.
    pub(crate) capacity: u32,
    /// Busy time in nanoseconds (`drm-engine-`).
    pub(crate) time: Option<u64>,
    /// Busy cycles (`drm-cycles-`).
    pub(crate) cycles: Option<u64>,
    /// The GPU's cycles in the same time (`drm-total-cycles-`).
    pub(crate) total: Option<u64>,
    /// Whether the last read wrote its busy time or cycles.
    seen: bool,
}

/// What one client's `fdinfo` says of one memory region, in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Region {
    /// The region, as the driver names it (`vram`, `vram0`, `local0`).
    pub(crate) name: String,
    /// Bytes resident in it (`drm-resident-`, or `drm-memory-`).
    pub(crate) resident: Option<u64>,
    /// Bytes of all its buffers (`drm-total-`).
    pub(crate) total: Option<u64>,
    /// Bytes of its buffers shared with another file (`drm-shared-`).
    pub(crate) shared: Option<u64>,
    /// Whether the last read wrote `drm-resident-` for it, which
    /// `drm-memory-` does not replace.
    resident_key: bool,
    /// Whether the last read wrote any of its keys.
    seen: bool,
}

/// What one client's `fdinfo` says: its id, its engines and its memory.
/// Kept between reads, so a steady read allocates nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// `drm-client-id`, when written.
    pub(crate) client_id: Option<u64>,
    pub(crate) engines: Vec<Engine>,
    pub(crate) regions: Vec<Region>,
}

impl Usage {
    /// The engine of `class`, added if it is new.
    fn engine(&mut self, class: &str) -> &mut Engine {
        let at = if let Some(at) = self.engines.iter().position(|e| e.class == class) {
            at
        } else {
            self.engines.push(Engine {
                class: class.to_owned(),
                capacity: 1,
                time: None,
                cycles: None,
                total: None,
                seen: false,
            });
            self.engines.len() - 1
        };
        &mut self.engines[at]
    }

    /// The memory region `name`, added if it is new.
    fn region(&mut self, name: &str) -> &mut Region {
        let at = if let Some(at) = self.regions.iter().position(|r| r.name == name) {
            at
        } else {
            self.regions.push(Region {
                name: name.to_owned(),
                resident: None,
                total: None,
                shared: None,
                resident_key: false,
                seen: false,
            });
            self.regions.len() - 1
        };
        let region = &mut self.regions[at];
        region.seen = true;
        region
    }
}

/// The number a `fdinfo` value starts with (`12345 ns`, `\t4`).
fn number(value: &str) -> Option<u64> {
    value.split_whitespace().next()?.parse().ok()
}

/// A memory value in bytes: a number, with no unit or `KiB` or `MiB`.
fn bytes(value: &str) -> Option<u64> {
    let mut words = value.split_whitespace();
    let number: u64 = words.next()?.parse().ok()?;
    let scale = match words.next() {
        None => 1,
        Some("KiB") => 1 << 10,
        Some("MiB") => 1 << 20,
        Some(_) => return None,
    };
    if words.next().is_some() {
        return None;
    }
    number.checked_mul(scale)
}

/// A usage key of `fdinfo`, and the class it names.
enum Key<'a> {
    ClientId,
    Capacity(&'a str),
    TotalCycles(&'a str),
    /// `drm-engine-<class>`, in nanoseconds.
    Time(&'a str),
    /// `drm-cycles-<class>`.
    Cycles(&'a str),
    /// `drm-resident-<region>`.
    Resident(&'a str),
    /// `drm-memory-<region>`, the deprecated alias of `drm-resident-`.
    Memory(&'a str),
    /// `drm-total-<region>`.
    Total(&'a str),
    /// `drm-shared-<region>`.
    Shared(&'a str),
}

impl<'a> Key<'a> {
    fn parse(key: &'a str) -> Option<Self> {
        if key == "drm-client-id" {
            return Some(Self::ClientId);
        }
        // The capacity key is tried before `drm-engine-`, which it starts
        // with.
        if let Some(class) = key.strip_prefix("drm-engine-capacity-") {
            return Some(Self::Capacity(class));
        }
        if let Some(class) = key.strip_prefix("drm-total-cycles-") {
            return Some(Self::TotalCycles(class));
        }
        if let Some(class) = key.strip_prefix("drm-cycles-") {
            return Some(Self::Cycles(class));
        }
        if let Some(class) = key.strip_prefix("drm-engine-") {
            return Some(Self::Time(class));
        }
        if let Some(region) = key.strip_prefix("drm-resident-") {
            return Some(Self::Resident(region));
        }
        if let Some(region) = key.strip_prefix("drm-memory-") {
            return Some(Self::Memory(region));
        }
        // `drm-total-cycles-` was tried above.
        if let Some(region) = key.strip_prefix("drm-total-") {
            return Some(Self::Total(region));
        }
        key.strip_prefix("drm-shared-").map(Self::Shared)
    }

    /// Whether its value is memory, in bytes with an optional unit.
    fn is_memory(&self) -> bool {
        matches!(
            self,
            Self::Resident(_) | Self::Memory(_) | Self::Total(_) | Self::Shared(_)
        )
    }
}

/// Reads a client's `fdinfo` text into `usage`, replacing what it held:
/// classes and regions no longer written are dropped. Lines that are not
/// usage keys, or whose value is not a number, are skipped: a driver may
/// write keys of its own.
pub(crate) fn parse_fdinfo(text: &str, usage: &mut Usage) {
    usage.client_id = None;
    for engine in &mut usage.engines {
        engine.seen = false;
        engine.capacity = 1;
        engine.time = None;
        engine.cycles = None;
        engine.total = None;
    }
    for region in &mut usage.regions {
        region.seen = false;
        region.resident_key = false;
        region.resident = None;
        region.total = None;
        region.shared = None;
    }
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let Some(key) = Key::parse(key.trim_end()) else {
            continue;
        };
        let value = if key.is_memory() {
            bytes(value)
        } else {
            number(value)
        };
        let Some(value) = value else {
            continue;
        };
        match key {
            Key::ClientId => usage.client_id = Some(value),
            Key::Capacity(class) => {
                if let Ok(capacity) = u32::try_from(value) {
                    usage.engine(class).capacity = capacity.max(1);
                }
            }
            Key::TotalCycles(class) => usage.engine(class).total = Some(value),
            Key::Time(class) => {
                let engine = usage.engine(class);
                engine.time = Some(value);
                engine.seen = true;
            }
            Key::Cycles(class) => {
                let engine = usage.engine(class);
                engine.cycles = Some(value);
                engine.seen = true;
            }
            Key::Resident(name) => {
                let region = usage.region(name);
                region.resident = Some(value);
                region.resident_key = true;
            }
            // The alias gives way to the key it stands for, in whichever
            // order the two are written.
            Key::Memory(name) => {
                let region = usage.region(name);
                if !region.resident_key {
                    region.resident = Some(value);
                }
            }
            Key::Total(name) => usage.region(name).total = Some(value),
            Key::Shared(name) => usage.region(name).shared = Some(value),
        }
    }
    usage.engines.retain(|engine| engine.seen);
    usage.regions.retain(|region| region.seen);
}

/// The share of one class's engines a client kept busy between two reads:
/// `before` at `then` and `now` at `at`. Busy cycles over the GPU's cycles
/// when both reads have both and the GPU's moved on, as
/// `drm-usage-stats.rst` says; otherwise busy time over wall time. `None`
/// when there is no share to take: neither is in both reads, a counter
/// went back, or no time passed.
pub(crate) fn share(before: &Engine, then: Instant, now: &Engine, at: Instant) -> Option<f64> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a share needs no exact integers"
    )]
    let ratio = |busy: u64, of: u64| busy as f64 / of as f64;
    if let (Some(c0), Some(t0), Some(c1), Some(t1)) =
        (before.cycles, before.total, now.cycles, now.total)
        && let Some(total) = t1.checked_sub(t0).filter(|total| *total > 0)
    {
        return Some(ratio(c1.checked_sub(c0)?, total));
    }
    let busy = now.time?.checked_sub(before.time?)?;
    let nanos = u64::try_from(at.checked_duration_since(then)?.as_nanos()).ok()?;
    (nanos > 0).then(|| ratio(busy, nanos))
}

#[cfg(test)]
#[path = "fdinfo_tests.rs"]
mod tests;
