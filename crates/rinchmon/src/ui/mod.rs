//! The window: a top bar, the overview's grid of cards, and the Settings
//! dialog.
//!
//! The probe's sampler runs on its own thread. Its callback fills one
//! [`Frame`] in place and records it in the histories ([`Store`]), both
//! kept in a [`Handoff`] the two threads share, and rings the window unless
//! a ring is already waiting. On a ring the window copies the newest frame
//! (`latest`) into its own, and brings its copy of the histories up to
//! date ([`Store::catch_up`]), into buffers they already have: a steady
//! sample allocates nothing on the window's side, a stalled window loses
//! no sample from the histories, and never more than one ring waits for
//! it. Only the samples taken since the last ring are copied, so a ring
//! costs the same however much history is kept. The cards read `latest`
//! and the store.
//!
//! Changing how often to sample or how much history to keep starts the
//! overview afresh, with a new sampler and histories of the new size.

mod act;
mod apptree;
mod bar;
mod cards;
mod custom;
mod detail;
mod dialog;
mod gauge;
mod glance;
mod gpu_vram;
mod gpus;
mod grid;
mod load;
mod memory;
#[cfg(test)]
mod motion_tests;
mod mounts;
mod temps;
mod text;
mod zoom;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rinch::prelude::*;
use rinch::reactive::{Effect, on_cleanup};
use rinchmon_probe::Source;
use rinchmon_probe::sampler::{Collectors, Config, ProcessPlan, Sampler, SharedDemand};

use crate::STYLESHEET;
use crate::frame::Frame;
use crate::layout::{self, LayoutFile};
use crate::mailbox::{Handoff, Reader};
use crate::process_graphs;
use crate::settings::{Interval, Keep, Scheme, Settings};
use crate::store::Store;

pub use zoom::{SMALLEST, fitting_zoom, next_zoom, opening_size};

/// The source the overview samples, shared by every run of it. Two are the
/// same when they are the same value, not when they read the same files.
#[derive(Debug, Clone)]
pub struct Shared(pub Rc<Source>);

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self(Rc::new(Source::live()))
    }
}

/// The layout the overview shows, shared by every run of it: one is the
/// same as another only when it is the very same.
#[derive(Debug, Clone)]
pub struct Arranged(pub Rc<LayoutFile>);

impl PartialEq for Arranged {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Default for Arranged {
    fn default() -> Self {
        Self(Rc::new(LayoutFile::new(layout::Layout::standard())))
    }
}

/// One run of the overview: what it samples, how often, and how many
/// samples its histories keep.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Run {
    /// Tells runs apart, so a new one replaces the old.
    pub id: u64,
    /// What to sample.
    pub source: Shared,
    /// How often.
    pub sampling: Config,
    /// How many samples each history keeps.
    pub capacity: usize,
    /// Where the cards are.
    pub layout: Arranged,
}

/// What every card reads: the latest frame and the histories.
#[derive(Debug, Clone, Copy)]
pub struct Data {
    /// The latest sample's values.
    pub latest: Signal<Frame>,
    /// The histories.
    pub store: Signal<Store>,
    /// The time between samples, in seconds.
    pub interval: f64,
}

/// The settings as the window holds them, and where it keeps them.
#[derive(Debug, Clone, Copy)]
pub struct Choices {
    /// The settings now.
    pub settings: Signal<Settings>,
    /// The file they are kept in; `None` to keep them nowhere (the tests).
    file: Signal<Option<PathBuf>>,
    /// Why they could not be kept, after the last change.
    pub failure: Signal<Option<String>>,
}

impl Choices {
    /// Changes the settings as `change` says, and keeps them.
    pub fn change(self, change: impl FnOnce(&mut Settings)) {
        self.settings.update(change);
        let settings = self.settings.get();
        let failure = self.file.with(|file| {
            file.as_deref()
                .and_then(|file| settings.write(file).err())
                .map(|error| error.to_string())
        });
        self.failure.set(failure);
    }
}

/// The window, sampling `source` as `initial` says, or as `sampling` says
/// when it is given (the tests sample faster than any setting). Settings
/// the user changes are kept in `file`, when there is one.
#[component]
pub fn window(
    source: &Source,
    initial: Settings,
    sampling: Option<Config>,
    file: Option<PathBuf>,
) -> NodeHandle {
    // The layout is beside the settings, read once: nothing changes it
    // while the window is open.
    let (layout, notice) = file.as_deref().map_or_else(
        || layout::Read::Missing.shown(),
        |settings| LayoutFile::read(&layout::file::beside_settings(settings)).shown(),
    );
    let layout = Arranged(Rc::new(layout));
    let notice = notice.map(|notice| rsx! { div { class: "rinchmon-layout-notice", {notice} } });
    let choices = Choices {
        settings: Signal::new(initial),
        file: Signal::new(file),
        failure: Signal::new(None),
    };
    let settings = choices.settings;
    let source = Shared(Rc::new(source.clone()));
    // A new sampling interval or history length starts a new run; a new
    // colour scheme or zoom leaves the run as it is.
    let runs = Memo::new(move || {
        let now = settings.get();
        vec![Run {
            id: run_id(now),
            source: source.clone(),
            sampling: sampling.unwrap_or(Config {
                interval: now.interval.duration(),
                ..Config::default()
            }),
            capacity: now.capacity(),
            layout: layout.clone(),
        }]
    });
    let dialog_open = Signal::new(false);
    // The bar's host facts outlive any one run: each run writes them.
    let host = create_context(bar::Host::new());
    // The app trees' Simple / Advanced switches are remembered settings.
    create_context(choices);
    // The stylesheet's tokens follow `data-scheme`; rinch's own components
    // follow its theme.
    Effect::new(move || {
        let dark = settings.get().scheme == Scheme::Dark;
        update_theme(&theme(dark));
    });
    zoom::keys(choices);
    zoom::fit_screen(choices);

    rsx! {
        div {
            class: "rinchmon",
            "data-scheme": {move || settings.get().scheme.key()},
            style { {STYLESHEET} }
            {bar::bar(__scope, dialog_open, host)}
            {notice}
            for run in runs.get() {
                div { key: run.id, class: "rinchmon-run", Overview { run: run.clone() } }
            }
            if dialog_open.get() {
                {dialog::settings(__scope, choices, dialog_open)}
            }
        }
    }
}

