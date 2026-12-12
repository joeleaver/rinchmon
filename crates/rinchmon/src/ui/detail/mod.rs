//! A process in detail: a dialog opened from its row in an app tree, with a
//! tab for each part of it. History graphs what the sampler keeps; Memory,
//! Files, Threads, Environment and Limits are read while their tab is on
//! screen.
//!
//! The parts past History are read on a thread of their own
//! ([`Watcher`]), started when the dialog opens and stopped when it
//! closes: only the process open, only the tab shown, and no more often
//! than the window samples, or than the read's own cost allows. The
//! sampler's work is unchanged. What cannot be read says why.
//!
//! The dialog closes by its ✕, a click outside it, or Esc. A process that
//! ends says so in its header and in each tab, in place of what was read,
//! until then.

mod history;
mod rows;
mod sections;
mod view;

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use rinch::prelude::*;
use rinch::reactive::{Effect, on_cleanup};
use rinchmon_probe::Source;
use rinchmon_probe::detail::{Section, Watcher};
use rinchmon_probe::sampler::SharedDemand;

use super::Data;
use view::View;

/// The process the dialog shows, as its row named it when it was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Opening {
    /// Its pid and start time.
    pub(super) process: (u32, u64),
    /// Its row's name.
    pub(super) label: String,
    /// The name of the app it belongs to.
    pub(super) app: String,
}

/// Which process's detail is open, shared by the trees and the dialog.
#[derive(Debug, Clone, Copy)]
pub(super) struct Open(Signal<Option<Opening>>);

impl Open {
    /// None open.
    pub(super) fn new() -> Self {
        Self(Signal::new(None))
    }

    /// Opens `process`'s detail, named `label`, of app `app`.
    pub(super) fn open(self, process: (u32, u64), label: String, app: String) {
        self.0.set(Some(Opening {
            process,
            label,
            app,
        }));
    }

    /// Closes the detail.
    pub(super) fn close(self) {
        self.0.set(None);
    }

    /// Whether a detail is open.
    pub(super) fn is_open(self) -> bool {
        self.0.with(Option::is_some)
    }

    /// The process open, if one is.
    fn process(self) -> Option<(u32, u64)> {
        self.0.with(|open| open.as_ref().map(|open| open.process))
    }

    /// Asks the sampler for the open process's history, and for none once
    /// it is closed, from now on.
    pub(super) fn ask(self, demand: SharedDemand) {
        Effect::new(move || {
            let process = self.process();
            demand.set(|demand| demand.history_of = process);
        });
    }
}

/// The dialog's title: the process's name and pid.
struct Title<'a>(Option<&'a Opening>);

impl fmt::Display for Title<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(open) => write!(f, "{} · pid {}", open.label, open.process.0),
            None => Ok(()),
        }
    }
}

/// The reads of the detail's thread, as the dialog shows them: a read of
/// another process, made before the dialog moved on, is not shown.
#[derive(Debug, Clone, Copy)]
struct Reads {
    /// The last read.
    read: Signal<View>,
    /// The process open.
    open: Open,
}

impl Reads {
    /// Calls `f` with the last read of the process open, or with nothing
    /// read when the last read is of another.
    fn with<R>(self, f: impl FnOnce(&View) -> R) -> R {
        let open = self.open.process();
        self.read.with(|view| {
            if open.is_some() && view.process == open {
                f(view)
            } else {
                f(&View::default())
            }
        })
    }
}

