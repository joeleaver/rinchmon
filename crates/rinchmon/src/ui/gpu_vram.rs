//! What holds a GPU's VRAM, on its card: the apps holding the most,
//! largest first, what the others hold together, and what none of the
//! processes listed accounts for ([`VramUsers`]).

use std::fmt;
use std::rc::Rc;
use std::time::SystemTime;

use rinch::prelude::*;
use rinchmon_probe::gpu::ProcessVramSource;

use super::Data;
use super::apptree::Since;
use super::cards::Value;
use crate::apptable::Twin;
use crate::frame::{Frame, SHOWN, VramUser, VramUsers, bytes};
use crate::graph::Unit;

/// A figure of bytes, or a dash when it is not known.
struct Bytes(Option<u64>);

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Value(self.0.map(bytes), Unit::Bytes).fmt(f)
    }
}

/// An app's name, and what tells it apart from another of the same name:
/// `firefox`, `firefox · pid 4120`.
struct Name<'a>(&'a VramUser);

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.label)?;
        match self.0.twin {
            Twin::None => Ok(()),
            Twin::Since(since) => write!(f, " · {}", Since(since, SystemTime::now())),
            Twin::Pid(pid) => write!(f, " · pid {pid}"),
        }
    }
}

/// What the list is of, from where its figures come.
fn heading(source: Option<ProcessVramSource>) -> &'static str {
    match source {
        Some(ProcessVramSource::Library | ProcessVramSource::AllClients) => "VRAM by app",
        Some(ProcessVramSource::YourClients) | None => "VRAM by app, yours",
    }
}

/// Why some of the card's VRAM is not in the list, from where its
/// figures come.
fn unaccounted_about(source: Option<ProcessVramSource>) -> &'static str {
    match source {
        Some(ProcessVramSource::Library) => {
            "What the driver lists no process for: the kernel's and the driver's own"
        }
        Some(ProcessVramSource::AllClients) => {
            "What no process's DRM file holds: the kernel's and the driver's own"
        }
        Some(ProcessVramSource::YourClients) | None => {
            "Only your own processes can be read: this is other users' processes \
             (the display server's, when it runs as another user), the kernel's and the driver's"
        }
    }
}

/// What `of` makes of what holds the VRAM of the GPU whose key is `key`,
/// in the latest frame.
fn read<T: Clone + PartialEq + 'static>(
    latest: Signal<Frame>,
    key: Rc<str>,
    of: impl Fn(&VramUsers) -> T + 'static,
) -> Memo<T> {
    Memo::new(move || {
        latest.with(|frame: &Frame| {
            frame
                .gpus
                .find(&key)
                .map_or_else(|| of(&VramUsers::default()), |gpu| of(&gpu.values.users))
        })
    })
}

/// The line of the app at `place` in the list, `user` (its name and
/// figure), hidden when the list is shorter.
#[component]
fn user_line(user: Memo<Option<(String, String)>>) -> NodeHandle {
    let part = move |second: bool| {
        user.get()
            .map(|(name, value)| if second { value } else { name })
            .unwrap_or_default()
    };
    rsx! {
        div { class: "rinchmon-vram-user",
            style: {move || if user.get().is_some() { "" } else { "display: none" }},
            span { class: "rinchmon-vram-user-name", {move || part(false)} }
            span { class: "rinchmon-vram-user-value", {move || part(true)} }
        }
    }
}

/// The list on the card of the GPU whose key is `key`; nothing while its
/// processes' VRAM is not read.
#[component]
pub(super) fn list(data: Data, key: &Rc<str>) -> NodeHandle {
    let latest = data.latest;
    let source = read(latest, Rc::clone(key), |users| users.source);
    let lines: Vec<NodeHandle> = (0..SHOWN)
        .map(|place| {
            let user = read(latest, Rc::clone(key), move |users| {
                users
                    .top
                    .get(place)
                    .map(|user| (Name(user).to_string(), Bytes(user.bytes).to_string()))
            });
            user_line(__scope, user)
        })
        .collect();
    let empty = read(latest, Rc::clone(key), |users| users.top.is_empty());
    let others = read(latest, Rc::clone(key), |users| {
        (users.others > 0).then_some((users.others, users.rest))
    });
    let unaccounted = read(latest, Rc::clone(key), |users| users.unaccounted);
    rsx! {
        div { class: "rinchmon-vram-users",
            style: {move || if source.get().is_some() { "" } else { "display: none" }},
            div { class: "rinchmon-vram-users-head", {move || heading(source.get())} }
            {lines}
            div { class: "rinchmon-vram-user rinchmon-vram-user-more",
                style: {move || if others.get().is_some() { "" } else { "display: none" }},
                span { class: "rinchmon-vram-user-name",
                    {move || others.get().map_or_else(String::new, |(count, _)| format!("{count} more"))}
                }
                span { class: "rinchmon-vram-user-value",
                    {move || Bytes(others.get().and_then(|(_, rest)| rest)).to_string()}
                }
            }
            div { class: "rinchmon-vram-user rinchmon-vram-user-more",
                style: {move || if empty.get() { "" } else { "display: none" }},
                "None of the apps holds any"
            }
            div { class: "rinchmon-vram-user rinchmon-vram-user-more",
                style: {move || if unaccounted.get().is_some() { "" } else { "display: none" }},
                title: {move || unaccounted_about(source.get())},
                span { class: "rinchmon-vram-user-name", "Not accounted for" }
                span { class: "rinchmon-vram-user-value", {move || Bytes(unaccounted.get()).to_string()} }
            }
        }
    }
}

/// The figures of `users`, for tests.
#[cfg(test)]
fn shown(users: &VramUsers) -> Vec<String> {
    users
        .top
        .iter()
        .map(|user| format!("{} {}", Name(user), Bytes(user.bytes)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_named_with_what_tells_it_apart_and_an_unknown_figure_is_a_dash() {
        let users = VramUsers {
            top: vec![
                VramUser {
                    id: 1,
                    label: "firefox".into(),
                    twin: Twin::Pid(4_120),
                    bytes: Some(3 << 20),
                },
                VramUser {
                    id: 2,
                    label: "steam".into(),
                    bytes: None,
                    ..VramUser::default()
                },
            ],
            ..VramUsers::default()
        };
        let shown = shown(&users);
        assert!(shown[0].starts_with("firefox · pid 4120 3"), "{shown:?}");
        assert_eq!(shown[1], "steam –");
    }

    #[test]
    fn the_heading_and_what_is_left_say_whose_processes_are_listed() {
        assert_eq!(
            heading(Some(ProcessVramSource::YourClients)),
            "VRAM by app, yours"
        );
        assert_eq!(heading(Some(ProcessVramSource::Library)), "VRAM by app");
        // Run as root: every process's clients were read.
        assert_eq!(heading(Some(ProcessVramSource::AllClients)), "VRAM by app");
        assert!(unaccounted_about(Some(ProcessVramSource::YourClients)).contains("other users"));
        assert!(!unaccounted_about(Some(ProcessVramSource::Library)).contains("other users"));
        assert!(!unaccounted_about(Some(ProcessVramSource::AllClients)).contains("other users"));
    }
}
