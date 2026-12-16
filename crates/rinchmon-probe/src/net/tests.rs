use std::io::ErrorKind;
use std::time::Duration;

use super::interface::link_speed;
use super::*;
use crate::error::{ProbeError, Unavailable};
use crate::test_support::{desktop, intel_desktop, scratch, vm, write};

/// The two header lines the kernel writes first.
const HEADER: &str = "Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
";

#[test]
fn reads_real_interfaces() {
    let mut reader = NetReader::new(&desktop());
    let interfaces = reader.sample().unwrap();
    let described: Vec<_> = interfaces
        .iter()
        .map(|i| {
            (
                i.stat.name.as_str(),
                i.kind.unwrap(),
                i.state.unwrap(),
                i.is_up(),
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            ("lo", NetKind::Loopback, OperState::Unknown, true),
            ("eno1", NetKind::Physical, OperState::Up, true),
            ("wlp10s0", NetKind::Physical, OperState::Up, true),
            ("lxcbr0", NetKind::Virtual, OperState::Down, false),
            ("br-0f9292ae80af", NetKind::Virtual, OperState::Down, false),
            ("docker0", NetKind::Virtual, OperState::Up, true),
            ("veth8f36db8", NetKind::Virtual, OperState::Up, true),
        ]
    );
    assert_eq!(interfaces[0].ifindex, Ok(1), "loopback is always 1");
    assert!(interfaces.iter().all(|i| i.ifindex.is_ok()));
    let wireless = &interfaces[2].stat.counters;
    assert_eq!(wireless.rx_bytes, 25_560_304_980);
    assert_eq!(wireless.rx_packets, 19_721_040);
    assert_eq!(wireless.rx_drops, 119);
    assert_eq!(wireless.tx_bytes, 8_240_771_293);
    assert_eq!(wireless.tx_packets, 6_089_638);
    assert_eq!(wireless.tx_drops, 4);
    assert_eq!(interfaces[3].stat.counters.tx_drops, 1_310);
}

#[test]
fn rates_come_from_two_samples() {
    let earlier = NetCounters {
        rx_bytes: 1_000,
        tx_bytes: 500,
        rx_packets: 10,
        rx_errors: 1,
        tx_drops: 2,
        ..NetCounters::default()
    };
    let later = NetCounters {
        rx_bytes: 3_000,
        tx_bytes: 600,
        rx_packets: 30,
        rx_errors: 2,
        tx_errors: 1,
        tx_drops: 5,
        ..NetCounters::default()
    };
    let rates = later.rates_since(&earlier, Duration::from_secs(2));
    assert!((rates.rx_bytes_per_sec - 1_000.0).abs() < 1e-9);
    assert!((rates.tx_bytes_per_sec - 50.0).abs() < 1e-9);
    assert!((rates.rx_packets_per_sec - 10.0).abs() < 1e-9);
    assert_eq!(rates.errors, 2);
    assert_eq!(rates.drops, 3);
    assert_eq!(
        NetCounters::default().rates_since(&later, Duration::from_secs(1)),
        NetRates::default(),
        "an interface made again restarts its counts"
    );
}

#[test]
fn a_name_run_into_its_counters_parses() {
    let mut stats = Vec::new();
    parse_net_dev(
        &format!("{HEADER}averyverylongif:12345678901 2 0 0 0 0 0 0 7 8 0 0 0 0 0 0\n"),
        &mut stats,
    )
    .unwrap();
    assert_eq!(stats[0].name, "averyverylongif");
    assert_eq!(stats[0].counters.rx_bytes, 12_345_678_901);
    assert_eq!(stats[0].counters.tx_packets, 8);
}

#[test]
fn a_second_parse_reuses_and_trims_the_list() {
    let line = |name: &str| format!("{name}: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n");
    let mut stats = Vec::new();
    parse_net_dev(&(HEADER.to_owned() + &line("a") + &line("b")), &mut stats).unwrap();
    parse_net_dev(&(HEADER.to_owned() + &line("c")), &mut stats).unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].name, "c");
    assert_eq!(
        stats[0].counters,
        NetCounters {
            rx_bytes: 1,
            rx_packets: 2,
            rx_errors: 3,
            rx_drops: 4,
            tx_bytes: 9,
            tx_packets: 10,
            tx_errors: 11,
            tx_drops: 12,
        }
    );
}

#[test]
fn malformed_lines_are_errors() {
    let mut stats = Vec::new();
    let error = parse_net_dev(&format!("{HEADER}eth0 1 2 3\n"), &mut stats).unwrap_err();
    assert_eq!(error.line, 3);
    let error = parse_net_dev(&format!("{HEADER}lo: 1 2 3 4 5 6 7 8\n"), &mut stats).unwrap_err();
    assert!(error.message.contains("transmit"), "{error}");
    let bad = format!("{HEADER}lo: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 x\n");
    assert!(parse_net_dev(&bad, &mut stats).is_err());
}

