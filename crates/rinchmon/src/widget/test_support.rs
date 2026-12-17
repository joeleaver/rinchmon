//! Readings and rings sampled from the probe's fixture machines, for the
//! widgets' tests.

use std::path::Path;
use std::time::{Duration, Instant};

use rinchmon_probe::Source;
use rinchmon_probe::sampler::Collectors;

use super::{Bound, Widget, widget};
use crate::custom::{Rings, Wanted};
use crate::frame::Frame;

/// The probe's fixture `name`.
pub(super) fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../rinchmon-probe/tests/fixtures")
            .join(name),
    )
}

/// The widget the inline table `text` defines.
pub(super) fn read(text: &str) -> Widget {
    let document: toml_edit::DocumentMut = format!("w = {text}").parse().unwrap();
    widget(document["w"].as_inline_table().unwrap())
}

/// A machine sampled once a second, with the rings of what its widgets
/// want.
pub(super) struct Sampled {
    collectors: Collectors,
    /// The latest sample.
    pub(super) frame: Frame,
    /// The histories of the sensors that keep one.
    pub(super) rings: Rings,
    start: Instant,
    seconds: u64,
}

impl Sampled {
    /// `source` sampled twice, after `widgets` were declared, and what
    /// reads each of them.
    pub(super) fn new(source: &Source, widgets: &[&Widget]) -> (Self, Vec<Bound>) {
        let mut wanted = Wanted::new();
        let declared: Vec<_> = widgets
            .iter()
            .map(|widget| widget.declare(&mut wanted))
            .collect();
        let mut sampled = Self {
            collectors: Collectors::new(source),
            frame: Frame::default(),
            rings: Rings::new(8),
            start: Instant::now(),
            seconds: 0,
        };
        sampled.step();
        sampled.frame.custom.want(&wanted, 1);
        sampled.step();
        let bound = declared
            .into_iter()
            .map(|declared| declared.bound(1))
            .collect();
        (sampled, bound)
    }

    /// Takes the next sample, a second after the last.
    pub(super) fn step(&mut self) {
        self.seconds += 1;
        let at = self.start + Duration::from_secs(self.seconds);
        self.frame.fill(&self.collectors.take(at, false));
        self.rings.record(&self.frame.custom);
    }
}
