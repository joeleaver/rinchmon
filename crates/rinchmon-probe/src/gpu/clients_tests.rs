use std::time::{Duration, Instant};

use super::Want::{Hold, Read, Skip};
use super::*;
use crate::test_support::{copy_fixture, intel_laptop, write};

/// The laptop's cards: the iGPU is card 0, the sleeping dGPU card 1.
fn card_of(node: &str) -> Option<usize> {
    match node {
        "card0" | "renderD128" => Some(0),
        "card1" | "renderD129" => Some(1),
        _ => None,
    }
}

/// The `fdinfo` of an i915 client, as `drm-usage-stats.rst` lays it out.
fn i915(client: u64, render: u64, video: u64) -> String {
    format!(
        "pos:\t0\nflags:\t02100002\ndrm-driver:\ti915\ndrm-client-id:\t{client}\n\
         drm-pdev:\t0000:00:02.0\ndrm-total-system0:\t52 MiB\n\
         drm-engine-render:\t{render} ns\ndrm-engine-copy:\t0 ns\n\
         drm-engine-video:\t{video} ns\ndrm-engine-capacity-video:\t2\n\
         drm-engine-video-enhance:\t0 ns\n"
    )
}

#[test]
fn a_scan_finds_the_drm_files_of_every_process() {
    let mut clients = Clients::new(&intel_laptop());
    clients.reset(2);
    clients.sample(Instant::now(), &[Read, Read], card_of);

    let mut found: Vec<(u32, u32, usize)> = clients
        .files
        .iter()
        .map(|c| (c.pid, c.fd, c.card))
        .collect();
    found.sort_unstable();
    // Not `/dev/null` or a socket.
    let expected = [
        (1200, 13, 0),
        (1200, 14, 0),
        (1200, 15, 0),
        (2100, 40, 0),
        (3300, 9, 1),
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_first_sample_has_nothing_to_take_a_share_against() {
    let mut clients = Clients::new(&intel_laptop());
    clients.reset(2);
    clients.sample(Instant::now(), &[Read, Read], card_of);

    assert_eq!(clients.busy(0), None, "not 0%: no share was taken");
    assert_eq!(clients.busy(1), None, "nouveau's write none");
    assert!(clients.cards[0].writes);
}

#[test]
fn the_clients_of_a_card_whose_driver_writes_no_usage_are_left_alone() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Skip, Read], card_of);
    assert!(
        !clients.cards[1].writes && clients.cards[1].silent_until.is_some(),
        "nouveau's client wrote none at the scan"
    );

    std::fs::remove_file(dir.path().join("proc/3300/fdinfo/9")).expect("a removed file");
    clients.sample(start + Duration::from_secs(1), &[Skip, Read], card_of);
    assert!(
        clients.files.iter().any(|c| c.pid == 3300),
        "not read again, so not found gone"
    );
    assert_eq!(clients.busy(1), None);

    // A scan is not even made for it.
    std::fs::create_dir_all(dir.path().join("proc/4400/fd")).expect("a directory");
    std::os::unix::fs::symlink("/dev/dri/renderD129", dir.path().join("proc/4400/fd/5"))
        .expect("a link");
    write(&dir, "proc/4400/fdinfo/5", "pos:\t0\nflags:\t02100002\n");
    clients.sample(start + SCAN_EVERY, &[Skip, Read], card_of);
    assert!(clients.files.iter().all(|c| c.pid != 4400));

    clients.sample(start + SILENT_FOR, &[Skip, Read], card_of);
    assert!(
        clients.files.iter().any(|c| c.pid == 4400),
        "looked for again once it has been silent a while"
    );

    clients.reset(2);
    clients.sample(start + SILENT_FOR, &[Skip, Read], card_of);
    assert!(
        clients.files.iter().any(|c| c.pid == 4400),
        "and once the cards are found again"
    );
}

/// Gives the laptop's dGPU (card 1) a second client, 70, in process 4400,
/// which writes engine usage.
fn second_dgpu_client(dir: &tempfile::TempDir, render: u64) {
    std::fs::create_dir_all(dir.path().join("proc/4400/fd")).expect("a directory");
    let link = dir.path().join("proc/4400/fd/5");
    // `is_symlink`, not `exists`: the link's target is this test's made-up
    // device node, which a machine without that node doesn't have, and
    // `exists` follows the link.
    if !link.is_symlink() {
        std::os::unix::fs::symlink("/dev/dri/renderD129", link).expect("a link");
    }
    write(dir, "proc/4400/fdinfo/5", &i915(70, render, 0));
}

