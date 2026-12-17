//! The window driven as a running rinchmon is: one sample after another
//! over a machine whose readings move ([`Churn`]), each followed by the
//! frames that show it.
//!
//! A round is [`Paced::step`], then [`Paced::show`], then [`Paced::look`]
//! to check the window kept up. The sampler runs on its own thread, and
//! each round pauses one sampling interval before letting the window catch
//! up, so a round is usually one sample and the frames that show it.
//! Nothing measured depends on that: a round that sees no sample or two is
//! still the steady loop, and the tests count heap bytes, never wall time.
//!
//! [`Paced::show`] then plays the frames a display would draw while the
//! sample's dials and bars ease ([`easing::play`]).

use std::io;
use std::thread;
use std::time::Duration;

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::Settings;
use rinchmon::ui::window;
use rinchmon_probe::Source;
use rinchmon_probe::sampler::Config;

use crate::churn::Churn;
use crate::easing::{self, Tally};
use crate::fixture::DESKTOP;

/// Where the Load card shows its figure, which changes with every sample.
const LOAD_FIGURE: &str = "[data-area=load] .rinchmon-figure";

/// The overview of a moving machine, driven a round at a time.
pub(crate) struct Paced {
    /// The window, for a test to act on between rounds (open a row, move
    /// the pointer).
    pub(crate) app: TestApp,
    churn: Churn,
    pause: Duration,
    figure: String,
    changes: usize,
    eased: Tally,
    /// The folder of the settings and layout files, when a layout was
    /// given: kept for as long as the window reads it.
    _folder: Option<tempfile::TempDir>,
}

impl Paced {
    /// The overview at its opening size, keeping history as `settings`
    /// say and sampling as `config` says, over a moving copy of the desktop
    /// fixture; its cards placed as the layout file `layout` says, or the
    /// default layout's when there is none.
    pub(crate) fn mount(
        settings: Settings,
        config: Config,
        layout: Option<&str>,
    ) -> io::Result<Self> {
        let churn = Churn::new(DESKTOP)?;
        let Some(layout) = layout else {
            return Ok(Self::over(churn, settings, config));
        };
        let folder = tempfile::tempdir()?;
        std::fs::write(folder.path().join("layout.toml"), layout)?;
        Ok(Self::mounted(churn, settings, config, Some(folder)))
    }

    /// The overview at its opening size, keeping history as `settings`
    /// say and sampling as `config` says, over the moving machine `churn`.
    pub(crate) fn over(churn: Churn, settings: Settings, config: Config) -> Self {
        Self::mounted(churn, settings, config, None)
    }

    /// The overview of `churn`, with its settings file in `folder` when
    /// given.
    fn mounted(
        churn: Churn,
        settings: Settings,
        config: Config,
        folder: Option<tempfile::TempDir>,
    ) -> Self {
        let file = folder
            .as_ref()
            .map(|folder| folder.path().join("settings.toml"));
        let source = Source::at(churn.path());
        let app = TestApp::builder(move |scope| {
            window(scope, &source, settings, Some(config), file.clone())
        })
        .window_props(window_props(&settings))
        .theme(ThemeProviderProps::default())
        .mount();
        Self {
            app,
            churn,
            pause: config.interval,
            figure: String::new(),
            changes: 0,
            eased: Tally::default(),
            _folder: folder,
        }
    }

    /// Moves the machine's readings on by a sample.
    pub(crate) fn step(&mut self) -> io::Result<()> {
        self.churn.step()
    }

    /// Waits a sampling interval, lets the window show what came, and plays
    /// the frames of the eases it started.
    pub(crate) fn show(&mut self) {
        thread::sleep(self.pause);
        self.app.settle();
        self.eased.add(easing::play(&mut self.app));
    }

    /// Notes what the Load figure shows now, counting each change, so a test
    /// can tell the window kept up with the samples. Reads text, which
    /// allocates a few bytes: a test that reads the live heap between
    /// rounds reads it before this.
    pub(crate) fn look(&mut self) {
        let figure = self
            .app
            .query(LOAD_FIGURE)
            .map(|node| self.app.text(node))
            .unwrap_or_default();
        if figure != self.figure {
            self.changes += 1;
            self.figure = figure;
        }
    }

    /// How many times [`Paced::look`] saw the Load figure change.
    pub(crate) fn changes(&self) -> usize {
        self.changes
    }

    /// How many rounds caught a dial, and a bar, easing to a new value
    /// ([`easing::play`]).
    pub(crate) fn eased(&self) -> Tally {
        self.eased
    }
}