/// The detail dialog, over the window while `open` names a process, reading
/// it from `source`.
#[component]
pub(super) fn dialog(data: Data, open: Open, source: &Source) -> NodeHandle {
    let store = data.store;
    // The store follows the process asked for a sample later: until then
    // it still holds the one before.
    let current = Memo::new(move || {
        let shown = store.with(|store| store.process.process);
        shown.is_some() && shown == open.process()
    });
    let history_ended = Memo::new(move || current.get() && store.with(|store| store.process.ended));

    // The reads, handed over whole from the detail's thread.
    let read = Signal::new(View::default());
    let view = Reads { read, open };
    let section = Signal::new(Section::History);
    let interval = Duration::from_secs_f64(data.interval);
    let started = Watcher::start(source, interval, move |detail| read.send(View::of(detail)));
    let failure: Option<NodeHandle> = started.as_ref().err().map(|error| {
        let message = format!("The process cannot be read in detail: {error}");
        rsx! { p { class: "rinchmon-failure", {message} } }
    });
    let watcher = Rc::new(RefCell::new(started.ok()));
    let watching = Rc::clone(&watcher);
    Effect::new(move || {
        let process = open.process();
        let section = section.get();
        if let Some(watcher) = watching.borrow().as_ref() {
            watcher.watch(process, section);
        }
    });
    // Stopped, and its thread joined, when the dialog goes.
    let _owned = on_cleanup(move || drop(watcher.borrow_mut().take()));

    let ended = Memo::new(move || history_ended.get() || view.with(|view| view.ended));
    let cgroup = Memo::new(move || {
        view.with(|view| match &view.cgroup {
            Ok(path) => path.clone(),
            Err(note) => note.to_string(),
        })
    });
    let flag = |yes: bool| if yes { "true" } else { "false" };
    // Esc closes it, wherever the focus is; the listener goes with it.
    on_app_key(move |key| {
        if key.key != "Escape" || !key.is_down() {
            return false;
        }
        open.close();
        true
    });

    rsx! {
        div {
            div { class: "rinchmon-scrim", onclick: move || open.close() }
            div {
                class: "rinchmon-dialog rinchmon-process", role: "dialog", "aria-labelledby": "rinchmon-process-title",
                header { class: "rinchmon-dialog-head rinchmon-process-head",
                    div { class: "rinchmon-detail-titles",
                        h2 { id: "rinchmon-process-title", class: "rinchmon-dialog-title", {move || open.0.with(|open| Title(open.as_ref()).to_string())} }
                        p { class: "rinchmon-detail-context",
                            span { class: "rinchmon-detail-app", title: "The app it belongs to",
                                {move || open.0.with(|open| open.as_ref().map(|open| open.app.clone()).unwrap_or_default())}
                            }
                            span { class: "rinchmon-detail-cgroup", title: "Its cgroup", {move || cgroup.get()} }
                        }
                    }
                    span {
                        class: "rinchmon-process-ended",
                        "data-ended": {move || flag(ended.get())},
                        "ended"
                    }
                    button {
                        class: "rinchmon-process-close", title: "Close (Esc)", "aria-label": "Close",
                        onclick: move || open.close(),
                        "✕"
                    }
                }
                {failure}
                Tabs { class: "rinchmon-detail-tabs", default_value: "history",
                    TabsList {
                        Tab { value: "history", onclick: move || section.set(Section::History), "History" }
                        Tab { value: "memory", onclick: move || section.set(Section::Memory), "Memory" }
                        Tab { value: "files", onclick: move || section.set(Section::Files), "Files and sockets" }
                        Tab { value: "threads", onclick: move || section.set(Section::Threads), "Threads" }
                        Tab { value: "environment", onclick: move || section.set(Section::Environment), "Environment" }
                        Tab { value: "limits", onclick: move || section.set(Section::Limits), "Limits" }
                    }
                    TabsPanel { value: "history", class: "rinchmon-detail-panel",
                        {history::graphs(__scope, data, current)}
                    }
                    TabsPanel { value: "memory", class: "rinchmon-detail-panel", {sections::memory(__scope, view)} }
                    TabsPanel { value: "files", class: "rinchmon-detail-panel", {sections::files(__scope, view)} }
                    TabsPanel { value: "threads", class: "rinchmon-detail-panel", {sections::threads(__scope, view)} }
                    TabsPanel { value: "environment", class: "rinchmon-detail-panel", {sections::environment(__scope, view)} }
                    TabsPanel { value: "limits", class: "rinchmon-detail-panel", {sections::limits(__scope, view)} }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Opening, Title};

    #[test]
    fn the_title_names_the_process_and_its_pid() {
        let open = Opening {
            process: (4_242, 77),
            label: "firefox".to_owned(),
            app: "Firefox".to_owned(),
        };
        assert_eq!(Title(Some(&open)).to_string(), "firefox · pid 4242");
        assert_eq!(Title(None).to_string(), "");
    }
}
