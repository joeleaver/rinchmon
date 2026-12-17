//! A graph's vertical scale and the units its values are written in.

use std::fmt;

/// What the top of a graph stands for.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Scale {
    /// A fixed maximum, such as 100 for a percentage.
    Fixed(f64),
    /// The visible samples' peak, rounded up to a round number.
    #[default]
    Auto,
    /// The visible samples' peak itself, for stacked series that always add
    /// up to a whole known only at run time, such as memory's bands adding
    /// up to the RAM there is.
    Peak,
}

impl Scale {
    /// The value at the top of the graph, given the visible samples' `peak`
    /// in `unit`.
    ///
    /// Always positive and finite, so a value can be divided by it.
    #[must_use]
    pub fn top(self, peak: f64, unit: Unit) -> f64 {
        match self {
            Self::Fixed(max) if max.is_finite() && max > 0.0 => max,
            Self::Auto => unit.nice_ceiling(peak),
            Self::Peak if peak.is_finite() && peak > 0.0 => peak,
            Self::Fixed(_) | Self::Peak => 1.0,
        }
    }
}

/// The smallest of 1, 2, 2.5 and 5 times a power of ten that is at least
/// `value`; 1 for a value that is not positive and finite.
///
/// An automatic scale tops out at one of these, so its gridlines fall on
/// round numbers and it does not change with every small rise in the peak.
#[must_use]
pub fn nice_ceiling(value: f64) -> f64 {
    if !(value.is_finite() && value > 0.0) {
        return 1.0;
    }
    let magnitude = 10_f64.powf(value.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|step| step * magnitude)
        // Above 10 × magnitude only through rounding in `log10`.
        .find(|&candidate| candidate >= value)
        .unwrap_or(10.0 * magnitude)
}

/// How a graph's values are written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Unit {
    /// A plain number.
    #[default]
    Plain,
    /// A percentage, 0 to 100.
    Percent,
    /// A size in bytes, written in binary units (KiB, MiB, …).
    Bytes,
    /// A rate in bytes per second, written in binary units.
    BytesPerSecond,
    /// A temperature in degrees Celsius.
    Celsius,
    /// Power in watts.
    Watts,
    /// A count a second: operations, packets.
    PerSecond,
    /// A frequency in hertz, written in MHz or GHz.
    Hertz,
    /// A link speed in megabits a second, written in Mbit/s or Gbit/s.
    Megabits,
}

impl Unit {
    /// The round number an automatic scale tops out at for `value`:
    /// [`nice_ceiling`] in the unit the value is written in, so a byte scale
    /// tops out at 5 MiB rather than at 5,000,000 bytes (4.8 MiB).
    #[must_use]
    pub fn nice_ceiling(self, value: f64) -> f64 {
        match self {
            Self::Plain
            | Self::Percent
            | Self::Celsius
            | Self::Watts
            | Self::PerSecond
            | Self::Hertz
            | Self::Megabits => nice_ceiling(value),
            Self::Bytes | Self::BytesPerSecond => binary_nice_ceiling(value),
        }
    }

    /// A value whose written form is as wide as any in this unit, for the
    /// room a live figure keeps: `100.0%`, `1023.9 MiB`, `1023.9 MiB/s`,
    /// `100 °C`, `999.9 W`. A value past these (above 100 %, or a
    /// thousand watts) is written wider. `None` for a plain number, which
    /// has no widest form.
    #[must_use]
    pub fn widest(self) -> Option<f64> {
        match self {
            Self::Plain | Self::PerSecond | Self::Hertz | Self::Megabits => None,
            Self::Percent | Self::Celsius => Some(100.0),
            Self::Bytes | Self::BytesPerSecond => Some(1023.9 * 1024.0 * 1024.0),
            Self::Watts => Some(999.9),
        }
    }

    /// `value` written in this unit, as a [`fmt::Display`].
    #[must_use]
    pub fn show(self, value: f64) -> Shown {
        Shown { unit: self, value }
    }
}

