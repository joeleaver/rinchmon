//! The dialog that confirms an action: End and Kill, a signal chosen from
//! those the process may be sent, a nice value chosen from those it may
//! be given, or ending a process tree. It names the process and its pid
//! (or the app), and closes by Cancel, a click outside it, or Esc.

use rinch::prelude::*;
use rinchmon_probe::act::{Effect, Ending, NICE_MAX, NICE_MIN, Priority, Sig};
use rinchmon_probe::detail::Bound;

use super::tree::TreeAsk;
use super::{Acting, Ask, Named, Request};

/// The dialog over the window while `acting` has a request.
#[component]
pub(in crate::ui) fn dialog(acting: Acting) -> NodeHandle {
    let request = acting.request;
    let Some(asked) = untracked(|| request.get()) else {
        return rsx! { div {} };
    };
    let close = move || request.set(None);
    on_app_key(move |key| {
        if key.key != "Escape" || !key.is_down() {
            return false;
        }
        request.set(None);
        true
    });
    let (title, key, body) = match asked {
        Request::Process { named, ask } => {
            let (title, key) = match &ask {
                Ask::End => (format!("End {}?", named.title()), "end"),
                Ask::Kill => (format!("Kill {}?", named.title()), "kill"),
                Ask::Stop => (format!("Stop {}?", named.title()), "stop"),
                Ask::Signal { .. } => (format!("Send a signal to {}", named.title()), "signal"),
                Ask::Priority { .. } => (format!("Priority of {}", named.title()), "priority"),
            };
            let body = match ask {
                Ask::End | Ask::Kill | Ask::Stop => confirm(__scope, acting, &named, &ask),
                Ask::Signal { allowed } => signal(__scope, acting, &named, &allowed),
                Ask::Priority { priority, limit } => nice(__scope, acting, &named, priority, limit),
            };
            (title, key, body)
        }
        Request::Tree(ask) => {
            let key = match ask.ending {
                Ending::End => "end-tree",
                Ending::Kill => "kill-tree",
            };
            (ask.title(), key, tree(__scope, acting, ask))
        }
    };
    rsx! {
        div {
            div { class: "rinchmon-scrim", onclick: close }
            div {
                class: "rinchmon-dialog rinchmon-act", role: "dialog",
                "aria-labelledby": "rinchmon-act-title", "data-ask": key,
                header { class: "rinchmon-dialog-head",
                    h2 { id: "rinchmon-act-title", class: "rinchmon-dialog-title", {title} }
                }
                {body}
            }
        }
    }
}

/// End, Kill or Stop: what it does, and the button that does it.
fn confirm(scope: &mut RenderScope, acting: Acting, named: &Named, ask: &Ask) -> NodeHandle {
    let __scope = scope;
    let (sig, text, verb) = match ask {
        Ask::Kill => (
            Sig::Kill,
            "It will be ended at once (SIGKILL), with no chance to save its work or clean up.",
            "Kill",
        ),
        Ask::Stop => (
            Sig::Stop,
            "It will be paused (SIGSTOP), and answer nothing until it is continued. Stopping \
             a part of the desktop itself, such as its compositor or panel, freezes the \
             screen until then.",
            "Stop",
        ),
        _ => (
            Sig::Term,
            "It will be asked to end (SIGTERM), and may save its work first. A program may \
             ignore the request.",
            "End",
        ),
    };
    let request = acting.request;
    let named = named.clone();
    rsx! {
        div {
            div { class: "rinchmon-dialog-body", p { class: "rinchmon-act-text", {text} } }
            footer { class: "rinchmon-dialog-foot",
                button { class: "rinchmon-button", onclick: move || request.set(None), "Cancel" }
                button {
                    class: "rinchmon-button rinchmon-button-danger", "data-confirm": "true",
                    onclick: move || {
                        request.set(None);
                        acting.send(&named, sig);
                    },
                    {verb}
                }
            }
        }
    }
}

/// End tree or Kill tree: how many it will signal and leave alone, and
/// the button that does it.
fn tree(scope: &mut RenderScope, acting: Acting, ask: TreeAsk) -> NodeHandle {
    let __scope = scope;
    let verb = match ask.ending {
        Ending::End => "End",
        Ending::Kill => "Kill",
    };
    let text = ask.text();
    let request = acting.request;
    rsx! {
        div {
            div { class: "rinchmon-dialog-body",
                for line in text.clone() {
                    p { key: line.clone(), class: "rinchmon-act-text", {line.clone()} }
                }
            }
            footer { class: "rinchmon-dialog-foot",
                button { class: "rinchmon-button", onclick: move || request.set(None), "Cancel" }
                button {
                    class: "rinchmon-button rinchmon-button-danger", "data-confirm": "true",
                    onclick: move || {
                        request.set(None);
                        acting.end_tree(&ask);
                    },
                    {verb}
                }
            }
        }
    }
}

