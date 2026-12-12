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
//! sample's bars and dials ease ([`DISPLAY_HZ`], over [`EASE_WINDOW`]), on
//! the test harness's clock, which moves only when told to. Without them
//! no transition ever ran here, and the budgets measured a window that
//! never eased.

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
use crate::fixture::DESKTOP;

/// The display rate whose frames an ease is drawn at: a high-refresh
/// desktop display, the costly case the budgets must hold on. rinch draws
/// a frame only when an animated value's painted output changes, so this
/// is the most an ease can draw, never a count it is held to.
const DISPLAY_HZ: u32 = 144;

/// How long after a sample to keep drawing frames: longer than the
/// stylesheet's longest transition (250 ms), so every ease ends inside it.
const EASE_WINDOW: Duration = Duration::from_millis(400);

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
}

impl Paced {
    /// The overview at its opening size, keeping history as `settings`
    /// say and sampling as `config` says, over a moving copy of the desktop
    /// fixture.
    pub(crate) fn mount(settings: Settings, config: Config) -> io::Result<Self> {
        Ok(Self::over(Churn::new(DESKTOP)?, settings, config))
    }

    /// The overview at its opening size, keeping history as `settings`
    /// say and sampling as `config` says, over the moving machine `churn`.
    pub(crate) fn over(churn: Churn, settings: Settings, config: Config) -> Self {
        let source = Source::at(churn.path());
        let app =
            TestApp::builder(move |scope| window(scope, &source, settings, Some(config), None))
                .window_props(window_props(&settings))
                .theme(ThemeProviderProps::default())
                .mount();
        Self {
            app,
            churn,
            pause: config.interval,
            figure: String::new(),
            changes: 0,
        }
    }

    /// Moves the machine's readings on by a sample.
    pub(crate) fn step(&mut self) -> io::Result<()> {
        self.churn.step()
    }

    /// Waits a sampling interval, lets the window show what came, and plays
    /// the frames of the eases it started, one display frame at a time on
    /// the harness's clock: each step is a turn of the loop, which draws a
    /// frame when an ease moved something visible.
    pub(crate) fn show(&mut self) {
        thread::sleep(self.pause);
        self.app.settle();
        let frame = Duration::from_secs(1) / DISPLAY_HZ;
        let mut played = Duration::ZERO;
        while played < EASE_WINDOW {
            self.app.advance_time(frame);
            played += frame;
        }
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
}
