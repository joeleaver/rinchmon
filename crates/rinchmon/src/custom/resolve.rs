//! Resolving a wanted set against the devices of a sample: each name finds
//! its device, each selector its devices, once, when the set or a list of
//! devices changes, never on a steady sample.
//!
//! A device's key is used here for one thing: to find the device a saved
//! name means. A sensor resolved again keeps its id, and so its ring, by
//! what it [`Follows`]: its want, or the probe's [`Handle`] for its device,
//! never the device's key. A key's tier depends on the other devices
//! present: a second stick with the same serial moves the first to its
//! place, and a `mon0` with `wlp2s0`'s address moves `wlp2s0` to its name.
//! A ring kept by key would be lost, or given to another device, when one
//! arrives.

use rinchmon_probe::Unavailable;
use rinchmon_probe::handle::Handle;
use rinchmon_probe::names::{Class, Device, DeviceKey, Present};
use rinchmon_probe::sampler::Sample;

use super::layout::{
    Began, Entry, Follows, Kept, Layout, MAX_KEPT, OverCap, RingOf, Slot, Span, next_number,
};
use super::want::What;
use super::{Collision, Keep, SeenAs, SharedKey, Want, Wanted};

/// The place of each class in per-class arrays.
pub(super) fn class_index(class: Class) -> usize {
    match class {
        Class::Disk => 0,
        Class::Net => 1,
        Class::Gpu => 2,
    }
}

/// The devices of a class in a sample: as names see them, and the
/// probe's handle for each, in the same order.
struct Listed<'a> {
    present: Vec<Present<'a>>,
    handles: Vec<Handle>,
}

/// The devices of `class` in `sample`.
fn devices<'a>(sample: &Sample<'a>, class: Class) -> Result<Listed<'a>, Unavailable> {
    match class {
        Class::Disk => sample.disks.map(|disks| Listed {
            present: disks.items().iter().map(Present::disk).collect(),
            handles: disks.items().iter().map(|disk| disk.handle).collect(),
        }),
        Class::Net => sample.interfaces.map(|interfaces| Listed {
            present: interfaces.items().iter().map(Present::interface).collect(),
            handles: interfaces
                .items()
                .iter()
                .map(|interface| interface.handle)
                .collect(),
        }),
        Class::Gpu => sample.gpus.map(|gpus| Listed {
            present: gpus.iter().map(Present::gpu).collect(),
            handles: gpus.iter().map(rinchmon_probe::gpu::Gpu::handle).collect(),
        }),
    }
}

/// The probe's handle for the device at `index` of `class` in `sample`.
fn handle(sample: &Sample<'_>, class: Class, index: usize) -> Option<Handle> {
    match class {
        Class::Disk => Some(sample.disks.ok()?.items().get(index)?.handle),
        Class::Net => Some(sample.interfaces.ok()?.items().get(index)?.handle),
        Class::Gpu => Some(sample.gpus.ok()?.get(index)?.handle()),
    }
}

/// How the device at `index` of `class` in `sample` is seen now.
fn seen(sample: &Sample<'_>, class: Class, index: usize) -> Option<SeenAs> {
    match class {
        Class::Disk => {
            let disk = sample.disks.ok()?.items().get(index)?;
            let model = disk.model.as_ref().and_then(|model| model.as_deref().ok());
            Some(SeenAs {
                name: disk.stat.name.clone(),
                label: model.map_or("", str::trim).to_owned(),
            })
        }
        Class::Net => {
            let interface = sample.interfaces.ok()?.items().get(index)?;
            Some(SeenAs {
                name: interface.stat.name.clone(),
                label: String::new(),
            })
        }
        Class::Gpu => {
            let gpu = sample.gpus.ok()?.get(index)?;
            let label = match gpu.name() {
                Some(Ok(name)) => name.name.as_str(),
                _ => gpu.driver().ok().flatten().unwrap_or(""),
            };
            Some(SeenAs {
                name: gpu.card().to_owned(),
                label: label.to_owned(),
            })
        }
    }
}

