use std::time::{Duration, Instant};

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

fn engine<'a>(usage: &'a Usage, class: &str) -> &'a Engine {
    usage
        .engines
        .iter()
        .find(|e| e.class == class)
        .unwrap_or_else(|| panic!("no {class} engine"))
}

#[test]
fn an_i915_client_is_read_in_nanoseconds() {
    let mut usage = Usage::default();
    parse_fdinfo(&i915(41, 9_012_345_678, 120_000_000), &mut usage);

    assert_eq!(usage.client_id, Some(41));
    let classes: Vec<&str> = usage.engines.iter().map(|e| e.class.as_str()).collect();
    assert_eq!(classes, ["render", "copy", "video", "video-enhance"]);
    let render = engine(&usage, "render");
    assert_eq!(
        (render.time, render.cycles, render.capacity, render.total),
        (Some(9_012_345_678), None, 1, None)
    );
    let video = engine(&usage, "video");
    assert_eq!((video.time, video.capacity), (Some(120_000_000), 2));
}

#[test]
fn an_xe_client_is_read_in_cycles() {
    // xe writes cycles and the GPU's cycles, and a capacity only above 1
    // (`xe_drm_client.c`).
    let text = "drm-driver:\txe\ndrm-client-id:\t7\n\
                drm-cycles-rcs:\t1500\ndrm-total-cycles-rcs:\t10000\n\
                drm-cycles-ccs:\t800\ndrm-total-cycles-ccs:\t10000\n\
                drm-engine-capacity-ccs:\t4\n";
    let mut usage = Usage::default();
    parse_fdinfo(text, &mut usage);

    assert_eq!(usage.client_id, Some(7));
    let rcs = engine(&usage, "rcs");
    assert_eq!(
        (rcs.time, rcs.cycles, rcs.capacity, rcs.total),
        (None, Some(1500), 1, Some(10_000))
    );
    let ccs = engine(&usage, "ccs");
    assert_eq!(
        (ccs.cycles, ccs.capacity, ccs.total),
        (Some(800), 4, Some(10_000))
    );
}

#[test]
fn a_read_replaces_the_last() {
    let mut usage = Usage::default();
    parse_fdinfo(&i915(41, 5, 6), &mut usage);
    parse_fdinfo("drm-client-id:\t42\ndrm-engine-render:\t9 ns\n", &mut usage);

    assert_eq!(usage.client_id, Some(42));
    assert_eq!(
        usage.engines.len(),
        1,
        "classes no longer written are dropped"
    );
    assert_eq!(engine(&usage, "render").time, Some(9));

    parse_fdinfo("pos:\t0\n", &mut usage);
    assert_eq!(
        usage,
        Usage::default(),
        "a file with no usage keys has none"
    );
}

#[test]
fn values_that_are_not_numbers_are_skipped() {
    let text = "drm-client-id:\tsoon\ndrm-engine-render:\tbusy\n\
                drm-engine-capacity-copy:\t0\ndrm-engine-copy:\t3 ns\nno colon\n\
                drm-engine-capacity-video:\t99999999999\n";
    let mut usage = Usage::default();
    parse_fdinfo(text, &mut usage);

    assert_eq!(usage.client_id, None);
    assert_eq!(
        usage.engines.len(),
        1,
        "an absurd capacity is no engine of its own"
    );
    let copy = engine(&usage, "copy");
    assert_eq!(
        (copy.time, copy.capacity),
        (Some(3), 1),
        "a capacity of 0 is taken as 1"
    );
}

/// An engine's reading of busy time, in nanoseconds.
fn time(nanos: u64) -> Engine {
    Engine {
        class: "render".to_owned(),
        capacity: 1,
        time: Some(nanos),
        cycles: None,
        total: None,
        seen: true,
    }
}

/// An engine's reading of busy cycles, and of the GPU's.
fn cycles(busy: u64, total: Option<u64>) -> Engine {
    Engine {
        time: None,
        cycles: Some(busy),
        total,
        ..time(0)
    }
}

#[test]
fn a_share_is_busy_time_over_wall_time_or_cycles_over_cycles() {
    let then = Instant::now();
    let at = then + Duration::from_secs(2);

    let nanos = share(&time(1_000), then, &time(500_001_000), at);
    assert_eq!(nanos, Some(0.25));

    let both = share(
        &cycles(100, Some(1_000)),
        then,
        &cycles(400, Some(2_000)),
        at,
    );
    assert_eq!(both, Some(0.3), "cycles take no notice of wall time");
}

#[test]
fn cycles_without_their_total_leave_the_share_to_the_time() {
    // msm and panfrost write busy time and busy cycles, and no total.
    let text = |nanos: u64, cycles: u64| {
        format!(
            "drm-driver:\tmsm\ndrm-client-id:\t3\ndrm-engine-gpu:\t{nanos} ns\n\
             drm-cycles-gpu:\t{cycles}\ndrm-maxfreq-gpu:\t900000000 Hz\n"
        )
    };
    let (mut before, mut now) = (Usage::default(), Usage::default());
    parse_fdinfo(&text(1_000_000_000, 5_000_000), &mut before);
    parse_fdinfo(&text(1_500_000_000, 455_000_000), &mut now);
    let gpu = engine(&now, "gpu");
    assert_eq!(
        (gpu.time, gpu.cycles, gpu.total),
        (Some(1_500_000_000), Some(455_000_000), None)
    );

    let then = Instant::now();
    let at = then + Duration::from_secs(1);
    let share = share(engine(&before, "gpu"), then, gpu, at);
    assert_eq!(
        share,
        Some(0.5),
        "0.5 s busy in a second, not cycles over nanoseconds"
    );
}

