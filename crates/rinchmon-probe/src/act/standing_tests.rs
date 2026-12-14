use super::*;

/// An ordinary user, uid 1000, in session 500, as pid 77.
fn user() -> Credentials {
    Credentials {
        pid: 77,
        uids: Uids {
            real: 1000,
            effective: 1000,
            saved: 1000,
        },
        session: 500,
        cap_kill: false,
        cap_sys_nice: false,
    }
}

/// Root with every capability, in session 1, as pid 78.
fn root() -> Credentials {
    Credentials {
        pid: 78,
        uids: Uids::default(),
        session: 1,
        cap_kill: true,
        cap_sys_nice: true,
    }
}

/// A sleeping, single-threaded process of `uid` that handles no signal,
/// nice 0, in session 900, with the default
/// `RLIMIT_NICE` of 0.
fn process(uid: u32) -> Target {
    Target {
        pid: 4321,
        state: ProcessState::Sleeping,
        kernel_thread: false,
        session: 900,
        threads: 1,
        caught: 0,
        uids: Uids {
            real: uid,
            effective: uid,
            saved: uid,
        },
        nice: 0,
        nice_limit: Bound::Value(0),
    }
}

#[test]
fn a_user_may_signal_their_own_process() {
    for sig in Sig::ALL {
        assert_eq!(may_send(&user(), &process(1000), sig), Ok(()));
    }
}

#[test]
fn a_user_may_not_signal_another_users_process() {
    assert_eq!(
        may_send(&user(), &process(0), Sig::Term),
        Err(Refusal::OtherUser { uid: 0 })
    );
}

#[test]
fn a_setuid_program_a_user_started_is_theirs_to_signal() {
    // `passwd` run by uid 1000: effective and saved root, real 1000.
    let mut target = process(0);
    target.uids.real = 1000;
    assert_eq!(may_send(&user(), &target, Sig::Kill), Ok(()));
    // One that switched its real id to root but kept the user's as its
    // saved id, likewise (the kernel compares the saved id too).
    let mut target = process(0);
    target.uids.saved = 1000;
    assert_eq!(may_send(&user(), &target, Sig::Kill), Ok(()));
}

#[test]
fn only_the_real_and_saved_ids_count_not_the_effective() {
    let mut target = process(0);
    target.uids.effective = 1000;
    assert_eq!(
        may_send(&user(), &target, Sig::Term),
        Err(Refusal::OtherUser { uid: 0 })
    );
}

#[test]
fn cap_kill_reaches_every_user() {
    assert_eq!(may_send(&root(), &process(1000), Sig::Kill), Ok(()));
    let mut me = user();
    me.cap_kill = true;
    assert_eq!(may_send(&me, &process(0), Sig::Term), Ok(()));
}

#[test]
fn continue_reaches_any_process_of_the_same_session() {
    let mut target = process(0);
    target.session = 500;
    assert_eq!(may_send(&user(), &target, Sig::Cont), Ok(()));
    assert_eq!(
        may_send(&user(), &target, Sig::Stop),
        Err(Refusal::OtherUser { uid: 0 })
    );
    // Sessions this namespace cannot see are all numbered 0: not the same.
    let mut me = user();
    me.session = 0;
    target.session = 0;
    assert_eq!(
        may_send(&me, &target, Sig::Cont),
        Err(Refusal::OtherUser { uid: 0 })
    );
}

#[test]
fn kernel_threads_and_ended_processes_take_no_signal() {
    let mut thread = process(0);
    thread.kernel_thread = true;
    assert_eq!(
        may_send(&root(), &thread, Sig::Kill),
        Err(Refusal::KernelThread)
    );
    let mut zombie = process(1000);
    zombie.state = ProcessState::Zombie;
    assert_eq!(may_send(&user(), &zombie, Sig::Term), Err(Refusal::Ended));
    assert_eq!(priority(&user(), &zombie), Err(Refusal::Ended));
    // Its main thread ended, another still runs: it is alive.
    zombie.threads = 2;
    assert_eq!(may_send(&user(), &zombie, Sig::Term), Ok(()));
    assert!(priority(&user(), &zombie).is_ok());
    let mut dead = process(1000);
    dead.state = ProcessState::Dead;
    dead.threads = 2;
    assert_eq!(may_send(&user(), &dead, Sig::Term), Err(Refusal::Ended));
}