#[test]
fn a_name_may_hold_a_bar() {
    let mut stats = Vec::new();
    let text = format!("{HEADER}a|b: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n");
    parse_net_dev(&text, &mut stats).unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].name, "a|b");
}

/// A tree with the given `/proc/net/dev`, a healthy Ethernet-like entry in
/// `/sys/class/net` for each interface in it, then `files` over those; and
/// a reader of it.
fn tree(net_dev: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, NetReader) {
    let (root, source) = scratch();
    write(&root, "proc/net/dev", &format!("{HEADER}{net_dev}"));
    for (index, line) in net_dev.lines().enumerate() {
        let name = line.split_once(':').unwrap().0.trim();
        let dir = format!("sys/class/net/{name}");
        write(&root, &format!("{dir}/type"), "1\n");
        write(
            &root,
            &format!("{dir}/ifindex"),
            &format!("{}\n", index + 2),
        );
        write(&root, &format!("{dir}/operstate"), "up\n");
    }
    for (path, contents) in files {
        write(&root, &format!("sys/class/net/{path}"), contents);
    }
    (root, NetReader::new(&source))
}

const ONE: &str = "wg0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n";
const TWO: &str = "eth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n";
const MALFORMED: Unavailable = Unavailable::Malformed { line: 1 };

#[test]
fn state_is_read_every_sample() {
    let (root, mut reader) = tree(
        ONE,
        &[("wg0/type", "65534\n"), ("wg0/operstate", "dormant\n")],
    );
    let wg = &reader.sample().unwrap()[0];
    assert_eq!(wg.kind, Ok(NetKind::Virtual));
    assert_eq!(wg.state, Ok(OperState::Dormant));
    assert!(!wg.is_up());

    let state = "sys/class/net/wg0/operstate";
    write(&root, state, "lowerlayerdown\n");
    assert_eq!(
        reader.sample().unwrap()[0].state,
        Ok(OperState::LowerLayerDown)
    );
    std::fs::remove_file(root.path().join(state)).unwrap();
    let wg = &reader.sample().unwrap()[0];
    assert_eq!(
        wg.state,
        Err(Unavailable::Unreadable(ErrorKind::NotFound)),
        "gone since"
    );
    assert!(!wg.is_up());
    write(&root, state, "up\n");
    assert_eq!(reader.sample().unwrap()[0].state, Ok(OperState::Up));
}

#[test]
fn a_garbled_interface_is_unavailable_and_the_rest_are_read() {
    let (_root, mut reader) = tree(
        &format!("{ONE}{TWO}"),
        &[("wg0/operstate", "sideways\n"), ("eth0/ifindex", "two\n")],
    );
    let interfaces = reader.sample().unwrap();
    let wg = &interfaces[0];
    assert_eq!((wg.state, wg.ifindex), (Err(MALFORMED), Ok(2)));
    assert_eq!(wg.stat.counters.rx_bytes, 1, "its counters are read");
    let eth = &interfaces[1];
    assert_eq!(
        (eth.state, eth.ifindex),
        (Ok(OperState::Up), Err(MALFORMED))
    );
}

#[test]
fn an_unreadable_type_is_unavailable_and_the_rest_are_read() {
    let (_root, mut reader) = tree(&format!("{ONE}{TWO}"), &[("wg0/type", "loop\n")]);
    let interfaces = reader.sample().unwrap();
    assert_eq!(interfaces[0].kind, Err(MALFORMED));
    assert_eq!(interfaces[0].state, Ok(OperState::Up));
    assert_eq!(interfaces[1].kind, Ok(NetKind::Virtual));
}

#[test]
fn a_new_interface_is_described_and_the_rest_kept() {
    let (root, mut reader) = tree(ONE, &[("wg0/device/uevent", "\n")]);
    assert_eq!(reader.sample().unwrap()[0].kind, Ok(NetKind::Physical));
    std::fs::remove_dir_all(root.path().join("sys/class/net/wg0/device")).unwrap();
    write(
        &root,
        "proc/net/dev",
        &format!("{HEADER}tun0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n{ONE}"),
    );
    write(&root, "sys/class/net/tun0/type", "65534\n");
    let interfaces = reader.sample().unwrap();
    assert_eq!(interfaces[0].stat.name, "tun0");
    assert_eq!(interfaces[0].kind, Ok(NetKind::Virtual));
    assert_eq!(interfaces[1].kind, Ok(NetKind::Physical), "looked up once");
}

#[test]
fn a_missing_net_dev_is_a_read_error() {
    let (_root, source) = scratch();
    let mut reader = NetReader::new(&source);
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
}

