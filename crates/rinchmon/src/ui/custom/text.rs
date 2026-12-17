//! A text widget: a line of name and latest value per sensor.

use rinch::prelude::*;

use super::{Row, Rows, name, value};
use crate::frame::Frame;
use crate::ui::Data;

/// A text widget.
#[component]
pub(super) fn text(data: Data, rows: Memo<Rows>) -> NodeHandle {
    let latest = data.latest;
    rsx! {
        ul { class: "rinchmon-text-widget",
            for row in rows.get().list {
                div { key: row.key.clone(), class: "rinchmon-slot", {line(__scope, latest, &row)} }
            }
        }
    }
}

/// One sensor's line: its name and latest value.
#[component]
fn line(latest: Signal<Frame>, row: &Row) -> NodeHandle {
    let gone = row.gone_attribute();
    rsx! {
        li { class: "rinchmon-text-line", "data-gone": gone,
            {name(__scope, row, "rinchmon-text-name")}
            {value(__scope, latest, row, "rinchmon-text-value rinchmon-num")}
        }
    }
}
