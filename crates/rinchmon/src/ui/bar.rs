//! The top bar: the host's name and how long it has been up, and the
//! Settings button.

use std::fmt;
use std::time::Duration;

use rinch::prelude::*;
use rinchmon_probe::Unavailable;

use super::text::Why;
use crate::app::TITLE;
use crate::frame::HostNow;

/// What the bar shows of the host, kept apart from the frame so the bar
/// changes only when they do: the name hardly ever, the uptime once a
/// minute. Every run of the overview writes them; the bar outlives runs.
#[derive(Debug, Clone, Copy)]
pub(super) struct Host {
    /// The host's name (empty when none is set), or why it is not known.
    name: Signal<Result<String, Option<Unavailable>>>,
    /// Whole minutes since boot, or why they are not known.
    minutes: Signal<Result<u64, Option<Unavailable>>>,
}

impl Host {
    /// Nothing known yet.
    pub(super) fn new() -> Self {
        Self {
            name: Signal::new(Err(None)),
            minutes: Signal::new(Err(None)),
        }
    }

    /// Brings the bar up to `host`, writing only what changed. Its reads
    /// are untracked: the effect that calls this follows the samples, not
    /// what the bar shows.
    pub(super) fn show(self, host: &HostNow) {
        untracked(|| self.update(host));
    }

    /// [`show`](Self::show)'s work, inside its untracked scope.
    fn update(self, host: &HostNow) {
        let unchanged = self.name.with(|name| match (name, host.name_why) {
            (Ok(name), None) => *name == host.name,
            (Err(why), Some(now)) => *why == Some(now),
            _ => false,
        });
        if !unchanged {
            self.name.set(match host.name_why {
                None => Ok(host.name.clone()),
                Some(why) => Err(Some(why)),
            });
        }
        let minutes = host.uptime.map(minutes);
        if self.minutes.with(|now| *now != minutes) {
            self.minutes.set(minutes);
        }
    }
}

/// Time since boot as the bar writes it: `up 5 min`, `up 10 h 40 min`,
/// `up 3 d 4 h`; nothing when it is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Uptime(pub Option<u64>);

impl fmt::Display for Uptime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(minutes) = self.0 else {
            return Ok(());
        };
        let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
        match (days, hours) {
            (0, 0) => write!(f, "up {minutes} min"),
            (0, _) => write!(f, "up {hours} h {minutes} min"),
            _ => write!(f, "up {days} d {hours} h"),
        }
    }
}

/// How long `uptime` is, in whole minutes, as [`Uptime`] takes it.
#[must_use]
pub(super) fn minutes(uptime: Duration) -> u64 {
    uptime.as_secs() / 60
}

/// The bar, whose gear opens the Settings dialog through `open`.
#[component]
pub(super) fn bar(open: Signal<bool>, host: Host) -> NodeHandle {
    let name = host.name;
    let minutes = host.minutes;
    rsx! {
        header { class: "rinchmon-bar",
            div { class: "rinchmon-host",
                span {
                    class: "rinchmon-hostname",
                    title: {move || Why(name.with(|name| name.as_ref().err().copied().flatten()))},
                    {move || name.with(|name| match name {
                        Ok(name) if !name.is_empty() => name.clone(),
                        _ => TITLE.to_owned(),
                    })}
                }
                span {
                    class: "rinchmon-uptime",
                    title: {move || Why(minutes.get().err().flatten())},
                    {move || Uptime(minutes.get().ok())}
                }
            }
            button {
                class: "rinchmon-icon-button",
                "aria-label": "Settings",
                title: "Settings",
                onclick: move || open.set(true),
                svg {
                    class: "rinchmon-icon", viewBox: "0 0 24 24", "aria-hidden": "true",
                    circle {
                        cx: "12", cy: "12", r: "3", fill: "none",
                        stroke: "currentColor", stroke-width: "1.5",
                    }
                    path {
                        d: "M12 2.5v2.6M12 18.9v2.6M2.5 12h2.6M18.9 12h2.6M5.3 5.3l1.8 1.8M16.9 16.9l1.8 1.8M5.3 18.7l1.8-1.8M16.9 7.1l1.8-1.8",
                        fill: "none", stroke: "currentColor", stroke-width: "1.5", stroke-linecap: "round",
                    }
                    circle {
                        cx: "12", cy: "12", r: "6.6", fill: "none",
                        stroke: "currentColor", stroke-width: "1.5",
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Uptime, minutes};

    #[test]
    fn uptime_is_written_in_its_two_largest_units() {
        assert_eq!(Uptime(Some(5)).to_string(), "up 5 min");
        assert_eq!(Uptime(Some(10 * 60 + 40)).to_string(), "up 10 h 40 min");
        assert_eq!(Uptime(Some(60)).to_string(), "up 1 h 0 min");
        assert_eq!(
            Uptime(Some(3 * 1440 + 4 * 60 + 59)).to_string(),
            "up 3 d 4 h"
        );
        assert_eq!(Uptime(None).to_string(), "");
        assert_eq!(minutes(Duration::from_secs(119)), 1);
    }
}
