//! Reading a widget from its table in a layout file.
//!
//! ```toml
//! { type = "multiples", sensors = ["disk:*/busy"], filter = "whole-disk", scale = "shared" }
//! ```
//!
//! Every widget has `type` and `sensors`. A sensor name with `*` for its
//! device is a selector, narrowed by the widget's `filter` (`all`,
//! `whole-disk`, `physical`) and leaving out the devices its `exclude`
//! lists by key. A widget naming one device may say how it was last seen,
//! `seen = "nvme1n1 · Samsung SSD 980 1TB"`: one such note for each of its
//! sensors, as a list, or one for a widget of one sensor. The rest are the
//! type's options ([`super::options`]).
//!
//! Reading never fails: a type, sensor, option or value this build
//! doesn't know makes the widget [`Unsupported::ByThisVersion`], and one
//! that can't be right ([`Unsupported::Invalid`]) says why. Either way the
//! file keeps it as it was.

use rinchmon_probe::names::{DeviceKey, Filter, NameError, Selector, SensorName};
use toml_edit::{Item, TableLike, Value};

use super::options::{
    Columns, GraphOptions, GraphScale, Height, MultiplesOptions, MultiplesScale, Order,
    RankedOptions, ShowName, Style,
};
use super::{Kind, MAX_GRAPHED, MAX_LINES, Named, Unsupported, Widget};
use crate::custom::SeenAs;

/// The fields every widget may have.
const COMMON: [&str; 5] = ["type", "sensors", "filter", "exclude", "seen"];

/// The widget `table` defines.
#[must_use]
pub fn widget(table: &dyn TableLike) -> Widget {
    match read(table) {
        Ok(widget) => widget,
        Err(why) => Widget {
            kind: Kind::Unsupported(why),
            sensors: Vec::new(),
        },
    }
}

/// The widget, or why it isn't one this build shows.
fn read(table: &dyn TableLike) -> Result<Widget, Unsupported> {
    let kind = text(table, "type")?.ok_or_else(|| invalid("a widget has a `type`"))?;
    let (kind, options): (Kind, &[&str]) = match kind {
        "graph" => (Kind::Graph(graph(table)?), &["kind", "scale", "height"]),
        "multiples" => (Kind::Multiples(multiples(table)?), &["scale", "columns"]),
        "ranked" => (Kind::Ranked(ranked(table)?), &["top", "order", "show"]),
        "text" => (Kind::Text, &[]),
        _ => return Err(Unsupported::ByThisVersion),
    };
    let known = |key: &str| COMMON.contains(&key) || options.contains(&key);
    if table.iter().any(|(key, _)| !known(key)) {
        return Err(Unsupported::ByThisVersion);
    }
    let sensors = sensors(table)?;
    check_count(&kind, &sensors)?;
    Ok(Widget { kind, sensors })
}

/// Whether `kind` can show `sensors`: a graph 1 to [`MAX_GRAPHED`], text
/// 1 to [`MAX_LINES`], and small multiples and ranked bars only
/// selectors, which say for which devices.
fn check_count(kind: &Kind, sensors: &[Named]) -> Result<(), Unsupported> {
    let each = sensors.iter().all(|named| matches!(named, Named::Each(_)));
    let fits = match kind {
        Kind::Graph(_) => (1..=MAX_GRAPHED).contains(&sensors.len()),
        Kind::Text => (1..=MAX_LINES).contains(&sensors.len()),
        Kind::Multiples(_) | Kind::Ranked(_) => !sensors.is_empty() && each,
        Kind::Unsupported(_) => true,
    };
    let why = match kind {
        Kind::Graph(_) => "a graph names 1 to 8 sensors",
        Kind::Text => "a text widget names 1 to 20 sensors",
        _ => "this widget names its sensors with `*` for the device, as disk:*/busy",
    };
    if fits { Ok(()) } else { Err(invalid(why)) }
}

/// The widget's sensors, each narrowed or noted as its fields say.
fn sensors(table: &dyn TableLike) -> Result<Vec<Named>, Unsupported> {
    let names = strings(table, "sensors")?.ok_or_else(|| invalid("a widget has `sensors`"))?;
    let filter = match text(table, "filter")? {
        None => Filter::All,
        Some(id) => Filter::from_id(id).ok_or(Unsupported::ByThisVersion)?,
    };
    let excluded = strings(table, "exclude")?
        .unwrap_or_default()
        .into_iter()
        .map(|key| DeviceKey::parse(key).ok_or(Unsupported::ByThisVersion))
        .collect::<Result<Vec<_>, _>>()?;
    let seen = seen(table, names.len())?;
    names
        .into_iter()
        .zip(seen)
        .map(|(text, seen)| {
            let name: SensorName = text.parse().map_err(|error| match error {
                NameError::Form | NameError::NoTotal => {
                    invalid(format!("{text} is not a sensor name: {error}"))
                }
                NameError::Class | NameError::Device | NameError::Quantity => {
                    Unsupported::ByThisVersion
                }
            })?;
            if name.is_selector() {
                let selector = Selector::new(&name, filter, excluded.clone()).ok_or_else(|| {
                    invalid(format!("the filter {} is not for {text}", filter.id()))
                })?;
                Ok(Named::Each(selector))
            } else {
                Ok(Named::One { name, seen })
            }
        })
        .collect()
}