#[test]
fn there_is_no_share_without_a_span_to_take_it_over() {
    let then = Instant::now();
    let at = then + Duration::from_secs(1);

    assert_eq!(share(&time(9), then, &time(8), at), None, "went back");
    assert_eq!(share(&time(1), then, &time(2), then), None, "no time");
    assert_eq!(share(&time(1), at, &time(2), then), None, "time went back");
    let still = share(&cycles(1, Some(5)), then, &cycles(2, Some(5)), at);
    assert_eq!(still, None, "no cycles passed");
    let mixed = share(&time(1), then, &cycles(2, Some(5)), at);
    assert_eq!(mixed, None, "no unit is in both reads");
    let alone = share(&cycles(1, None), then, &cycles(2, None), at);
    assert_eq!(alone, None, "cycles with no total and no time");
}

#[test]
fn a_scan_finds_the_drm_files_of_every_process() {
    let mut clients = Clients::new(&intel_laptop());
    clients.reset(2);
    clients.sample(Instant::now(), &[true, true], card_of);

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
    clients.sample(Instant::now(), &[true, true], card_of);

    assert_eq!(clients.busy(0), None, "not 0%: no share was taken");
    assert_eq!(clients.busy(1), None, "nouveau's write none");
    assert_eq!(clients.cards[0].writes, Some(true));
}

#[test]
fn the_clients_of_a_card_whose_driver_writes_no_usage_are_left_alone() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[false, true], card_of);
    assert_eq!(
        clients.cards[1].writes,
        Some(false),
        "nouveau's client wrote none"
    );

    std::fs::remove_file(dir.path().join("proc/3300/fdinfo/9")).expect("a removed file");
    clients.sample(start + Duration::from_secs(1), &[false, true], card_of);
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
    clients.sample(start + SCAN_EVERY, &[false, true], card_of);
    assert!(clients.files.iter().all(|c| c.pid != 4400));

    clients.reset(2);
    clients.sample(start + SCAN_EVERY * 2, &[false, true], card_of);
    assert!(
        clients.files.iter().any(|c| c.pid == 4400),
        "found again once the cards are"
    );
}

#[test]
fn a_twin_descriptor_without_an_earlier_read_does_not_hide_one_with_one() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let mut clients = Clients::new(&source);
    clients.reset(2);
    let start = Instant::now();
    clients.sample(start, &[true, false], card_of);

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
    clients.sample(start + Duration::from_secs(1), &[true, false], card_of);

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
    clients.sample(start, &[true, true], card_of);

    // Over a second: client 41 rendered 0.5 s and decoded 1 s on two video
    // engines; Firefox rendered 0.25 s. Client 41 is counted once, though
    // two descriptors share it.
    advance(
        &dir,
        (9_512_345_678, 1_120_000_000),
        (3_750_000_000, 800_000_000),
    );
    clients.sample(start + Duration::from_secs(1), &[true, true], card_of);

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
    clients.sample(start, &[true, true], card_of);

    advance(&dir, (9_212_345_678, 120_000_000), (0, 0));
    std::fs::remove_dir_all(dir.path().join("proc/2100")).expect("Firefox ended");
    clients.sample(start + Duration::from_secs(1), &[true, true], card_of);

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
    clients.sample(start, &[true, true], card_of);

    // Firefox closed client 57 and opened client 58 on the same number: its
    // counters start again and say nothing of the last second.
    advance(&dir, (9_012_345_678, 120_000_000), (0, 0));
    write(&dir, "proc/2100/fdinfo/40", &i915(58, 900_000_000, 0));
    clients.sample(start + Duration::from_secs(1), &[true, true], card_of);
    assert_eq!(clients.busy(0), Some(0.0));

    write(&dir, "proc/2100/fdinfo/40", &i915(58, 1_400_000_000, 0));
    clients.sample(start + Duration::from_secs(2), &[true, true], card_of);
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
    clients.sample(start, &[true, false], card_of);
    std::fs::remove_file(dir.path().join("proc/3300/fdinfo/9")).expect("a removed file");

    clients.sample(start + Duration::from_secs(1), &[true, false], card_of);
    assert!(
        clients.files.iter().any(|c| c.pid == 3300),
        "an unread client is not found gone"
    );

    // Woken, its first read has nothing before it: the reads taken while it
    // was left alone were forgotten.
    clients.sample(start + Duration::from_secs(2), &[false, true], card_of);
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
    clients.sample(start, &[true, true], card_of);

    std::fs::create_dir_all(dir.path().join("proc/4400/fd")).expect("a directory");
    std::os::unix::fs::symlink("/dev/dri/renderD128", dir.path().join("proc/4400/fd/5"))
        .expect("a link");
    write(&dir, "proc/4400/fdinfo/5", &i915(70, 0, 0));
    let count = clients.files.len();

    clients.sample(start + Duration::from_secs(1), &[true, true], card_of);
    assert_eq!(clients.files.len(), count, "not before a scan is due");

    clients.sample(start + SCAN_EVERY, &[true, true], card_of);
    assert_eq!(clients.files.len(), count + 1);
    assert!(clients.files.iter().any(|c| (c.pid, c.fd) == (4400, 5)));
}

#[test]
fn a_reset_forgets_every_client() {
    let mut clients = Clients::new(&intel_laptop());
    clients.reset(2);
    clients.sample(Instant::now(), &[true, true], card_of);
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
    clients.sample(Instant::now(), &[true], card_of);

    assert!(clients.files.is_empty());
    assert_eq!(clients.busy(0), None);
}