/// Tells runs of different settings apart.
fn run_id(settings: Settings) -> u64 {
    let interval = Interval::ALL
        .iter()
        .position(|&choice| choice == settings.interval);
    let keep = Keep::ALL.iter().position(|&choice| choice == settings.keep);
    (interval.unwrap_or(0) * Keep::ALL.len() + keep.unwrap_or(0)) as u64
}

/// rinch's theme in the dark or light scheme.
#[must_use]
pub fn theme(dark: bool) -> ThemeProviderProps {
    ThemeProviderProps {
        dark_mode: dark,
        font_family: Some("\"Noto Sans\", sans-serif".to_owned()),
        ..ThemeProviderProps::default()
    }
}

/// The overview's grid of cards, fed by a sampler that starts with it and
/// stops when it goes.
#[component]
pub fn Overview(
    #[doc = "What to sample, how often, and how much to keep."] run: Run,
) -> NodeHandle {
    let latest = Signal::new(Frame::default());
    let store = Signal::new(Store::new(run.capacity));
    let tick: Signal<u64> = Signal::new(0);
    // Ten minutes of samples: an app's memory change is taken over them.
    let ten_minutes = ten_minutes(run.sampling.interval);
    let handoff = Arc::new(Handoff::new(run.capacity, ten_minutes));
    let posting = Arc::clone(&handoff);
    // What the app trees ask the sampler to read beyond its plan.
    let demand = create_context(SharedDemand::default());
    // What the custom cards' widgets ask to be copied out of each sample.
    create_context(handoff.wanted());
    // The process whose detail is open, which the trees' rows open.
    let open = create_context(detail::Open::new());
    open.ask(demand.clone());
    let plan = ProcessPlan {
        history: ten_minutes,
        process_history: process_graphs::shape(run.capacity),
        ..ProcessPlan::default()
    };
    let source = &run.source.0;
    // What the detail dialog reads its process from.
    let detail_source = Source::clone(source);
    // What the trees' rows act on their processes with.
    let acting = create_context(act::Acting::new(source));
    let collectors = Collectors::new(source).with_processes(source, plan, demand);
    let started = Sampler::start_with(collectors, run.sampling, move |sample| {
        posting.post(sample, SystemTime::now(), |posted| tick.send(posted));
    });
    let failure: Option<NodeHandle> = match started {
        Ok(sampler) => {
            // Stopped, and its thread joined, when this run goes.
            let _owned = on_cleanup(move || drop(sampler));
            None
        }
        Err(error) => {
            let message = format!("Sampling could not start: {error}");
            Some(rsx! { div { class: "rinchmon-failure", {message} } })
        }
    };
    // A ring the window answers late still finds the newest sample, and
    // every sample in the histories.
    let mut reader = Reader::default();
    let host = use_context::<bar::Host>();
    Effect::new(move || {
        if tick.get() == 0 {
            return;
        }
        // The one place a sample is written: every card reads it through
        // memos, and the two writes flush once, together, after the
        // mailbox is let go, so the sampler never waits on the flush.
        batch(|| {
            let Some(mailbox) = reader.take(&handoff) else {
                return;
            };
            latest.update(|latest| latest.clone_from(mailbox.frame()));
            host.show(&mailbox.frame().host);
            store.update(|store| store.catch_up(mailbox.store()));
        });
    });
    // The GPU row is left out only when there is known to be no GPU.
    let gpus = Memo::new(move || latest.with(Frame::has_gpu));
    let data = Data {
        latest,
        store,
        interval: duration_secs(run.sampling.interval),
    };

    rsx! {
        main {
            class: "rinchmon-overview",
            {failure}
            {grid::grid(__scope, data, &run.layout.0, gpus)}
            if open.is_open() {
                {detail::dialog(__scope, data, open, &detail_source)}
            }
            if acting.request.with(Option::is_some) {
                {act::dialog(__scope, acting)}
            }
            {act::notice(__scope, acting)}
        }
    }
}

/// A duration in seconds.
/// How many samples `interval` apart make ten minutes.
fn ten_minutes(interval: Duration) -> usize {
    let samples = Duration::from_secs(600).as_millis() / interval.as_millis().max(1);
    usize::try_from(samples).unwrap_or(usize::MAX).max(1)
}

fn duration_secs(duration: Duration) -> f64 {
    duration.as_secs_f64()
}
