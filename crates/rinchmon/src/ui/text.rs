//! Values as the cards write them, each a [`Display`](fmt::Display) that
//! rinch writes straight into a node's text or attribute: a reactive
//! closure returns one of these, never a `String`, so a new sample formats
//! without allocating.

use std::fmt;

/// How full something is, for its colour: `ok`, `warm` above 70 % and `hot`
/// above 90 %, as `data-level` names it.
#[must_use]
pub(super) fn level(share: Option<f64>) -> &'static str {
    match share {
        Some(share) if share > 0.9 => "hot",
        Some(share) if share > 0.7 => "warm",
        _ => "ok",
    }
}

/// A number with `decimals` decimals, or a dash when there is none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Number(pub Option<f64>, pub usize);

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(value) if value.is_finite() => write!(f, "{value:.*}", self.1),
            _ => f.write_str("–"),
        }
    }
}

/// A `width` style of a share from 0 to 1, clamped: a bar's fill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Width(pub Option<f64>);

impl fmt::Display for Width {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let share = self.0.filter(|share| share.is_finite()).unwrap_or(0.0);
        write!(f, "width: {:.2}%", share.clamp(0.0, 1.0) * 100.0)
    }
}

/// A `left` style of a share from 0 to 1: a mark across a bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Left(pub Option<f64>);

impl fmt::Display for Left {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.filter(|share| share.is_finite()) {
            Some(share) => write!(f, "left: {:.2}%", share.clamp(0.0, 1.0) * 100.0),
            None => f.write_str("display: none"),
        }
    }
}

/// A `width` and `background` style: a segment of a stacked bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Segment(pub Option<f64>, pub &'static str);

impl fmt::Display for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}; background: {}", Width(self.0), self.1)
    }
}

/// `part` as a share of `whole`, when there is a whole.
#[must_use]
pub(super) fn share(part: Option<f64>, whole: Option<f64>) -> Option<f64> {
    match (part, whole) {
        (Some(part), Some(whole)) if whole > 0.0 => Some(part / whole),
        _ => None,
    }
}

/// A `title` tooltip saying why something is missing; nothing when it is
/// not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Why(pub Option<rinchmon_probe::Unavailable>);

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(reason) => write!(f, "Not available: {reason}"),
            None => Ok(()),
        }
    }
}

/// Text that is `with` when `yes` holds, else `without`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Either(pub bool, pub &'static str, pub &'static str);

impl fmt::Display for Either {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0 { self.1 } else { self.2 })
    }
}

/// A link speed in megabits a second, after a comma: `, 2.5 Gbit/s`,
/// `, 100 Mbit/s`; nothing when there is none.
pub(super) struct LinkSpeed(pub Option<u32>);

impl fmt::Display for LinkSpeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(megabits) if megabits >= 1000 => {
                let gigabits = f64::from(megabits) / 1000.0;
                if megabits % 1000 == 0 {
                    write!(f, ", {gigabits:.0} Gbit/s")
                } else if megabits % 100 == 0 {
                    write!(f, ", {gigabits:.1} Gbit/s")
                } else {
                    write!(f, ", {gigabits:.2} Gbit/s")
                }
            }
            Some(megabits) => write!(f, ", {megabits} Mbit/s"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Left, LinkSpeed, Number, Segment, Width, level, share};

    #[test]
    fn a_level_turns_warm_then_hot() {
        assert_eq!(level(Some(0.5)), "ok");
        assert_eq!(level(Some(0.71)), "warm");
        assert_eq!(level(Some(0.95)), "hot");
        assert_eq!(level(None), "ok");
    }

    #[test]
    fn values_are_written_or_dashed() {
        assert_eq!(Number(Some(2.46), 1).to_string(), "2.5");
        assert_eq!(Number(None, 1).to_string(), "–");
        assert_eq!(Number(Some(f64::NAN), 0).to_string(), "–");
        assert_eq!(Width(Some(1.5)).to_string(), "width: 100.00%");
        assert_eq!(Width(None).to_string(), "width: 0.00%");
        assert_eq!(Left(None).to_string(), "display: none");
        assert_eq!(
            Segment(Some(0.25), "red").to_string(),
            "width: 25.00%; background: red"
        );
        assert_eq!(share(Some(1.0), Some(0.0)), None);
    }

    #[test]
    fn a_link_speed_is_written_in_the_largest_whole_unit() {
        let speed = |megabits| LinkSpeed(megabits).to_string();
        assert_eq!(speed(Some(100)), ", 100 Mbit/s");
        assert_eq!(speed(Some(1000)), ", 1 Gbit/s");
        assert_eq!(speed(Some(2500)), ", 2.5 Gbit/s");
        assert_eq!(speed(Some(25_000)), ", 25 Gbit/s");
        assert_eq!(speed(Some(1250)), ", 1.25 Gbit/s");
        assert_eq!(speed(None), "");
    }
}
