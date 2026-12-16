//! The Disks card's mounts: a meter of how full each mounted filesystem
//! is, one per device, by mount point.

use rinch::prelude::*;

use super::cards::{Value, heads};
use super::text::{Segment, UsedOf, Why, level, share};
use crate::frame::{Frame, Head, bytes};
use crate::graph::{Colour, Unit};

/// What a mount's meter shows: used, size and available bytes, or why
/// they are not known.
type Usage = Result<(f64, f64, f64), Option<rinchmon_probe::Unavailable>>;

/// One mount's meter: its mount point, used of size, what is still
/// available, and its source and type as the tooltip.
#[component]
fn meter(latest: Signal<Frame>, mount: &Head) -> NodeHandle {
    let key = mount.key.clone();
    let usage = Memo::new(move || -> Usage {
        latest.with(|frame| {
            let mount = frame.mounts.find(&key).ok_or(None)?;
            let usage = mount.values.usage?;
            Ok((
                bytes(usage.used_bytes()),
                bytes(usage.total_bytes),
                bytes(usage.available_bytes),
            ))
        })
    });
    let used = Memo::new(move || usage.get().ok().map(|(used, _, _)| used));
    let size = Memo::new(move || usage.get().ok().map(|(_, size, _)| size));
    let available = Memo::new(move || usage.get().ok().map(|(_, _, available)| available));
    let why = Memo::new(move || usage.get().err().flatten());
    let full = Memo::new(move || share(used.get(), size.get()));
    let about = format!("{} · {}", mount.label, mount.extra);
    let point = mount.key.clone();
    rsx! {
        div { class: "rinchmon-meter", "data-level": {move || level(full.get())},
            div { class: "rinchmon-meter-head",
                span { class: "rinchmon-meter-label", title: {about.clone()}, {point.clone()} }
                span { class: "rinchmon-meter-note", {move || Value(available.get(), Unit::Bytes)} " available" }
                span { class: "rinchmon-meter-value rinchmon-num", title: {move || Why(why.get())},
                    style: {move || UsedOf::room(size.get())},
                    {move || Value(used.get(), Unit::Bytes)} " of " {move || Value(size.get(), Unit::Bytes)}
                }
            }
            div { class: "rinchmon-meter-track",
                div { class: "rinchmon-meter-fill", style: {move || Segment(full.get(), Colour::IoRead.css())} }
            }
        }
    }
}

/// A meter per mount, remade only when the mounts change. The list gives
/// its count as `--rinchmon-mounts`, which caps its height at all of them.
#[component]
pub(super) fn meters(latest: Signal<Frame>) -> NodeHandle {
    let mounts = heads(latest, |frame| &frame.mounts);
    rsx! {
        div { class: "rinchmon-meters", style: {move || format!("--rinchmon-mounts:{}", mounts.get().len())},
            // Keyed by all the meter shows of its head, so a mount point
            // remounted from another source or as another type is remade.
            for mount in mounts.get() {
                div { key: format!("{}\u{0}{}\u{0}{}", mount.key, mount.label, mount.extra), class: "rinchmon-slot", {meter(__scope, latest, &mount)} }
            }
        }
    }
}