/// `wanted`, resolved against `sample`'s devices. `old` is the layout
/// resolved before, of `old_wanted`: a sensor of an equal want that
/// [follows](Follows) the same thing keeps its id, and so its ring, and
/// how its device was last seen, unless it is a name that now finds a
/// device with another handle than its ring was recording.
pub(super) fn resolve(
    wanted: &Wanted,
    old_wanted: &Wanted,
    old: &Layout,
    sample: &Sample<'_>,
) -> Layout {
    let devices = Class::ALL.map(|class| devices(sample, class));
    let mut build = Build {
        sample,
        old_wanted,
        old,
        used: vec![false; old.sensors.len()],
        spans: Vec::with_capacity(wanted.len()),
        sensors: Vec::new(),
        keys: Vec::new(),
        seen: Vec::new(),
        collisions: Vec::new(),
    };
    for want in wanted.wants() {
        let start = build.sensors.len();
        let quantity = want.quantity();
        let class = quantity.class();
        let listed = devices[class_index(class)].as_ref();
        let total =
            matches!(want.what(), What::Name(name) if matches!(name.device(), Device::Total));
        // A class that cannot be listed now keeps the devices an equal want
        // had: one failed read erases no history. It is resolved again once
        // the list reads, as the readings see its generation move.
        if listed.is_err() && !total && build.keep_earlier(want) {
            build.spans.push(Span {
                start,
                len: build.sensors.len() - start,
            });
            continue;
        }
        match want.what() {
            What::Name(name) => match (name.device(), listed) {
                (Device::Total, _) => {
                    build.push(want, Slot::Total(quantity), Follows::Want, None, None);
                }
                (Device::One(key), Err(_)) => {
                    let (slot, key) = (Slot::Unlisted(quantity), Some(key.clone()));
                    build.push(want, slot, Follows::Want, key, None);
                }
                (Device::One(key), Ok(listed)) => {
                    let found = key.find(listed.present.iter().copied());
                    let (slot, seen) = match found {
                        Some(index) => (Slot::Item { index, quantity }, seen(sample, class, index)),
                        None => (Slot::Absent(quantity), None),
                    };
                    build.push(want, slot, Follows::Want, Some(key.clone()), seen);
                    if found.is_none() {
                        build.note_collision(key, class, listed);
                    }
                }
                (Device::Each, Err(_)) => {
                    build.push(
                        want,
                        Slot::Unlisted(quantity),
                        Follows::Unlisted,
                        None,
                        None,
                    );
                }
                (Device::Each, Ok(listed)) => {
                    for index in 0..listed.present.len() {
                        build.push_device(want, class, index, listed);
                    }
                }
            },
            What::Selector(selector) => match listed {
                Err(_) => {
                    build.push(
                        want,
                        Slot::Unlisted(quantity),
                        Follows::Unlisted,
                        None,
                        None,
                    );
                }
                Ok(listed) => {
                    for index in selector.expand(listed.present.iter().copied()) {
                        build.push_device(want, class, index, listed);
                    }
                }
            },
        }
        build.spans.push(Span {
            start,
            len: build.sensors.len() - start,
        });
    }
    build.finish(wanted)
}

/// A layout being made.
struct Build<'s, 'a> {
    sample: &'s Sample<'a>,
    old_wanted: &'s Wanted,
    old: &'s Layout,
    /// Which of the old layout's sensors a new one took already.
    used: Vec<bool>,
    spans: Vec<Span>,
    sensors: Vec<Entry>,
    keys: Vec<Option<DeviceKey>>,
    seen: Vec<Option<SeenAs>>,
    collisions: Vec<Option<Collision>>,
}

impl Build<'_, '_> {
    /// Adds the sensor of `want` of the device at `index` of `listed`, of
    /// `class`. It follows the device by its handle, never by its key.
    fn push_device(&mut self, want: &Want, class: Class, index: usize, listed: &Listed<'_>) {
        let slot = Slot::Item {
            index,
            quantity: want.quantity(),
        };
        let seen = seen(self.sample, class, index);
        let (key, follows) = (
            listed.present[index].key(),
            Follows::Device(listed.handles[index]),
        );
        self.push(want, slot, follows, key, seen);
    }

    /// Adds a sensor of `want` at `slot`, following `follows`, of the
    /// device `key`, seen now as `seen` when it is present.
    fn push(
        &mut self,
        want: &Want,
        slot: Slot,
        follows: Follows,
        key: Option<DeviceKey>,
        seen: Option<SeenAs>,
    ) {
        let found = match slot {
            Slot::Item { index, quantity } => handle(self.sample, quantity.class(), index),
            Slot::Total(_) | Slot::Absent(_) | Slot::Unlisted(_) => None,
        };
        let earlier = self
            .earlier(want, follows)
            .map(|at| (at, self.old.sensors[at]));
        // A name that finds another device than its ring was recording
        // starts a new sensor: the ring holds one device's history alone.
        let replaced = earlier.is_some_and(
            |(_, entry)| matches!((entry.device, found), (Some(was), Some(now)) if was != now),
        );
        let (id, began, device, earlier_seen) = match earlier {
            Some((at, entry)) if !replaced => (
                entry.id,
                entry.began,
                found.or(entry.device),
                self.old.seen[at].clone(),
            ),
            Some(_) => (next_number(), Began::NewDevice, found, None),
            None => (next_number(), Began::Fresh, found, None),
        };
        let seen = seen.or(earlier_seen).or_else(|| want.seen_as().cloned());
        self.sensors.push(Entry {
            slot,
            id,
            follows,
            kept: Kept::Latest,
            device,
            began,
        });
        self.keys.push(key);
        self.seen.push(seen);
        self.collisions.push(None);
    }

