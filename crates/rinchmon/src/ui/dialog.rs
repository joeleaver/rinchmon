//! The Settings dialog: colour scheme, how often to sample, and how much
//! history to keep. A change takes effect, and is kept, at once.

use rinch::prelude::*;

use super::Choices;
use crate::settings::{Interval, Keep, Scheme};

/// The dialog over the window, until `open` is cleared.
#[component]
pub(super) fn settings(choices: Choices, open: Signal<bool>) -> NodeHandle {
    let settings = choices.settings;
    let failure = choices.failure;
    rsx! {
        div {
            div { class: "rinchmon-scrim", onclick: move || open.set(false) }
            div {
                class: "rinchmon-dialog", role: "dialog", "aria-labelledby": "rinchmon-settings-title",
                header { class: "rinchmon-dialog-head",
                    h2 { id: "rinchmon-settings-title", class: "rinchmon-dialog-title", "Settings" }
                }
                div { class: "rinchmon-dialog-body",
                    RadioGroup { label: "Colour scheme",
                        Radio {
                            name: "rinchmon-scheme", value: "light", label: "Light",
                            checked_fn: move || settings.get().scheme == Scheme::Light,
                            onchange: move || choices.change(|settings| settings.scheme = Scheme::Light),
                        }
                        Radio {
                            name: "rinchmon-scheme", value: "dark", label: "Dark",
                            checked_fn: move || settings.get().scheme == Scheme::Dark,
                            onchange: move || choices.change(|settings| settings.scheme = Scheme::Dark),
                        }
                    }
                    fieldset { class: "rinchmon-fieldset",
                        legend { class: "rinchmon-legend-title", "Sampling" }
                        label { class: "rinchmon-field",
                            span { "Update every" }
                            select {
                                class: "rinchmon-select",
                                oninput: move |key: String| {
                                    if let Some(interval) = Interval::from_key(&key) {
                                        choices.change(|settings| settings.interval = interval);
                                    }
                                },
                                for interval in Interval::ALL {
                                    option {
                                        key: interval.key(),
                                        value: interval.key(),
                                        selected: {move || settings.get().interval == interval},
                                        {interval.label()}
                                    }
                                }
                            }
                        }
                        label { class: "rinchmon-field",
                            span { "Keep history for" }
                            select {
                                class: "rinchmon-select",
                                oninput: move |key: String| {
                                    if let Some(keep) = Keep::from_key(&key) {
                                        choices.change(|settings| settings.keep = keep);
                                    }
                                },
                                for keep in Keep::ALL {
                                    option {
                                        key: keep.key(),
                                        value: keep.key(),
                                        selected: {move || settings.get().keep == keep},
                                        {keep.label()}
                                    }
                                }
                            }
                        }
                    }
                    if let Some(why) = failure.get() {
                        p { class: "rinchmon-dialog-error", {format!("The settings could not be kept: {why}")} }
                    }
                }
                footer { class: "rinchmon-dialog-foot",
                    button { class: "rinchmon-button", onclick: move || open.set(false), "Close" }
                }
            }
        }
    }
}