#[test]
fn an_interface_made_again_is_described_again() {
    let (root, mut reader) = tree(ONE, &[("wg0/ifindex", "7\n"), ("wg0/device/uevent", "\n")]);
    let wg = &reader.sample().unwrap()[0];
    assert_eq!((wg.ifindex, wg.kind), (Ok(7), Ok(NetKind::Physical)));
    let handle = wg.handle;

    std::fs::remove_dir_all(root.path().join("sys/class/net/wg0/device")).unwrap();
    let wg = &reader.sample().unwrap()[0];
    assert_eq!(
        (wg.kind, wg.handle),
        (Ok(NetKind::Physical), handle),
        "same index"
    );
    write(&root, "sys/class/net/wg0/ifindex", "9\n");
    let wg = &reader.sample().unwrap()[0];
    assert_eq!((wg.ifindex, wg.kind), (Ok(9), Ok(NetKind::Virtual)));
    assert_eq!(wg.stat.counters.rx_bytes, 1, "counters kept");
    assert_ne!(wg.handle, handle, "another interface, so another handle");
}

#[test]
fn an_unreadable_index_is_unavailable_and_a_change_across_it_still_seen() {
    let (root, mut reader) = tree(ONE, &[("wg0/ifindex", "7\n"), ("wg0/device/uevent", "\n")]);
    reader.sample().unwrap();
    let index = "sys/class/net/wg0/ifindex";
    std::fs::remove_file(root.path().join(index)).unwrap();
    let wg = &reader.sample().unwrap()[0];
    assert_eq!(
        wg.ifindex,
        Err(Unavailable::Unreadable(ErrorKind::NotFound)),
        "not the last one read"
    );

    std::fs::remove_dir_all(root.path().join("sys/class/net/wg0/device")).unwrap();
    write(&root, index, "9\n");
    let wg = &reader.sample().unwrap()[0];
    assert_eq!((wg.ifindex, wg.kind), (Ok(9), Ok(NetKind::Virtual)));
}

#[test]
fn real_links_report_their_speed() {
    let mut reader = NetReader::new(&desktop());
    let speeds: Vec<_> = reader
        .sample()
        .unwrap()
        .iter()
        .map(|i| (i.stat.name.as_str(), i.link_speed))
        .collect();
    // The kernel refuses to read loopback's and the wireless card's speed
    // (EINVAL), which a captured tree cannot hold: they have no file here.
    let missing = Some(Err(Unavailable::Unreadable(ErrorKind::NotFound)));
    assert_eq!(
        speeds,
        [
            ("lo", missing),
            ("eno1", Some(Ok(1_000))),
            ("wlp10s0", missing),
            ("lxcbr0", None),
            ("br-0f9292ae80af", None),
            ("docker0", Some(Ok(10_000))),
            ("veth8f36db8", Some(Ok(10_000))),
        ]
    );
}

#[test]
fn a_link_with_no_speed_to_report_has_none() {
    assert_eq!(link_speed(Ok("2500\n")), Some(Ok(2_500)));
    assert_eq!(link_speed(Ok("-1\n")), None, "the link is down");
    assert_eq!(
        link_speed(Err(Unavailable::Unreadable(ErrorKind::InvalidInput))),
        None,
        "the driver cannot say, or the interface is not running"
    );
    assert_eq!(link_speed(Ok("fast\n")), Some(Err(MALFORMED)));
    assert_eq!(link_speed(Ok("99999999999\n")), Some(Err(MALFORMED)));
    let denied = Unavailable::Unreadable(ErrorKind::PermissionDenied);
    assert_eq!(link_speed(Err(denied)), Some(Err(denied)));
}

#[test]
fn speed_is_read_while_up_and_not_while_down() {
    let (root, mut reader) = tree(ONE, &[("wg0/speed", "1000\n")]);
    assert_eq!(reader.sample().unwrap()[0].link_speed, Some(Ok(1_000)));
    write(&root, "sys/class/net/wg0/speed", "2500\n");
    assert_eq!(
        reader.sample().unwrap()[0].link_speed,
        Some(Ok(2_500)),
        "renegotiated"
    );
    write(&root, "sys/class/net/wg0/operstate", "down\n");
    write(&root, "sys/class/net/wg0/speed", "garbled\n");
    assert_eq!(reader.sample().unwrap()[0].link_speed, None, "not read");
}

#[test]
fn links_of_other_machines_report_what_their_drivers_give() {
    let speeds = |source| {
        let mut reader = NetReader::new(&source);
        let interfaces = reader.sample().unwrap();
        interfaces
            .iter()
            .map(|i| (i.stat.name.clone(), i.link_speed))
            .collect::<Vec<_>>()
    };
    let missing = Some(Err(Unavailable::Unreadable(ErrorKind::NotFound)));
    assert_eq!(
        speeds(intel_desktop()),
        [
            ("lo".to_owned(), missing),
            ("enp5s0".to_owned(), Some(Ok(2_500))),
            ("eno1".to_owned(), None),
        ],
        "eno1's link is down, its speed -1"
    );
    assert_eq!(
        speeds(vm()),
        [("lo".to_owned(), missing), ("ens3".to_owned(), None)],
        "virtio_net is up with no speed: -1"
    );
}