/// Each of `count` sensors' `seen` note, `None` where there is none.
fn seen(table: &dyn TableLike, count: usize) -> Result<Vec<Option<SeenAs>>, Unsupported> {
    let notes: Vec<&str> = match table.get("seen") {
        None => Vec::new(),
        Some(item) => match item.as_str() {
            Some(note) if count == 1 => vec![note],
            Some(_) => return Err(invalid("`seen` is a list, one note for each sensor")),
            None => strings(table, "seen")?.unwrap_or_default(),
        },
    };
    if !notes.is_empty() && notes.len() != count {
        return Err(invalid("`seen` has one note for each sensor"));
    }
    let mut seen: Vec<Option<SeenAs>> = notes.into_iter().map(seen_as).collect();
    seen.resize(count, None);
    Ok(seen)
}

/// A `seen` note, `name · label`, or `None` for an empty one.
fn seen_as(note: &str) -> Option<SeenAs> {
    let (name, label) = note.split_once(" · ").unwrap_or((note, ""));
    (!name.trim().is_empty()).then(|| SeenAs {
        name: name.trim().to_owned(),
        label: label.trim().to_owned(),
    })
}

/// A graph's options.
fn graph(table: &dyn TableLike) -> Result<GraphOptions, Unsupported> {
    let style = choice(table, "kind", &Style::ALL, Style::id)?.unwrap_or_default();
    let height = choice(table, "height", &Height::ALL, Height::id)?.unwrap_or_default();
    let scale = match table.get("scale") {
        None => GraphScale::Auto,
        Some(item) => match (item.as_str(), item.as_array()) {
            (Some("auto"), _) => GraphScale::Auto,
            (Some("range"), _) => GraphScale::Range,
            (None, Some(range)) => fixed(range)?,
            _ => return Err(Unsupported::ByThisVersion),
        },
    };
    Ok(GraphOptions {
        style,
        scale,
        height,
    })
}

/// A fixed scale, `[min, max]`.
fn fixed(range: &toml_edit::Array) -> Result<GraphScale, Unsupported> {
    let number = |value: &Value| {
        value
            .as_float()
            .or_else(|| value.as_integer().map(integer_value))
    };
    let bounds: Option<Vec<f64>> = range.iter().map(number).collect();
    match bounds.as_deref() {
        Some(&[min, max]) if min.is_finite() && max.is_finite() && max > min => {
            Ok(GraphScale::Fixed { min, max })
        }
        _ => Err(invalid("a fixed `scale` is [min, max], max above min")),
    }
}

/// A whole number of a file as a value on a scale.
#[expect(
    clippy::cast_precision_loss,
    reason = "a scale's bounds are far below 2^53, where an f64 is exact"
)]
fn integer_value(value: i64) -> f64 {
    value as f64
}

/// Small multiples' options.
fn multiples(table: &dyn TableLike) -> Result<MultiplesOptions, Unsupported> {
    let scale =
        choice(table, "scale", &MultiplesScale::ALL, MultiplesScale::id)?.unwrap_or_default();
    let columns = match count(table, "columns")? {
        None => Columns::Fit,
        Some(columns) => Columns::Count(columns),
    };
    Ok(MultiplesOptions { scale, columns })
}

/// Ranked bars' options.
fn ranked(table: &dyn TableLike) -> Result<RankedOptions, Unsupported> {
    Ok(RankedOptions {
        top: count(table, "top")?,
        order: choice(table, "order", &Order::ALL, Order::id)?.unwrap_or_default(),
        show: choice(table, "show", &ShowName::ALL, ShowName::id)?.unwrap_or_default(),
    })
}

/// The one of `choices` whose id `key` holds, `None` when it is not
/// there.
fn choice<T: Copy>(
    table: &dyn TableLike,
    key: &str,
    choices: &[T],
    id: impl Fn(T) -> &'static str,
) -> Result<Option<T>, Unsupported> {
    match text(table, key)? {
        None => Ok(None),
        Some(text) => choices
            .iter()
            .copied()
            .find(|choice| id(*choice) == text)
            .map(Some)
            .ok_or(Unsupported::ByThisVersion),
    }
}

/// The count at `key`, at least 1; `None` when it is not there.
fn count(table: &dyn TableLike, key: &str) -> Result<Option<u32>, Unsupported> {
    match table.get(key) {
        None => Ok(None),
        Some(item) => item
            .as_integer()
            .and_then(|count| u32::try_from(count).ok())
            .filter(|&count| count > 0)
            .map(Some)
            .ok_or_else(|| invalid(format!("`{key}` is a whole number, at least 1"))),
    }
}

/// The text at `key`, `None` when it is not there.
fn text<'a>(table: &'a dyn TableLike, key: &str) -> Result<Option<&'a str>, Unsupported> {
    match table.get(key) {
        None => Ok(None),
        Some(item) => item
            .as_str()
            .map(Some)
            .ok_or_else(|| invalid(format!("`{key}` is text"))),
    }
}

/// The list of texts at `key`, `None` when it is not there.
fn strings<'a>(table: &'a dyn TableLike, key: &str) -> Result<Option<Vec<&'a str>>, Unsupported> {
    match table.get(key).map(Item::as_array) {
        None => Ok(None),
        Some(Some(list)) => list
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()
            .map(Some)
            .ok_or_else(|| invalid(format!("`{key}` is a list of texts"))),
        Some(None) => Err(invalid(format!("`{key}` is a list of texts"))),
    }
}

/// An invalid widget, and why.
fn invalid(why: impl Into<String>) -> Unsupported {
    Unsupported::Invalid(why.into())
}
