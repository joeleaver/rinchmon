//! Values as the cards write them, each a [`Display`](fmt::Display) that
//! rinch writes straight into a node's text or attribute: a reactive
//! closure returns one of these, never a `String`, so a new sample formats
//! without allocating.

use std::fmt;

use crate::graph::Unit;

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

/// Room for a live figure, so it keeps its place as it changes and moves
/// nothing beside it: a `min-width` style, in `ch`, that holds the widest
/// form the figure takes. It goes on an element of class `rinchmon-num`,
/// which aligns the figure in it, so the end it is aligned to stays put.
/// With the window's tabular figures (equal-width digits) only a change in
/// the number of characters could move it, and the room takes that up.
///
/// A `ch` is the width of a digit, so a digit counts one. The other
/// characters a figure is written with count as wide as they are, against
/// a digit, in the widest of the common sans-serif faces (Noto Sans,
/// DejaVu Sans and Liberation Sans, regular and bold), rounded up: see
/// [`ch_width`]. Nothing for an empty form: no style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Room {
    /// Its width, in hundredths of a `ch`.
    hundredths: u32,
}

impl Room {
    /// Room for figures up to `widest`, the widest form they take.
    #[must_use]
    pub(super) fn of(widest: impl fmt::Display) -> Self {
        /// Adds up the width of what is written, without keeping it.
        struct Measure(u32);
        impl fmt::Write for Measure {
            fn write_str(&mut self, text: &str) -> fmt::Result {
                self.0 += text.chars().map(ch_width).sum::<u32>();
                Ok(())
            }
        }
        let mut measure = Measure(0);
        // A `Measure` takes everything written to it; only a `Display` that
        // fails could stop it, and then the room is as far as it got.
        let _ = fmt::write(&mut measure, format_args!("{widest}"));
        Self {
            hundredths: measure.0,
        }
    }

    /// Room for any value written in `unit`; none for a plain number,
    /// which has no widest form.
    #[must_use]
    pub(super) fn unit(unit: Unit) -> Self {
        unit.widest()
            .map_or(Self { hundredths: 0 }, |widest| Self::of(unit.show(widest)))
    }
}

/// How wide `c` is, in hundredths of a digit, as [`Room`] counts it. The
/// widest of Noto Sans, DejaVu Sans and Liberation Sans, regular and bold,
/// rounded up: a point, a comma, a space, `i` and `l` are at most 0.55 of
/// a digit; `/` and `°` 0.8; `%`, `M`, `W` and `m`, the widest, 1.75; any
/// other letter 1.4.
fn ch_width(c: char) -> u32 {
    match c {
        '0'..='9' => 100,
        '.' | ',' | ' ' | 'i' | 'l' => 55,
        '/' | '°' => 80,
        '%' | 'M' | 'W' | 'm' => 175,
        _ => 140,
    }
}

impl fmt::Display for Room {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.hundredths {
            0 => Ok(()),
            n => write!(f, "min-width: {}.{:02}ch", n / 100, n % 100),
        }
    }
}

/// How much of something is used, of its size: `15.1 GiB of 15.2 GiB`,
/// or a dash.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct UsedOf(pub Option<(f64, f64)>);

impl UsedOf {
    /// Room for any use of `size`: the widest size written in bytes, of it.
    #[must_use]
    pub(super) fn room(size: Option<f64>) -> Room {
        match (size, Unit::Bytes.widest()) {
            (Some(size), Some(widest)) => Room::of(Self(Some((widest, size)))),
            _ => Room { hundredths: 0 },
        }
    }
}

impl fmt::Display for UsedOf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some((used, size)) => write!(
                f,
                "{} of {}",
                Unit::Bytes.show(used),
                Unit::Bytes.show(size)
            ),
            None => f.write_str("–"),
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
    use super::{Left, LinkSpeed, Number, Room, Segment, UsedOf, Width, level, share};
    use crate::graph::Unit;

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

    #[test]
    fn a_room_holds_the_widest_form_in_ch() {
        let room = |widest: &str| Room::of(widest).to_string();
        assert_eq!(room("32.0"), "min-width: 3.55ch");
        assert_eq!(room("100"), "min-width: 3.00ch");
        assert_eq!(room("100.0%"), "min-width: 6.30ch");
        assert_eq!(room(""), "");
        assert_eq!(
            Room::unit(Unit::BytesPerSecond).to_string(),
            "min-width: 12.00ch"
        );
        assert_eq!(Room::unit(Unit::Plain).to_string(), "");
        assert_eq!(UsedOf::room(None).to_string(), "");
        assert_eq!(
            UsedOf::room(Some(8.0 * 1024.0 * 1024.0 * 1024.0)),
            Room::of("1023.9 MiB of 8.0 GiB")
        );
    }
}