/// A value written in its unit. Made by [`Unit::show`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    /// The unit to write in.
    unit: Unit,
    /// The value.
    value: f64,
}

/// The binary prefixes, each 1024 times the one before.
/// A value as a graph's scale mark writes it: as [`Shown`] does, but a
/// whole number without its decimals ("40%", "1 GiB/s").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    /// The unit to write it in.
    unit: Unit,
    /// The value.
    value: f64,
}

impl Unit {
    /// `value` as a scale mark.
    #[must_use]
    pub fn mark(self, value: f64) -> Mark {
        Mark { unit: self, value }
    }
}

impl fmt::Display for Mark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = self.value;
        if !value.is_finite() {
            return f.write_str("–");
        }
        let whole = |value: f64| (value - value.round()).abs() < 0.05;
        match self.unit {
            Unit::Bytes | Unit::BytesPerSecond => {
                let suffix = if self.unit == Unit::Bytes { "" } else { "/s" };
                let (scaled, name) = binary_scaled(value);
                if whole(scaled) {
                    write!(f, "{scaled:.0} {name}{suffix}")
                } else {
                    write!(f, "{scaled:.1} {name}{suffix}")
                }
            }
            Unit::Plain if whole(value) => write!(f, "{value:.0}"),
            Unit::Percent if whole(value) => write!(f, "{value:.0}%"),
            Unit::Watts if whole(value) => write!(f, "{value:.0} W"),
            Unit::PerSecond if whole(value) => write!(f, "{value:.0}/s"),
            Unit::Plain
            | Unit::Percent
            | Unit::Celsius
            | Unit::Watts
            | Unit::PerSecond
            | Unit::Hertz
            | Unit::Megabits => Shown {
                unit: self.unit,
                value,
            }
            .fmt(f),
        }
    }
}

/// `value` in the largest binary unit that keeps it at or above one, and
/// that unit's name.
fn binary_scaled(value: f64) -> (f64, &'static str) {
    let mut scaled = value;
    let mut unit = 0;
    while scaled.abs() >= 1024.0 && unit + 1 < BINARY_UNITS.len() {
        scaled /= 1024.0;
        unit += 1;
    }
    (scaled, BINARY_UNITS[unit])
}

const BINARY_UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = self.value;
        if !value.is_finite() {
            return f.write_str("–");
        }
        match self.unit {
            Unit::Plain => write!(f, "{value:.1}"),
            Unit::Percent => write!(f, "{value:.1}%"),
            Unit::Bytes => write_binary(f, value, ""),
            Unit::BytesPerSecond => write_binary(f, value, "/s"),
            Unit::Celsius => write!(f, "{value:.0} °C"),
            Unit::Watts => write!(f, "{value:.1} W"),
            Unit::PerSecond => write!(f, "{value:.1}/s"),
            Unit::Hertz if value.abs() >= 1e9 => write!(f, "{:.2} GHz", value / 1e9),
            Unit::Hertz => write!(f, "{:.0} MHz", value / 1e6),
            Unit::Megabits if value.abs() >= 1000.0 => {
                let gigabits = value / 1000.0;
                if (gigabits - gigabits.round()).abs() < 0.005 {
                    write!(f, "{gigabits:.0} Gbit/s")
                } else {
                    write!(f, "{gigabits:.1} Gbit/s")
                }
            }
            Unit::Megabits => write!(f, "{value:.0} Mbit/s"),
        }
    }
}

/// [`nice_ceiling`] in the binary unit `value` bytes is written in; at 1000
/// or more of that unit, 1 of the next.
fn binary_nice_ceiling(value: f64) -> f64 {
    if !(value.is_finite() && value > 0.0) {
        return 1.0;
    }
    let largest = 1024_f64.powi(6);
    let mut base = 1.0;
    while value / base >= 1024.0 && base < largest {
        base *= 1024.0;
    }
    let ceiling = nice_ceiling(value / base);
    if ceiling >= 1000.0 && base < largest {
        1024.0 * base
    } else {
        ceiling * base
    }
}

