//! The GPU cells in a window, fed frames by hand: a pair for each GPU, each
//! reading its own GPU, and a GPU that comes or goes taking its cells with
//! it.

use std::io::ErrorKind;

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon_probe::Unavailable;

use super::super::super::cards::heads;
use super::{cells, how_many};
use crate::frame::{Frame, GpuValues, Head, Item, Labelled};

/// A GPU `key`, `busy` percent busy, with `vram` used of 100 bytes when it
/// reports VRAM, and one sensor at `celsius` against a limit of 100.
fn gpu(key: &str, busy: f64, vram: Option<u64>, celsius: f64) -> Item<GpuValues> {
    Item {
        head: Head {
            key: key.to_owned(),
            name: format!("Name of {key}"),
            ..Head::default()
        },
        values: GpuValues {
            busy: Ok(busy),
            vram: vram.map(|used| (used, 100)).ok_or(None),
            temperatures: vec![Labelled {
                label: "edge".to_owned(),
                value: Ok(celsius),
                limit: Ok(100.0),
            }],
            ..GpuValues::default()
        },
    }
}

/// A frame of `gpus`, at list `generation`.
fn frame(gpus: Vec<Item<GpuValues>>, generation: u64) -> Frame {
    let mut frame = Frame::default();
    frame.gpus.list = gpus;
    frame.gpus.generation = generation;
    frame
}

/// The shown cells' text: each dial's figure and label, and its badge's.
fn shown(app: &TestApp) -> Vec<String> {
    app.query_all(".rinchmon-glance-item")
        .iter()
        .filter(|cell| app.attribute(*cell, "style").as_deref() != Some("display: none"))
        .map(|cell| app.text(cell))
        .collect()
}

/// The GPUs' dials' tooltips, past the pair kept for GPUs that could not
/// be listed, which has none.
fn tooltips(app: &TestApp) -> Vec<Option<String>> {
    let dials = app.query_all(".rinchmon-glance-body > div");
    dials[2..]
        .iter()
        .map(|dial| app.attribute(dial, "title"))
        .collect()
}

/// The GPU cells of `latest`, in a strip.
fn mounted(latest: Signal<Frame>) -> TestApp {
    let mut app = TestApp::mount(move |__scope: &mut RenderScope| {
        let gpus = heads(latest, |frame| &frame.gpus);
        let cells = cells(__scope, latest, gpus);
        rsx! {
            section { class: "rinchmon-glance", "data-gpus": {move || how_many(gpus.get().len())},
                {cells}
            }
        }
    });
    app.settle();
    app
}

#[test]
fn each_gpu_has_its_own_pair_with_its_own_temperature() {
    let latest = Signal::new(frame(
        vec![
            gpu("card0", 12.0, Some(40), 50.0),
            gpu("card1", 90.0, None, 70.0),
        ],
        1,
    ));
    let app = mounted(latest);
    assert_eq!(
        shown(&app),
        ["12%GPU 050°", "40%VRAM", "90%GPU 170°", "\u{2013}%VRAM"]
    );
    assert_eq!(
        tooltips(&app),
        [
            Some("card0: Name of card0".to_owned()),
            Some("card0: Name of card0".to_owned()),
            Some("card1: Name of card1".to_owned()),
            Some("card1: Name of card1".to_owned()),
        ]
    );
}

#[test]
fn a_gpu_that_goes_takes_its_cells_and_one_that_comes_brings_them() {
    let latest = Signal::new(frame(
        vec![
            gpu("card0", 12.0, Some(40), 50.0),
            gpu("card1", 90.0, Some(20), 70.0),
        ],
        1,
    ));
    let mut app = mounted(latest);
    let gpus = |app: &TestApp| {
        let slot = app.query("[data-gpus]").expect("the GPUs' slot");
        app.attribute(&slot, "data-gpus")
    };
    assert_eq!(app.query_all(".rinchmon-glance-item").len(), 2 + 4);
    assert_eq!(gpus(&app).as_deref(), Some("many"));

    // card0 goes: card1's pair stays, under the plain labels.
    latest.set(frame(vec![gpu("card1", 80.0, Some(30), 60.0)], 2));
    app.settle();
    assert_eq!(app.query_all(".rinchmon-glance-item").len(), 2 + 2);
    assert_eq!(shown(&app), ["80%GPU60°", "30%VRAM"]);
    assert_eq!(gpus(&app).as_deref(), Some("one"));

    // A third comes, after it.
    latest.set(frame(
        vec![
            gpu("card1", 80.0, Some(30), 60.0),
            gpu("card2", 5.0, Some(10), 40.0),
        ],
        3,
    ));
    app.settle();
    assert_eq!(
        shown(&app),
        ["80%GPU 160°", "30%VRAM", "5%GPU 240°", "10%VRAM"]
    );

    // All go: nothing left of them.
    latest.set(frame(Vec::new(), 4));
    app.settle();
    assert_eq!(app.query_all(".rinchmon-glance-item").len(), 2);
    assert_eq!(shown(&app), Vec::<String>::new());
}

#[test]
fn gpus_that_could_not_be_listed_show_one_pair_of_dashes() {
    let mut unlisted = frame(Vec::new(), 0);
    unlisted.gpus.why = Some(Unavailable::Unreadable(ErrorKind::PermissionDenied));
    let app = mounted(Signal::new(unlisted));
    assert_eq!(shown(&app), ["\u{2013}%GPU", "\u{2013}%VRAM"]);
}
