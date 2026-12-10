//! What a DRM client's `/proc/<pid>/fdinfo/<fd>` says of its engines, as
//! `Documentation/gpu/drm-usage-stats.rst` lays it out, and the share of
//! them it kept busy between two reads.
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

/// What one client's `fdinfo` says: its id and its engines. Kept between
/// reads, so a steady read allocates nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// `drm-client-id`, when written.
    pub(crate) client_id: Option<u64>,
    pub(crate) engines: Vec<Engine>,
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
}

/// The number a `fdinfo` value starts with (`12345 ns`, `\t4`).
fn number(value: &str) -> Option<u64> {
    value.split_whitespace().next()?.parse().ok()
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
        key.strip_prefix("drm-engine-").map(Self::Time)
    }
}

/// Reads a client's `fdinfo` text into `usage`, replacing what it held:
/// classes no longer written are dropped. Lines that are not usage keys,
/// or whose value is not a number, are skipped: a driver may write keys of
/// its own.
pub(crate) fn parse_fdinfo(text: &str, usage: &mut Usage) {
    usage.client_id = None;
    for engine in &mut usage.engines {
        engine.seen = false;
        engine.capacity = 1;
        engine.time = None;
        engine.cycles = None;
        engine.total = None;
    }
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (Some(key), Some(value)) = (Key::parse(key), number(value)) else {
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
        }
    }
    usage.engines.retain(|engine| engine.seen);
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