/// `value` bytes in the largest binary unit that keeps it at least 1.
fn write_binary(f: &mut fmt::Formatter<'_>, value: f64, suffix: &str) -> fmt::Result {
    let mut scaled = value;
    let mut unit = 0;
    // Up a unit at what would be written as 1024.0 or more, so 1023.97 KiB
    // is "1.0 MiB" and not "1024.0 KiB".
    let limit = |unit: usize| if unit == 0 { 1023.5 } else { 1023.95 };
    while scaled.abs() >= limit(unit) && unit + 1 < BINARY_UNITS.len() {
        scaled /= 1024.0;
        unit += 1;
    }
    let name = BINARY_UNITS[unit];
    if unit == 0 {
        write!(f, "{scaled:.0} {name}{suffix}")
    } else {
        write!(f, "{scaled:.1} {name}{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::{Scale, Unit, nice_ceiling};

    #[test]
    fn a_nice_ceiling_is_a_round_number_at_or_above() {
        assert_eq!(nice_ceiling(0.7), 1.0);
        assert_eq!(nice_ceiling(1.0), 1.0);
        assert_eq!(nice_ceiling(1.2), 2.0);
        assert_eq!(nice_ceiling(2.2), 2.5);
        assert_eq!(nice_ceiling(3.0), 5.0);
        assert_eq!(nice_ceiling(7.0), 10.0);
        assert_eq!(nice_ceiling(42.0), 50.0);
        assert_eq!(nice_ceiling(1000.0), 1000.0);
        assert_eq!(nice_ceiling(1001.0), 2000.0);
        assert_eq!(nice_ceiling(0.03), 0.05);
    }

    #[test]
    fn a_mark_drops_the_decimals_of_a_whole_number() {
        assert_eq!(Unit::Percent.mark(40.0).to_string(), "40%");
        assert_eq!(Unit::Percent.mark(2.5).to_string(), "2.5%");
        assert_eq!(
            Unit::BytesPerSecond
                .mark(1024.0 * 1024.0 * 1024.0)
                .to_string(),
            "1 GiB/s"
        );
        assert_eq!(
            Unit::BytesPerSecond
                .mark(512.0 * 1024.0 * 1024.0)
                .to_string(),
            "512 MiB/s"
        );
        assert_eq!(Unit::Bytes.mark(2.5 * 1024.0).to_string(), "2.5 KiB");
        assert_eq!(Unit::Celsius.mark(60.0).to_string(), "60 °C");
        assert_eq!(Unit::Plain.mark(40.0).to_string(), "40");
    }

    #[test]
    fn a_nice_ceiling_of_nothing_is_one() {
        assert_eq!(nice_ceiling(0.0), 1.0);
        assert_eq!(nice_ceiling(-5.0), 1.0);
        assert_eq!(nice_ceiling(f64::NAN), 1.0);
        assert_eq!(nice_ceiling(f64::INFINITY), 1.0);
    }

    #[test]
    fn a_scale_tops_out_where_it_says() {
        assert_eq!(Scale::Fixed(100.0).top(250.0, Unit::Plain), 100.0);
        assert_eq!(Scale::Fixed(0.0).top(250.0, Unit::Plain), 1.0);
        assert_eq!(Scale::Auto.top(250.0, Unit::Plain), 250.0);
        assert_eq!(Scale::Auto.top(260.0, Unit::Percent), 500.0);
        assert_eq!(Scale::Auto.top(0.0, Unit::Plain), 1.0);
        assert_eq!(Scale::Auto.top(4.2 * MIB, Unit::BytesPerSecond), 5.0 * MIB);
        assert_eq!(Scale::Peak.top(31.2 * MIB, Unit::Bytes), 31.2 * MIB);
        assert_eq!(Scale::Peak.top(0.0, Unit::Bytes), 1.0);
        assert_eq!(Scale::Peak.top(f64::NAN, Unit::Bytes), 1.0);
        assert_eq!(Scale::Auto.top(83.0, Unit::Celsius), 100.0);
    }

    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * KIB;

    #[test]
    fn a_byte_scale_is_round_in_binary_units() {
        assert_eq!(Unit::Bytes.nice_ceiling(400.0), 500.0);
        assert_eq!(Unit::Bytes.nice_ceiling(700.0), KIB);
        assert_eq!(Unit::Bytes.nice_ceiling(1000.0), KIB);
        assert_eq!(Unit::Bytes.nice_ceiling(1010.0), KIB);
        assert_eq!(Unit::Bytes.nice_ceiling(1.5 * KIB), 2.0 * KIB);
        assert_eq!(Unit::Bytes.nice_ceiling(4.8 * MIB), 5.0 * MIB);
        assert_eq!(Unit::Bytes.nice_ceiling(1001.0 * KIB), MIB);
        assert_eq!(Unit::BytesPerSecond.nice_ceiling(30.0 * MIB), 50.0 * MIB);
        assert_eq!(Unit::Bytes.nice_ceiling(0.0), 1.0);
        assert_eq!(Unit::Bytes.nice_ceiling(f64::NAN), 1.0);
    }

    #[test]
    fn values_are_written_in_their_unit() {
        assert_eq!(Unit::Plain.show(1.234_56).to_string(), "1.2");
        assert_eq!(Unit::Percent.show(42.26).to_string(), "42.3%");
        assert_eq!(Unit::Bytes.show(512.0).to_string(), "512 B");
        assert_eq!(Unit::Bytes.show(1536.0).to_string(), "1.5 KiB");
        assert_eq!(Unit::Bytes.show(1023.0).to_string(), "1023 B");
        assert_eq!(Unit::Bytes.show(1023.7).to_string(), "1.0 KiB");
        assert_eq!(Unit::Bytes.show(1023.97 * 1024.0).to_string(), "1.0 MiB");
        assert_eq!(
            Unit::Bytes.show(3.0 * 1024.0 * 1024.0 * 1024.0).to_string(),
            "3.0 GiB"
        );
        assert_eq!(
            Unit::BytesPerSecond.show(2.5 * 1024.0 * 1024.0).to_string(),
            "2.5 MiB/s"
        );
        assert_eq!(Unit::Celsius.show(41.6).to_string(), "42 °C");
        assert_eq!(Unit::Watts.show(11.04).to_string(), "11.0 W");
        assert_eq!(Unit::Percent.show(f64::NAN).to_string(), "–");
        assert_eq!(Unit::PerSecond.show(12.34).to_string(), "12.3/s");
        assert_eq!(Unit::Hertz.show(1.8e9).to_string(), "1.80 GHz");
        assert_eq!(Unit::Hertz.show(8e8).to_string(), "800 MHz");
        assert_eq!(Unit::Megabits.show(100.0).to_string(), "100 Mbit/s");
        assert_eq!(Unit::Megabits.show(2500.0).to_string(), "2.5 Gbit/s");
        assert_eq!(Unit::Megabits.show(10_000.0).to_string(), "10 Gbit/s");
    }

    #[test]
    fn the_widest_forms_are_the_widest_written() {
        let widest = |unit: Unit| unit.widest().map(|value| unit.show(value).to_string());
        assert_eq!(widest(Unit::Plain), None);
        assert_eq!(widest(Unit::Percent).as_deref(), Some("100.0%"));
        assert_eq!(widest(Unit::Bytes).as_deref(), Some("1023.9 MiB"));
        assert_eq!(
            widest(Unit::BytesPerSecond).as_deref(),
            Some("1023.9 MiB/s")
        );
        assert_eq!(widest(Unit::Celsius).as_deref(), Some("100 °C"));
        assert_eq!(widest(Unit::Watts).as_deref(), Some("999.9 W"));
    }
}