#[test]
fn a_client_without_usage_does_not_silence_a_card_whose_others_write_it() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    second_dgpu_client(&dir, 1_000_000_000);
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Skip, Read], card_of);
    assert!(clients.cards[1].writes, "client 70 wrote usage");
    assert_eq!(clients.cards[1].silent_until, None);

    second_dgpu_client(&dir, 1_250_000_000);
    clients.sample(start + Duration::from_secs(1), &[Skip, Read], card_of);
    assert_eq!(clients.busy(1), Some(0.25));
}

#[test]
fn held_clients_are_not_read_and_the_next_share_spans_the_hold() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    second_dgpu_client(&dir, 1_000_000_000);
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Skip, Read], card_of);

    // Gone while held: not read, so not found gone.
    std::fs::remove_file(dir.path().join("proc/3300/fdinfo/9")).expect("a removed file");
    second_dgpu_client(&dir, 2_000_000_000);
    clients.sample(start + Duration::from_secs(5), &[Skip, Hold], card_of);
    assert!(clients.files.iter().any(|c| c.pid == 3300), "not read");
    assert_eq!(clients.busy(1), None, "nothing taken yet");

    clients.sample(start + Duration::from_secs(10), &[Skip, Read], card_of);
    assert_eq!(
        clients.busy(1),
        Some(0.1),
        "1 s of work over the 10 s since"
    );
    assert!(clients.files.iter().all(|c| c.pid != 3300));
}

#[test]
fn a_pair_with_no_share_to_take_gives_no_busy_share() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    second_dgpu_client(&dir, 5_000_000_000);
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    let render = "drm-driver:\ti915\ndrm-client-id:\t70\ndrm-engine-render:\t5000000000 ns\n";
    write(&dir, "proc/4400/fdinfo/5", render);
    clients.sample(start, &[Skip, Read], card_of);
    // The counter went back (the client's context was reset).
    let render = "drm-driver:\ti915\ndrm-client-id:\t70\ndrm-engine-render:\t1000 ns\n";
    write(&dir, "proc/4400/fdinfo/5", render);
    clients.sample(start + Duration::from_secs(1), &[Skip, Read], card_of);
    assert_eq!(clients.busy(1), None, "not 0%");
}

#[test]
fn a_twin_descriptor_without_an_earlier_read_does_not_hide_one_with_one() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Read, Skip], card_of);

    // Client 41's first descriptor in the list has lost its earlier read
    // (as one found by a later scan would have none); its twin keeps one.
    let first = clients
        .files
        .iter()
        .position(|c| c.pid == 1200 && c.fd != 13)
        .expect("client 41");
    clients.files[first].forget();
    advance(
        &dir,
        (9_512_345_678, 120_000_000),
        (3_500_000_000, 800_000_000),
    );
    clients.sample(start + Duration::from_secs(1), &[Read, Skip], card_of);

    assert_eq!(
        clients.busy(0),
        Some(0.5),
        "client 41 rendered 0.5 s, counted once"
    );
}

/// The laptop with its i915 clients' counters moved on: client 41 (two
/// descriptors) and Firefox's client 57.
fn advance(dir: &tempfile::TempDir, client_41: (u64, u64), client_57: (u64, u64)) {
    for fd in ["1200/fdinfo/14", "1200/fdinfo/15"] {
        write(
            dir,
            &format!("proc/{fd}"),
            &i915(41, client_41.0, client_41.1),
        );
    }
    write(
        dir,
        "proc/2100/fdinfo/40",
        &i915(57, client_57.0, client_57.1),
    );
}

#[test]
fn a_cards_busy_share_is_its_busiest_class_summed_over_its_clients() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Read, Read], card_of);

    // Over a second: client 41 rendered 0.5 s and decoded 1 s on two video
    // engines; Firefox rendered 0.25 s. Client 41 is counted once, though
    // two descriptors share it.
    advance(
        &dir,
        (9_512_345_678, 1_120_000_000),
        (3_750_000_000, 800_000_000),
    );
    clients.sample(start + Duration::from_secs(1), &[Read, Read], card_of);

    assert_eq!(
        clients.busy(0),
        Some(0.75),
        "render: 0.5 + 0.25; video: 1 / 2"
    );
    assert_eq!(clients.busy(1), None);
}

#[test]
fn a_client_that_ends_is_dropped() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Read, Read], card_of);

    advance(&dir, (9_212_345_678, 120_000_000), (0, 0));
    std::fs::remove_dir_all(dir.path().join("proc/2100")).expect("Firefox ended");
    clients.sample(start + Duration::from_secs(1), &[Read, Read], card_of);

    assert!(clients.files.iter().all(|c| c.pid != 2100));
    let busy = clients.busy(0).expect("a share");
    assert!(
        (busy - 0.2).abs() < 1e-6,
        "client 41 alone rendered 0.2 s: {busy}"
    );
}

