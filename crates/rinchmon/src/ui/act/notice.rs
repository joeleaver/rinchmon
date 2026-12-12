//! The notice that tells an action's outcome, at the window's foot: one
//! that failed stays until its ✕ closes it, another goes by itself.

use rinch::prelude::*;

use super::Acting;

/// The notice, while `acting` has one.
#[component]
pub(in crate::ui) fn notice(acting: Acting) -> NodeHandle {
    let notice = acting.notice;
    rsx! {
        div {
            if let Some(shown) = notice.get() {
                div {
                    class: "rinchmon-notice",
                    role: {if shown.failed { "alert" } else { "status" }},
                    "data-failed": {if shown.failed { "true" } else { "false" }},
                    span { class: "rinchmon-notice-text", {shown.text.clone()} }
                    button {
                        class: "rinchmon-notice-close", "aria-label": "Close",
                        onclick: move || notice.set(None),
                        "✕"
                    }
                }
            }
        }
    }
}
