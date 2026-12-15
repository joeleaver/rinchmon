//! The glance strip's dials: an arc open at the bottom, its figure inside
//! and its name in the opening, and the rings of the pressure dial.

use std::fmt;

use rinch::prelude::*;

use super::text::{Number, Room, level};

/// The dial's centre, in its 64 × 64 box (y runs down).
const CENTRE: (f64, f64) = (32.0, 33.0);
/// The arc's sweep, in degrees: it leaves a gap at the bottom for the name.
const SWEEP: f64 = 220.0;
/// Where the arc starts, in degrees clockwise from the right.
const START: f64 = 160.0;
/// The main arc's radius.
pub(super) const RADIUS: f64 = 25.0;

/// The whole arc of radius `radius`, from the start through the sweep, as a
/// path `d`. A dial's track and its value are both this path: the value is
/// drawn as a dash along it ([`Fill`]), so a new value moves the dash's end
/// and rinch can ease it, where a new `d` would redraw the shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Arc(pub f64);

impl fmt::Display for Arc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = self.0;
        let point = |degrees: f64| {
            let radians = degrees.to_radians();
            (CENTRE.0 + r * radians.cos(), CENTRE.1 + r * radians.sin())
        };
        let (x0, y0) = point(START);
        let (x1, y1) = point(START + SWEEP);
        let large = u8::from(SWEEP > 180.0);
        write!(f, "M{x0:.2} {y0:.2} A{r} {r} 0 {large} 1 {x1:.2} {y1:.2}")
    }
}

/// The length a value arc's `pathLength` gives it, which its dash offset
/// counts in: a share of the arc is that many hundredths of it.
const PATH_LENGTH: &str = "100";

/// The dash offset that hides a value arc entirely: a dash that ends before
/// the path starts. The stylesheet's dash pattern (`100 200`, one dash and a
/// gap twice its length) leaves the rest of the path in the gap.
const HIDDEN: f64 = 101.0;

/// A value arc's style: its colour, `stroke`, and the dash offset that
/// shows `share` of the arc (0 to 1). A share too small to see shows
/// nothing, where a round cap would draw a dot. The stylesheet eases the
/// offset from one sample to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fill(pub Option<f64>, pub &'static str);

impl fmt::Display for Fill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let offset = match self.0.filter(|share| *share > 0.005) {
            Some(share) => 100.0 * (1.0 - share.min(1.0)),
            None => HIDDEN,
        };
        write!(f, "{}; stroke-dashoffset: {offset:.2}", self.1)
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
    Arc(radius).to_string()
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
                    class: "rinchmon-gauge-fill",
                    d: {track(RADIUS)}, pathLength: PATH_LENGTH,
                    fill: "none", stroke-width: "6", stroke-linecap: "round",
                    style: {move || Fill(share.get(), level_stroke(share.get()))},
                }
            }
            div { class: "rinchmon-gauge-figure",
                // Room for two digits, so the unit stays put from 10 to 99
                // and a single digit sits where a second one's last does;
                // only a full 100 is wider.
                span { class: "rinchmon-gauge-value rinchmon-num", style: {Room::of(Number(Some(10.0), 0)).to_string()},
                    {move || Number(value.get(), 0)}
                }
                span { class: "rinchmon-gauge-unit", {unit} }
            }
            span { class: "rinchmon-gauge-label", {move || label.get()} }
            {subdial}
        }
    }
}

/// A temperature, `celsius`, set into a main dial as a figure in a badge;
/// hidden while there is none. `share` is how near the device runs to its
/// sensors' own limits: the badge is `warm` or `hot` from it, as a
/// temperature row is, and has no level (`none`) while no sensor reports a
/// limit.
#[component]
pub(super) fn subdial(celsius: Memo<Option<f64>>, share: Memo<Option<f64>>) -> NodeHandle {
    rsx! {
        div {
            class: "rinchmon-subdial",
            "data-level": {move || if share.get().is_some() { level(share.get()) } else { "none" }},
            style: {move || if celsius.get().is_some() { "" } else { "display: none" }},
            span { class: "rinchmon-subdial-value", {move || Degrees(celsius.get())} }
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
                    class: "rinchmon-gauge-fill",
                    d: {track(radius(0))}, pathLength: PATH_LENGTH,
                    fill: "none", stroke-width: "5.5", stroke-linecap: "round",
                    style: {move || Fill(outer.share.get(), outer.stroke)},
                }
                path {
                    class: "rinchmon-gauge-fill",
                    d: {track(radius(1))}, pathLength: PATH_LENGTH,
                    fill: "none", stroke-width: "5.5", stroke-linecap: "round",
                    style: {move || Fill(middle.share.get(), middle.stroke)},
                }
                path {
                    class: "rinchmon-gauge-fill",
                    d: {track(radius(2))}, pathLength: PATH_LENGTH,
                    fill: "none", stroke-width: "5.5", stroke-linecap: "round",
                    style: {move || Fill(inner.share.get(), inner.stroke)},
                }
            }
            span { class: "rinchmon-gauge-label", {label} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Fill, RADIUS};

    const OK: &str = "stroke: var(--rinchmon-color-gauge-ok)";

    #[test]
    fn the_arc_runs_clockwise_from_the_lower_left() {
        assert_eq!(
            Arc(RADIUS).to_string(),
            "M8.51 41.55 A25 25 0 1 1 55.49 41.55"
        );
    }

    #[test]
    fn a_fill_shows_its_share_of_the_arc() {
        assert_eq!(
            Fill(Some(1.0), OK).to_string(),
            "stroke: var(--rinchmon-color-gauge-ok); stroke-dashoffset: 0.00"
        );
        assert_eq!(
            Fill(Some(0.25), OK).to_string(),
            "stroke: var(--rinchmon-color-gauge-ok); stroke-dashoffset: 75.00"
        );
        assert_eq!(
            Fill(Some(1.5), OK).to_string(),
            "stroke: var(--rinchmon-color-gauge-ok); stroke-dashoffset: 0.00",
            "a share over 1 fills the arc and no more"
        );
        assert_eq!(
            Fill(Some(f64::INFINITY), OK).to_string(),
            "stroke: var(--rinchmon-color-gauge-ok); stroke-dashoffset: 0.00",
            "an endless share fills the arc, as it fills a bar"
        );
    }

    #[test]
    fn an_empty_fill_draws_nothing() {
        for share in [Some(0.0), Some(0.004), Some(-1.0), Some(f64::NAN), None] {
            assert_eq!(
                Fill(share, OK).to_string(),
                "stroke: var(--rinchmon-color-gauge-ok); stroke-dashoffset: 101.00",
                "{share:?}"
            );
        }
    }
}