#[test]
fn a_descriptor_reused_by_another_client_starts_afresh() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Read, Read], card_of);

    // Firefox closed client 57 and opened client 58 on the same number: its
    // counters start again and say nothing of the last second.
    advance(&dir, (9_012_345_678, 120_000_000), (0, 0));
    write(&dir, "proc/2100/fdinfo/40", &i915(58, 900_000_000, 0));
    clients.sample(start + Duration::from_secs(1), &[Read, Read], card_of);
    assert_eq!(clients.busy(0), Some(0.0));

    write(&dir, "proc/2100/fdinfo/40", &i915(58, 1_400_000_000, 0));
    clients.sample(start + Duration::from_secs(2), &[Read, Read], card_of);
    assert_eq!(
        clients.busy(0),
        Some(0.5),
        "the new client counts from its second read"
    );
}

#[test]
fn the_clients_of_a_card_that_is_not_wanted_are_not_read() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Read, Skip], card_of);
    std::fs::remove_file(dir.path().join("proc/3300/fdinfo/9")).expect("a removed file");

    clients.sample(start + Duration::from_secs(1), &[Read, Skip], card_of);
    assert!(
        clients.files.iter().any(|c| c.pid == 3300),
        "an unread client is not found gone"
    );

    // Woken, its first read has nothing before it: the reads taken while it
    // was left alone were forgotten.
    clients.sample(start + Duration::from_secs(2), &[Skip, Read], card_of);
    assert!(clients.files.iter().all(|c| c.pid != 3300));
    let client_41 = clients
        .files
        .iter()
        .find(|c| c.fd == 14)
        .expect("client 41");
    assert!(client_41.last_two().1.is_none());
}

#[test]
fn new_clients_are_found_at_the_next_scan() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Read, Read], card_of);

    std::fs::create_dir_all(dir.path().join("proc/4400/fd")).expect("a directory");
    std::os::unix::fs::symlink("/dev/dri/renderD128", dir.path().join("proc/4400/fd/5"))
        .expect("a link");
    write(&dir, "proc/4400/fdinfo/5", &i915(70, 0, 0));
    let count = clients.files.len();

    clients.sample(start + Duration::from_secs(1), &[Read, Read], card_of);
    assert_eq!(clients.files.len(), count, "not before a scan is due");

    clients.sample(start + SCAN_EVERY, &[Read, Read], card_of);
    assert_eq!(clients.files.len(), count + 1);
    assert!(clients.files.iter().any(|c| (c.pid, c.fd) == (4400, 5)));
}

#[test]
fn a_reset_forgets_every_client() {
    let mut clients = Clients::new(&intel_laptop());
    clients.reset(2);
    clients.sample(Instant::now(), &[Read, Read], card_of);
    clients.reset(1);

    assert!(clients.files.is_empty());
    assert_eq!(clients.busy(0), None);
    assert_eq!(clients.busy(1), None, "a card past the end has no share");
}

#[test]
fn a_system_without_a_proc_listing_has_no_clients() {
    let (_dir, source) = crate::test_support::scratch();
    let mut clients = Clients::new(&source);
    clients.reset(1);
    clients.sample(Instant::now(), &[Read], card_of);

    assert!(clients.files.is_empty());
    assert_eq!(clients.busy(0), None);
}

#[test]
fn only_a_card_whose_clients_were_read_counts_as_read() {
    // Only reading a client's `fdinfo` can take the card's runtime-PM
    // reference, and only that read starts the wait for the next.
    let mut clients = Clients::new(&intel_laptop());
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[Read, Read], card_of);
    assert!(clients.read(0));
    assert!(
        clients.read(1),
        "nouveau's client, read once to learn it is silent"
    );

    clients.sample(start + Duration::from_secs(1), &[Hold, Read], card_of);
    assert!(!clients.read(0), "held");
    assert!(!clients.read(1), "silent: its clients were left alone");
}

#[test]
fn a_card_with_no_clients_has_none_read() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    std::fs::remove_dir_all(dir.path().join("proc/3300")).unwrap();
    let mut clients = Clients::new(&source);
    clients.reset(2);
    clients.sample(Instant::now(), &[Read, Read], card_of);
    assert!(clients.read(0));
    assert!(!clients.read(1), "nothing to read");
}