/// A choice of signal, what it does by default, and Send.
fn signal(scope: &mut RenderScope, acting: Acting, named: &Named, allowed: &[Sig]) -> NodeHandle {
    let __scope = scope;
    let first = if allowed.contains(&Sig::Term) {
        Sig::Term
    } else {
        allowed[0]
    };
    let chosen = Signal::new(first);
    let request = acting.request;
    let named = named.clone();
    let allowed = allowed.to_vec();
    rsx! {
        div {
            div { class: "rinchmon-dialog-body",
                label { class: "rinchmon-field",
                    span { "Signal" }
                    select {
                        class: "rinchmon-select rinchmon-act-signal",
                        oninput: move |key: String| {
                            if let Some(sig) = Sig::from_key(&key) {
                                chosen.set(sig);
                            }
                        },
                        for sig in allowed.clone() {
                            option {
                                key: sig.key(),
                                value: sig.key(),
                                selected: {move || chosen.get() == sig},
                                {format!("{sig} · {}", sig.meaning())}
                            }
                        }
                    }
                }
                p { class: "rinchmon-field-note rinchmon-act-effect",
                    {move || effect_text(chosen.get())}
                }
            }
            footer { class: "rinchmon-dialog-foot",
                button { class: "rinchmon-button", onclick: move || request.set(None), "Cancel" }
                button {
                    class: "rinchmon-button", "data-confirm": "true",
                    onclick: move || {
                        request.set(None);
                        acting.send(&named, chosen.get());
                    },
                    "Send"
                }
            }
        }
    }
}

/// What `sig` does to a program that does not handle it.
fn effect_text(sig: Sig) -> String {
    let effect = match sig.effect() {
        Effect::Ends => "ends it",
        Effect::EndsWithCore => "ends it, and may leave a core dump",
        Effect::Stops => "stops it until it is continued",
        Effect::Continues => "continues it if it is stopped",
        Effect::Ignored => "does nothing",
    };
    match sig {
        Sig::Kill | Sig::Stop => format!("{sig} {effect}; it cannot be caught or ignored."),
        _ => format!("Unless the program handles it, {sig} {effect}."),
    }
}

/// A choice of nice value, why raising it is not offered if it is not,
/// and Apply.
fn nice(
    scope: &mut RenderScope,
    acting: Acting,
    named: &Named,
    priority: Priority,
    limit: Bound,
) -> NodeHandle {
    let __scope = scope;
    let chosen = Signal::new(priority.current);
    let request = acting.request;
    let named = named.clone();
    let now = format!(
        "Its nice value is {}: from {NICE_MIN}, the most favoured, to {NICE_MAX}, the least. \
         Every thread of it takes the new value.",
        priority.current
    );
    let raise = (!priority.may_raise()).then(|| raise_note(priority.current, limit));
    rsx! {
        div {
            div { class: "rinchmon-dialog-body",
                p { class: "rinchmon-act-text", {now} }
                label { class: "rinchmon-field",
                    span { "Nice value" }
                    select {
                        class: "rinchmon-select rinchmon-act-nice",
                        oninput: move |key: String| {
                            if let Ok(nice) = key.parse() {
                                chosen.set(nice);
                            }
                        },
                        for nice in priority.values().collect::<Vec<_>>() {
                            option {
                                key: nice.to_string(),
                                value: nice.to_string(),
                                selected: {move || chosen.get() == nice},
                                {nice_label(nice, priority.current)}
                            }
                        }
                    }
                }
                if let Some(note) = raise.clone() {
                    p { class: "rinchmon-field-note rinchmon-act-raise", {note} }
                }
            }
            footer { class: "rinchmon-dialog-foot",
                button { class: "rinchmon-button", onclick: move || request.set(None), "Cancel" }
                button {
                    class: "rinchmon-button", "data-confirm": "true",
                    disabled: {move || chosen.get() == priority.current},
                    onclick: move || {
                        request.set(None);
                        acting.renice(&named, chosen.get());
                    },
                    "Apply"
                }
            }
        }
    }
}

/// A nice value as the choice lists it.
fn nice_label(nice: i8, current: i8) -> String {
    if nice == current {
        format!("{nice} (now)")
    } else {
        nice.to_string()
    }
}

/// Why it cannot be given a value below `current`.
fn raise_note(current: i8, limit: Bound) -> String {
    let limit = match limit {
        Bound::Value(limit) => format!("its limit is {limit}"),
        Bound::Unlimited => "its limit is unlimited".to_owned(),
    };
    format!(
        "Raising its priority above {current} needs the CAP_SYS_NICE capability, or a higher \
         RLIMIT_NICE ({limit}; a nice value n needs 20 − n)."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_say_what_they_do() {
        assert_eq!(
            effect_text(Sig::Term),
            "Unless the program handles it, SIGTERM ends it."
        );
        assert_eq!(
            effect_text(Sig::Kill),
            "SIGKILL ends it; it cannot be caught or ignored."
        );
    }

    #[test]
    fn the_current_value_is_marked() {
        assert_eq!(nice_label(0, 0), "0 (now)");
        assert_eq!(nice_label(5, 0), "5");
        assert!(raise_note(0, Bound::Value(0)).contains("its limit is 0"));
    }
}
