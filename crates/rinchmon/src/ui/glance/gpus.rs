//! The glance strip's GPU cells: a busy dial and a VRAM dial for each GPU,
//! the busy dial badged with that GPU's own temperature. One GPU's two
//! dials are two cells, as the strip's others are; with several GPUs, the
//! strip is drawn smaller and each GPU's dials as one cell under its busy
//! dial's name, so that two fit the strip's row (the stylesheet, from the
//! strip's `data-gpus`).
//!
//! The cells are made again only when the GPUs change (one comes or goes,
//! or one's name changes), never for a sample: each reads its own GPU from
//! the frame by its key, and a GPU that goes takes its cells with it. Their
//! labels and tooltips are read from the GPUs' heads, which are copied only
//! when the GPUs change.

use std::rc::Rc;

use rinch::prelude::*;

use super::super::gpus::gpu_name;
use super::{Temperature, dial_cell};
use crate::frame::{Frame, GpuValues, Head};

/// The prefix the kernel names every DRM card's device with: `card%d`
/// (`drm_sysfs_minor_alloc`, `drivers/gpu/drm/drm_sysfs.c`), the number it was
/// handed as its driver loaded.
const CARD: &str = "card";

/// The label of one of `count` GPUs' busy dial, which names the GPU for
/// both its dials: the plain `GPU` while there is one; else `GPU` and the
/// card number in the GPU's key, the one its card below is titled with
/// (`GPU 1` for `card1`), so a label stays with its GPU when another comes
/// or goes. A key not named as a card is shown as it is.
fn label(key: &str, count: usize) -> String {
    if count <= 1 {
        return "GPU".to_owned();
    }
    let number = key
        .strip_prefix(CARD)
        .filter(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
    format!("GPU {}", number.unwrap_or(key))
}

/// Whether the strip has one GPU (or none) or several, as its `data-gpus`
/// tells the stylesheet.
pub(super) fn how_many(count: usize) -> &'static str {
    if count > 1 { "many" } else { "one" }
}

/// A GPU's dials' tooltip: its key and what it is called
/// (`card1: Navi 48`).
fn about(gpu: &Head) -> String {
    format!("{}: {}", gpu.key, gpu_name(gpu))
}

/// The GPU with `key` among `gpus`, as `of` reads it; `default` when it is
/// not among them.
fn of_head<T>(gpus: &[Head], key: &str, default: T, of: impl Fn(&Head, usize) -> T) -> T {
    gpus.iter()
        .find(|gpu| gpu.key == key)
        .map_or(default, |gpu| of(gpu, gpus.len()))
}

/// One GPU's pair of cells: how busy it is, with its temperature and its
/// name, and how full its VRAM is. A figure it has not got shows as a dash,
/// as a dial's missing figure does: a GPU asleep reports no VRAM, so leaving
/// the cell out would make it come and go.
#[component]
fn pair(latest: Signal<Frame>, gpus: Memo<Vec<Head>>, key: &str) -> NodeHandle {
    let key: Rc<str> = Rc::from(key);
    let read = |of: fn(&GpuValues) -> Option<f64>| {
        let key = Rc::clone(&key);
        Memo::new(move || {
            latest.with(|frame| frame.gpus.find(&key).and_then(|gpu| of(&gpu.values)))
        })
    };
    let busy = read(|gpu| gpu.busy.ok());
    let vram = read(GpuValues::vram_percent);
    let temperature = Temperature {
        celsius: read(GpuValues::hottest),
        share: read(GpuValues::nearest_limit),
    };
    let named = {
        let key = Rc::clone(&key);
        Memo::new(move || {
            of_head(&gpus.get(), &key, String::new(), |_, count| {
                label(&key, count)
            })
        })
    };
    let about = {
        let key = Rc::clone(&key);
        Memo::new(move || of_head(&gpus.get(), &key, String::new(), |gpu, _| about(gpu)))
    };
    let shown = Memo::new(|| true);
    let busy_cell = dial_cell(
        __scope,
        "gpu",
        named,
        busy,
        Some(temperature),
        shown,
        Some(about),
    );
    let vram_cell = dial_cell(
        __scope,
        "gpu",
        Memo::new(|| "VRAM".to_owned()),
        vram,
        None,
        shown,
        Some(about),
    );
    rsx! { div { class: "rinchmon-slot rinchmon-glance-pair", {busy_cell} {vram_cell} } }
}

/// The GPU cells: a pair for each of `gpus`, as
/// [`heads`](super::super::cards::heads) lists them, in the order they are
/// listed; and, while the GPUs could not be listed at all, one pair of dashes
/// in their place. Nothing when there is known to be no GPU.
#[component]
pub(super) fn cells(latest: Signal<Frame>, gpus: Memo<Vec<Head>>) -> NodeHandle {
    let unlisted = Memo::new(move || {
        latest.with(|frame| frame.gpus.list.is_empty() && frame.gpus.why.is_some())
    });
    let none = Memo::new(|| None);
    let fixed = |label: &'static str| Memo::new(move || label.to_owned());
    let unlisted_busy = dial_cell(__scope, "gpu", fixed("GPU"), none, None, unlisted, None);
    let unlisted_vram = dial_cell(__scope, "gpu", fixed("VRAM"), none, None, unlisted, None);
    rsx! {
        div { class: "rinchmon-slot",
            {unlisted_busy} {unlisted_vram}
            div { class: "rinchmon-slot",
                for gpu in gpus.get() {
                    div { key: gpu.key.clone(), class: "rinchmon-slot", {pair(__scope, latest, gpus, &gpu.key)} }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(key: &str, name: &str) -> Head {
        Head {
            key: key.to_owned(),
            label: "amdgpu".to_owned(),
            extra: "1002:7550".to_owned(),
            slot: "0000:03:00.0".to_owned(),
            name: name.to_owned(),
            unknown: None,
        }
    }

    #[test]
    fn one_gpu_keeps_the_plain_label() {
        assert_eq!(label("card1", 1), "GPU");
        assert_eq!(how_many(1), "one");
        assert_eq!(how_many(0), "one");
    }

    #[test]
    fn several_gpus_are_numbered_by_their_cards() {
        assert_eq!(label("card0", 2), "GPU 0");
        assert_eq!(label("card12", 6), "GPU 12");
        assert_eq!(how_many(2), "many");
    }

    #[test]
    fn a_key_not_named_as_a_card_is_shown_as_it_is() {
        assert_eq!(label("card", 2), "GPU card");
        assert_eq!(label("cardA", 2), "GPU cardA");
        assert_eq!(label("renderD128", 2), "GPU renderD128");
    }

    #[test]
    fn the_tooltip_names_the_gpu() {
        assert_eq!(about(&gpu("card1", "Navi 48")), "card1: Navi 48");
        assert_eq!(about(&gpu("card0", "")), "card0: amdgpu, 1002:7550");
    }

    #[test]
    fn a_label_follows_the_count_and_a_gpu_that_went_has_none() {
        let both = [gpu("card0", "iGPU"), gpu("card1", "dGPU")];
        let named = |gpus: &[Head], key: &str| {
            of_head(gpus, key, String::new(), |_, count| label(key, count))
        };
        assert_eq!(named(&both, "card1"), "GPU 1");
        // card0 goes: card1 is the only GPU, and plain again.
        assert_eq!(named(&both[1..], "card1"), "GPU");
        assert_eq!(named(&both[1..], "card0"), "");
    }
}

#[cfg(test)]
#[path = "gpus_tests.rs"]
mod window_tests;
