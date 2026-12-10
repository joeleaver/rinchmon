//! A graph fed by the frames as they arrive.

use rinch::prelude::*;
use rinch::reactive::Effect;
use rinchmon_probe::Unavailable;

use super::feed::{Feed, Pick};
use super::frame::Frame;
use crate::graph::{Graph, GraphSpec, Reasons, Samples};

/// Appends what `pick` gives to `samples`: its values, or a gap when it is
/// missing or does not have one value per series. A skip appends nothing.
pub fn record(samples: &mut Samples, pick: Pick<'_>) {
    match pick {
        Pick::Skip => {}
        Pick::Row(row) => {
            if samples.push(&row.values).is_err() {
                samples.push_gap();
            }
        }
        Pick::Missing(_) => samples.push_gap(),
    }
}

/// Why each of `width` series is missing after `pick`; `None` for a skip,
/// which leaves the reasons as they were.
#[must_use]
pub fn reasons(pick: Pick<'_>, width: usize) -> Option<Reasons> {
    match pick {
        Pick::Skip => None,
        Pick::Row(row) if row.reasons.len() == width => Some(row.reasons.clone()),
        Pick::Row(_) => Some(vec![None; width]),
        Pick::Missing(reason) => Some(vec![reason; width]),
    }
}

/// Whether `now` already says what [`reasons`] would for `pick`, checked
/// without making the new reasons.
#[must_use]
pub fn reasons_hold(now: &[Option<Unavailable>], pick: Pick<'_>, width: usize) -> bool {
    match pick {
        Pick::Skip => true,
        Pick::Row(row) if row.reasons.len() == width => now == row.reasons.as_slice(),
        Pick::Row(_) => now.len() == width && now.iter().all(Option::is_none),
        Pick::Missing(reason) => now.len() == width && now.iter().all(|now| *now == reason),
    }
}

/// A graph drawn as `spec` says, of the last `capacity` rows `feed` picks
/// from the frames `frame` receives.
///
/// Its samples and reasons belong to it, so it is made and dropped with the
/// disk, interface, GPU or chip it shows.
#[component]
pub fn Live(
    #[doc = "What the graph shows and how."] spec: GraphSpec,
    #[doc = "Which row of each frame it draws."] feed: Feed,
    #[doc = "The latest frame, `None` before the first."] frame: Signal<Option<Frame>>,
    #[doc = "How many samples it keeps."] capacity: usize,
) -> NodeHandle {
    let width = spec.series.len();
    let samples = Signal::new(Samples::new(width, capacity));
    let unavailable = Signal::new(vec![None; width]);
    Effect::new(move || {
        frame.with(|frame| {
            let Some(frame) = frame else {
                return;
            };
            let pick = feed.pick(frame);
            samples.update(|samples| record(samples, pick));
            let holds = untracked(|| unavailable.with(|now| reasons_hold(now, pick, width)));
            if !holds && let Some(reasons) = reasons(pick, width) {
                unavailable.set(reasons);
            }
        });
    });
    rsx! {
        Graph { spec: spec.clone(), samples: samples, unavailable: unavailable }
    }
}
