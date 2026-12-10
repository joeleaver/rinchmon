//! The top bar: the window's name and the Settings button.

use rinch::prelude::*;

use crate::app::TITLE;

/// The bar, whose gear opens the Settings dialog through `open`.
#[component]
pub(super) fn bar(open: Signal<bool>) -> NodeHandle {
    rsx! {
        header { class: "rinchmon-bar",
            div { class: "rinchmon-host",
                span { class: "rinchmon-hostname", {TITLE} }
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
