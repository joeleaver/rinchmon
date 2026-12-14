//! Ending a process tree from a row's menu: a process and every process
//! under it, or every process an app groups.
//!
//! The menu reads the tree when it opens, to offer End tree and Kill tree
//! only where there is a tree, and to show them unavailable when nothing
//! in it can be signalled. Choosing one reads the tree again and fixes it:
//! the confirmation says how many processes it will signal and how many
//! it leaves alone, and why, and the action acts on that plan
//! ([`rinchmon_probe::act::Actor::end_tree`]), with the children made
//! since. The outcome says how many were signalled, had exited or failed.

use std::fmt::Write as _;

use rinchmon_probe::act::{Assessment, Ending, Scope, TreeOutcome, TreePlan};

use super::{Acting, Named, Request};

/// What a tree is named by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) enum Subject {
    /// A process, and every process under it.
    Process(Named),
    /// An app, by its row's name: every process it groups.
    App(String),
}

impl Subject {
    /// The tree, as a sentence names it after a verb ("End …?").
    fn phrase(&self) -> String {
        match self {
            Self::Process(named) => format!("{} and every process under it", named.title()),
            Self::App(app) => format!("every process of {app}"),
        }
    }

    /// The tree, as an outcome names it ("of …").
    fn short(&self) -> String {
        match self {
            Self::Process(named) => format!("the tree of {}", named.title()),
            Self::App(app) => app.clone(),
        }
    }
}

/// A tree's action, waiting to be confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) struct TreeAsk {
    pub(super) subject: Subject,
    pub(super) ending: Ending,
    /// The tree as it stood when it was asked.
    pub(super) plan: TreePlan,
}

impl TreeAsk {
    /// The dialog's title.
    pub(super) fn title(&self) -> String {
        let verb = match self.ending {
            Ending::End => "End",
            Ending::Kill => "Kill",
        };
        format!("{verb} {}?", self.subject.phrase())
    }

    /// What the dialog says the action will do, a paragraph each.
    pub(super) fn text(&self) -> Vec<String> {
        let assessment = self.plan.assess(self.ending);
        let count = processes(assessment.acted);
        let first = match self.ending {
            Ending::End => format!(
                "It will ask {count} to end (SIGTERM); a program may save its work first, or \
                 ignore the request. Every one is stopped first, so that none can start another \
                 meanwhile, then continued to act on the request."
            ),
            Ending::Kill => format!(
                "It will end {count} at once (SIGKILL), with no chance to save work or clean up. \
                 Every one is stopped first, so that none can start another meanwhile."
            ),
        };
        let mut text = vec![first];
        if !assessment.skipped.is_empty() {
            text.push(skipped(&assessment));
        }
        text.push(
            "Children its processes start in the meantime are found and ended with it, as far as they may be.".to_owned(),
        );
        text
    }
}

/// `count` processes, in words.
fn processes(count: usize) -> String {
    if count == 1 {
        "1 process".to_owned()
    } else {
        format!("{count} processes")
    }
}

/// "was" or "were", for `count` things.
fn were(count: usize) -> &'static str {
    if count == 1 { "was" } else { "were" }
}

/// The processes `assessment` leaves alone, and why, in a sentence.
fn skipped(assessment: &Assessment) -> String {
    let total: usize = assessment.skipped.iter().map(|(_, count)| count).sum();
    let mut text = format!("{} will be left alone: ", processes(total));
    for (at, (skip, count)) in assessment.skipped.iter().enumerate() {
        if at > 0 {
            text.push_str("; ");
        }
        let _ = write!(text, "{skip} ({count})");
    }
    text.push('.');
    text
}

/// Whether ending `plan` with `ending` may be offered; if not, why.
pub(in crate::ui) fn offer(plan: &TreePlan, ending: Ending) -> Result<(), String> {
    let assessment = plan.assess(ending);
    if assessment.acted > 0 {
        return Ok(());
    }
    let reasons: Vec<String> = assessment
        .skipped
        .iter()
        .map(|(skip, _)| skip.to_string())
        .collect();
    Err(format!(
        "Nothing in its tree can be ended: {}.",
        reasons.join("; ")
    ))
}

/// What ending `subject` with `ending` did, and whether to tell it as a
/// failure: anything not signalled for a reason other than having ended,
/// left stopped, or possibly escaped.
fn told(subject: &Subject, ending: Ending, outcome: &TreeOutcome) -> (bool, String) {
    let sig = ending.sig();
    let mut text = format!(
        "Sent {sig} to {} of {}",
        processes(outcome.signalled),
        subject.short()
    );
    if outcome.found_since > 0 {
        let _ = write!(
            text,
            " ({} found since it was confirmed)",
            outcome.found_since
        );
    }
    text.push('.');
    if outcome.exited > 0 {
        let _ = write!(text, " {} had already exited.", processes(outcome.exited));
    }
    for (error, count) in &outcome.failed {
        let _ = write!(text, " {} failed: {error}.", processes(*count));
    }
    for (skip, count) in &outcome.skipped_since {
        let _ = write!(
            text,
            " {} found since {} left alone: {skip}.",
            processes(*count),
            were(*count)
        );
    }
    if outcome.left_stopped > 0 {
        let _ = write!(
            text,
            " {} could not be continued, and {} left stopped.",
            processes(outcome.left_stopped),
            if outcome.left_stopped == 1 {
                "is"
            } else {
                "are"
            }
        );
    }
    if !outcome.settled {
        text.push_str(
            " Processes were still starting or stopping at the end: some may have escaped.",
        );
    }
    let failed = !outcome.failed.is_empty() || outcome.left_stopped > 0 || !outcome.settled;
    (failed, text)
}

impl Acting {
    /// The tree `scope` names, as it stands now; if it cannot be read or
    /// has ended, why.
    pub(in crate::ui) fn plan_tree(self, scope: Scope<'_>) -> Result<TreePlan, String> {
        match self.with_actor(|actor| actor.plan_tree(scope)) {
            Ok(Some(plan)) => Ok(plan),
            Ok(None) => Err("It has ended.".to_owned()),
            Err(why) => Err(format!("The processes {why}.")),
        }
    }

    /// Asks, in the dialog, to confirm ending the tree `scope` names with
    /// `ending`, as it stands now.
    pub(in crate::ui) fn ask_tree(self, subject: Subject, scope: Scope<'_>, ending: Ending) {
        let ready = self
            .plan_tree(scope)
            .and_then(|plan| offer(&plan, ending).map(|()| plan));
        match ready {
            Ok(plan) => self.request.set(Some(Request::Tree(TreeAsk {
                subject,
                ending,
                plan,
            }))),
            Err(why) => self.tell(
                true,
                format!("{} cannot be ended. {why}", capitalised(&subject.short())),
            ),
        }
    }

    /// Ends the tree `ask` planned, and tells the outcome.
    pub(super) fn end_tree(self, ask: &TreeAsk) {
        let ended = self.with_actor(|actor| actor.end_tree(&ask.plan, ask.ending));
        match ended {
            Ok(outcome) => {
                let (failed, text) = told(&ask.subject, ask.ending, &outcome);
                self.tell(failed, text);
            }
            Err(why) => self.tell(
                true,
                format!(
                    "{} was not sent to {}: {why}.",
                    ask.ending.sig(),
                    ask.subject.short()
                ),
            ),
        }
    }
}

/// `text` with its first letter in capitals.
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
