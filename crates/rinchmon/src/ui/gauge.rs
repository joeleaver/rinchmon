//! The glance strip's dials: an arc open at the bottom, its figure inside
//! and its name in the opening, and the rings of the pressure dial.

use std::fmt;

use rinch::prelude::*;

use super::text::{Number, level};

/// The dial's centre, in its 64 × 64 box (y runs down).
const CENTRE: (f64, f64) = (32.0, 33.0);
/// The arc's sweep, in degrees: it leaves a gap at the bottom for the name.
const SWEEP: f64 = 220.0;
/// Where the arc starts, in degrees clockwise from the right.
const START: f64 = 160.0;
/// The main arc's radius.
pub(super) const RADIUS: f64 = 25.0;

/// An arc from the start through `share` of the sweep, of radius `radius`,
/// as a path `d`; nothing for a share too small to see.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Arc {
    /// How much of the sweep it covers, 0 to 1.
    pub share: Option<f64>,
    /// Its radius.
    pub radius: f64,
}

impl fmt::Display for Arc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(share) = self.share.filter(|share| *share > 0.005) else {
            return Ok(());
        };
        let share = share.min(1.0);
        let point = |degrees: f64| {
            let radians = degrees.to_radians();
            (
                CENTRE.0 + self.radius * radians.cos(),
                CENTRE.1 + self.radius * radians.sin(),
            )
        };
        let (x0, y0) = point(START);
        let (x1, y1) = point(START + SWEEP * share);
        let large = u8::from(SWEEP * share > 180.0);
        let r = self.radius;
        write!(f, "M{x0:.2} {y0:.2} A{r} {r} 0 {large} 1 {x1:.2} {y1:.2}")
    }
}

/// The stroke style of a dial's value arc at `share` full.
fn level_stroke(share: Option<f64>) -> &'static str {
    match level(share) {
        "hot" => "stroke: var(--rinchmon-color-gauge-hot)",
        "warm" => "stroke: var(--rinchmon-color-gauge-warm)",
        _ => "stroke: var(--rinchmon-color-gauge-ok)",
    }
}

/// A full track's path.
fn track(radius: f64) -> String {
    Arc {
        share: Some(1.0),
        radius,
    }
    .to_string()
}

/// The track's style.
const TRACK: &str = "stroke: var(--rinchmon-color-gauge-track)";

/// A main dial named `label`, showing `value` (0 to 100, against 100) with
/// `unit` after its figure, and `subdial` set into its lower right.
#[component]
pub(super) fn dial(
    label: Memo<&'static str>,
    value: Memo<Option<f64>>,
    unit: &'static str,
    subdial: Option<NodeHandle>,
) -> NodeHandle {
    let share = Memo::new(move || value.get().map(|value| value / 100.0));
    rsx! {
        div {
            class: "rinchmon-gauge", "data-size": "main",
            "data-level": {move || level(share.get())},
            svg {
                class: "rinchmon-gauge-arc", viewBox: "0 4 64 52",
                path {
                    d: {track(RADIUS)}, fill: "none", stroke-width: "6", stroke-linecap: "round",
                    style: TRACK,
                }
                path {
                    d: {move || Arc { share: share.get(), radius: RADIUS }},
                    fill: "none", stroke-width: "6", stroke-linecap: "round",
                    style: {move || level_stroke(share.get())},
                }
            }
            div { class: "rinchmon-gauge-figure",
                span { class: "rinchmon-gauge-value", {move || Number(value.get(), 0)} }
                span { class: "rinchmon-gauge-unit", {unit} }
            }
            span { class: "rinchmon-gauge-label", {move || label.get()} }
            {subdial}
        }
    }
}

/// A small dial of a temperature, `celsius` against 100 °C, to set into a
/// main dial.
#[component]
pub(super) fn subdial(celsius: Memo<Option<f64>>) -> NodeHandle {
    let share = Memo::new(move || celsius.get().map(|value| value / 100.0));
    rsx! {
        div { class: "rinchmon-subdial",
            div {
                class: "rinchmon-gauge", "data-size": "mini",
                "data-level": {move || level(share.get())},
                svg {
                    class: "rinchmon-gauge-arc", viewBox: "0 4 64 52",
                    path {
                        d: {track(RADIUS)}, fill: "none", stroke-width: "7", stroke-linecap: "round",
                        style: TRACK,
                    }
                    path {
                        d: {move || Arc { share: share.get(), radius: RADIUS }},
                        fill: "none", stroke-width: "7", stroke-linecap: "round",
                        style: {move || level_stroke(share.get())},
                    }
                }
                div { class: "rinchmon-gauge-figure",
                    span { class: "rinchmon-gauge-value", {move || Degrees(celsius.get())} }
                }
            }
        }
    }
}

/// A temperature as a subdial writes it: `68°`.
struct Degrees(Option<f64>);

impl fmt::Display for Degrees {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(celsius) if celsius.is_finite() => write!(f, "{celsius:.0}°"),
            _ => f.write_str("–"),
        }
    }
}

/// One ring of the pressure dial: its share, and its colour as a stroke
/// style.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ring {
    /// How full it is, 0 to 1.
    pub share: Memo<Option<f64>>,
    /// Its stroke style.
    pub stroke: &'static str,
}

/// Concentric rings, outermost first, open at the bottom like the dials so
/// `label` sits in the gap.
#[component]
pub(super) fn rings(label: &'static str, rings: [Ring; 3]) -> NodeHandle {
    let [outer, middle, inner] = rings;
    let radius = |at: u8| RADIUS - f64::from(at) * 7.5;
    rsx! {
        div { class: "rinchmon-gauge", "data-size": "main", "data-level": "ok",
            svg {
                class: "rinchmon-gauge-arc", viewBox: "0 4 64 52",
                path { d: {track(radius(0))}, fill: "none", stroke-width: "5.5", stroke-linecap: "round", style: TRACK }
                path { d: {track(radius(1))}, fill: "none", stroke-width: "5.5", stroke-linecap: "round", style: TRACK }
                path { d: {track(radius(2))}, fill: "none", stroke-width: "5.5", stroke-linecap: "round", style: TRACK }
                path {
                    d: {move || Arc { share: outer.share.get(), radius: radius(0) }},
                    fill: "none", stroke-width: "5.5", stroke-linecap: "round", style: {outer.stroke},
                }
                path {
                    d: {move || Arc { share: middle.share.get(), radius: radius(1) }},
                    fill: "none", stroke-width: "5.5", stroke-linecap: "round", style: {middle.stroke},
                }
                path {
                    d: {move || Arc { share: inner.share.get(), radius: radius(2) }},
                    fill: "none", stroke-width: "5.5", stroke-linecap: "round", style: {inner.stroke},
                }
            }
            span { class: "rinchmon-gauge-label", {label} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, RADIUS};

    #[test]
    fn an_arc_runs_clockwise_from_the_lower_left() {
        let full = Arc {
            share: Some(1.0),
            radius: RADIUS,
        }
        .to_string();
        assert_eq!(full, "M8.51 41.55 A25 25 0 1 1 55.49 41.55");
        let half = Arc {
            share: Some(0.5),
            radius: RADIUS,
        }
        .to_string();
        assert_eq!(half, "M8.51 41.55 A25 25 0 0 1 32.00 8.00");
    }

    #[test]
    fn an_empty_arc_draws_nothing() {
        assert_eq!(
            Arc {
                share: Some(0.0),
                radius: RADIUS
            }
            .to_string(),
            ""
        );
        assert_eq!(
            Arc {
                share: None,
                radius: RADIUS
            }
            .to_string(),
            ""
        );
    }
}