    /// Says why the sensor just pushed, of a name by `key` that finds none
    /// of `listed`, of `class`, finds none, when one of them has the key
    /// but shares it with another ([`DeviceKey::shares`]). The devices
    /// named are those other than the one the name was last seen as.
    fn note_collision(&mut self, key: &DeviceKey, class: Class, listed: &Listed<'_>) {
        let Some(shared) = SharedKey::of(key) else {
            return;
        };
        let mut with: Vec<String> = (0..listed.present.len())
            .filter(|&at| key.shares(&listed.present[at]))
            .filter_map(|at| seen(self.sample, class, at).map(|seen| seen.name))
            .collect();
        let last = self.seen.last().and_then(Option::as_ref);
        if let Some(at) = last.and_then(|last| with.iter().position(|name| *name == last.name)) {
            with.remove(at);
        }
        if let (false, Some(slot)) = (with.is_empty(), self.collisions.last_mut()) {
            *slot = Some(Collision {
                key: shared,
                with: with.into_boxed_slice(),
            });
        }
    }

    /// Adds the sensors an equal want had in the old layout, as they were,
    /// for a want whose class cannot be listed now: they keep their ids,
    /// and so their rings, until the list reads and they are resolved
    /// again. Their values are gaps meanwhile, as nothing of the class is
    /// read. Whether an equal want was there to take them from.
    fn keep_earlier(&mut self, want: &Want) -> bool {
        let (old, old_wanted) = (self.old, self.old_wanted);
        let Some(span) = old_wanted
            .wants()
            .iter()
            .zip(old.spans.iter())
            .filter(|(old_want, _)| old_want.what() == want.what())
            .map(|(_, span)| span.start..span.start + span.len)
            .find(|span| span.clone().all(|at| !self.used[at]))
        else {
            return false;
        };
        for at in span {
            self.used[at] = true;
            self.sensors.push(Entry {
                kept: Kept::Latest,
                ..old.sensors[at]
            });
            self.keys.push(old.keys[at].clone());
            self.seen.push(old.seen[at].clone());
            self.collisions.push(old.collisions[at].clone());
        }
        true
    }

    /// The old layout's sensor of a want equal to `want` that follows
    /// `follows`, and that no new sensor has taken yet, which it then
    /// takes. Never matched by device key: see [`Follows`].
    fn earlier(&mut self, want: &Want, follows: Follows) -> Option<usize> {
        let (old, old_wanted) = (self.old, self.old_wanted);
        let found = old_wanted
            .wants()
            .iter()
            .zip(old.spans.iter())
            .filter(|(old_want, _)| old_want.what() == want.what())
            .flat_map(|(_, span)| span.start..span.start + span.len)
            .find(|&at| !self.used[at] && old.sensors[at].follows == follows)?;
        self.used[found] = true;
        Some(found)
    }

    /// The layout, its rings given to the first [`MAX_KEPT`] sensors of
    /// wants that keep a history.
    fn finish(mut self, wanted: &Wanted) -> Layout {
        let mut rings = Vec::new();
        let mut asked = 0;
        for (want, span) in wanted.wants().iter().zip(&self.spans) {
            if want.keep() != Keep::History {
                continue;
            }
            for at in span.start..span.start + span.len {
                asked += 1;
                let sensor = &mut self.sensors[at];
                sensor.kept = if rings.len() < MAX_KEPT {
                    rings.push(RingOf {
                        id: sensor.id,
                        sensor: at,
                    });
                    Kept::Ring(rings.len() - 1)
                } else {
                    Kept::OverCap
                };
            }
        }
        Layout {
            generation: next_number(),
            spans: self.spans.into_boxed_slice(),
            sensors: self.sensors.into_boxed_slice(),
            keys: self.keys.into_boxed_slice(),
            seen: self.seen.into_boxed_slice(),
            collisions: self.collisions.into_boxed_slice(),
            rings: rings.into_boxed_slice(),
            over_cap: (asked > MAX_KEPT).then_some(OverCap {
                asked,
                kept: MAX_KEPT,
            }),
        }
    }
}
