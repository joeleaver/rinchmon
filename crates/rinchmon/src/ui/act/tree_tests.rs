use rinchmon_probe::act::{ActError, Skip};

use super::*;

fn sh() -> Subject {
    Subject::Process(Named {
        process: (4242, 1),
        label: "sh".to_owned(),
    })
}

fn outcome() -> TreeOutcome {
    TreeOutcome {
        signalled: 3,
        exited: 0,
        failed: Vec::new(),
        found_since: 0,
        skipped_since: Vec::new(),
        left_stopped: 0,
        settled: true,
    }
}

#[test]
fn a_clean_outcome_is_told_as_done() {
    assert_eq!(
        told(&sh(), Ending::End, &outcome()),
        (
            false,
            "Sent SIGTERM to 3 processes of the tree of sh (pid 4242).".to_owned()
        )
    );
    let app = Subject::App("Firefox".to_owned());
    let one = TreeOutcome {
        signalled: 1,
        exited: 2,
        found_since: 1,
        ..outcome()
    };
    assert_eq!(
        told(&app, Ending::Kill, &one).1,
        "Sent SIGKILL to 1 process of Firefox (1 found since it was confirmed). 2 processes \
         had already exited."
    );
}

#[test]
fn failures_left_stopped_and_escapes_are_told_as_failed() {
    let failed = TreeOutcome {
        failed: vec![(ActError::NotPermitted(1), 2)],
        skipped_since: vec![(Skip::OtherUser { uid: 0 }, 1)],
        ..outcome()
    };
    let (is_failure, text) = told(&sh(), Ending::End, &failed);
    assert!(is_failure);
    assert!(
        text.contains(" 2 processes failed: the system did not permit it"),
        "{text}"
    );
    assert!(
        text.ends_with(" 1 process found since was left alone: another user's processes (uid 0)."),
        "{text}"
    );
    let unsettled = TreeOutcome {
        settled: false,
        ..outcome()
    };
    assert!(told(&sh(), Ending::Kill, &unsettled).0);
    let stopped = TreeOutcome {
        left_stopped: 1,
        ..outcome()
    };
    let (is_failure, text) = told(&sh(), Ending::Kill, &stopped);
    assert!(is_failure && text.contains("1 process could not be continued"));
}

#[test]
fn what_is_left_alone_is_listed_with_counts() {
    let assessment = Assessment {
        acted: 2,
        skipped: vec![(Skip::Itself, 1), (Skip::RunsRinchmon, 2)],
    };
    assert_eq!(
        skipped(&assessment),
        "3 processes will be left alone: rinchmon itself (1); what rinchmon runs in, as ending \
         it would end rinchmon (2)."
    );
}

#[test]
fn subjects_read_in_sentences() {
    assert_eq!(sh().phrase(), "sh (pid 4242) and every process under it");
    assert_eq!(capitalised(&Subject::App("x".to_owned()).short()), "X");
    assert_eq!(capitalised(""), "");
}