#[test]
fn the_first_process_takes_only_the_signals_it_handles() {
    let mut init = process(0);
    init.pid = 1;
    // It handles SIGTERM (15) and SIGHUP (1).
    init.caught = (1 << 14) | 1;
    assert_eq!(may_send(&root(), &init, Sig::Term), Ok(()));
    assert_eq!(may_send(&root(), &init, Sig::Hup), Ok(()));
    for sig in [Sig::Kill, Sig::Stop, Sig::Int, Sig::Usr1] {
        assert_eq!(
            may_send(&root(), &init, sig),
            Err(Refusal::FirstProcess),
            "{sig}"
        );
    }
    // Any other pid takes what it does not handle: its default action.
    let mut other = init;
    other.pid = 2;
    assert_eq!(may_send(&root(), &other, Sig::Int), Ok(()));
    // In a user's own pid namespace (a sandbox), init is the user's.
    let mut theirs = process(1000);
    theirs.pid = 1;
    assert_eq!(
        may_send(&user(), &theirs, Sig::Kill),
        Err(Refusal::FirstProcess)
    );
}

#[test]
fn rinchmon_is_never_offered_a_signal_that_stops_it() {
    let mut me = process(1000);
    me.pid = user().pid;
    for sig in Sig::ALL {
        let expected = if sig.effect() == Effect::Stops {
            Err(Refusal::Itself)
        } else {
            Ok(())
        };
        assert_eq!(may_send(&user(), &me, sig), expected, "{sig}");
    }
}

#[test]
fn a_user_may_only_lower_their_own_process_by_default() {
    let priority = priority(&user(), &process(1000)).expect("their own");
    assert_eq!(
        priority,
        Priority {
            current: 0,
            most_favoured: 0
        }
    );
    assert!(!priority.may_raise());
    assert_eq!(priority.values().count(), 20);
}

#[test]
fn rlimit_nice_lets_a_user_raise_it_that_far() {
    let mut target = process(1000);
    target.nice = 10;
    // A limit of 25 allows nice -5 (`20 - 25`).
    target.nice_limit = Bound::Value(25);
    let priority = priority(&user(), &target).expect("their own");
    assert_eq!(priority.most_favoured, -5);
    assert!(priority.may_raise());
    // A limit below what it has (20 - 15 = 5 < 10) raises it to 5.
    target.nice_limit = Bound::Value(15);
    assert_eq!(priority_of(&target), 5);
    // A limit past 40, or none, allows the whole range.
    target.nice_limit = Bound::Value(99);
    assert_eq!(priority_of(&target), NICE_MIN);
    target.nice_limit = Bound::Unlimited;
    assert_eq!(priority_of(&target), NICE_MIN);
}

fn priority_of(target: &Target) -> i8 {
    priority(&user(), target).expect("their own").most_favoured
}

#[test]
fn a_process_already_raised_is_offered_from_where_it_is() {
    let mut target = process(1000);
    target.nice = -5;
    let priority = priority(&user(), &target).expect("their own");
    assert_eq!(priority.most_favoured, -5);
    assert!(!priority.may_raise());
}

#[test]
fn priority_compares_the_targets_real_and_effective_ids_with_mine_effective() {
    let mut target = process(0);
    target.uids.effective = 1000;
    assert!(priority(&user(), &target).is_ok());
    // The saved id does not count here, unlike for signals.
    let mut target = process(0);
    target.uids.saved = 1000;
    assert_eq!(
        priority(&user(), &target),
        Err(Refusal::OtherUser { uid: 0 })
    );
}

#[test]
fn cap_sys_nice_allows_the_whole_range_on_anyone() {
    let priority = priority(&root(), &process(1000)).expect("capable");
    assert_eq!(priority.most_favoured, NICE_MIN);
    let mut thread = process(0);
    thread.kernel_thread = true;
    assert!(super::priority(&root(), &thread).is_ok());
}

#[test]
fn refusals_say_why() {
    assert_eq!(
        Refusal::OtherUser { uid: 0 }.to_string(),
        "It belongs to another user (uid 0)."
    );
}
