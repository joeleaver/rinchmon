use std::path::Path;

use super::*;

/// The two header lines the kernel writes first.
const HEADER: &str = "Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
";

fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

#[test]
fn reads_real_interfaces() {
    let mut reader = NetReader::new(&fixture("desktop-32-threads"));
    let interfaces = reader.sample().unwrap();
    let described: Vec<_> = interfaces
        .iter()
        .map(|i| (i.stat.name.as_str(), i.kind, i.state, i.is_up()))
        .collect();
    assert_eq!(
        described,
        [
            ("lo", NetKind::Loopback, Some(OperState::Unknown), true),
            ("eno1", NetKind::Physical, Some(OperState::Up), true),
            ("wlp10s0", NetKind::Physical, Some(OperState::Up), true),
            ("lxcbr0", NetKind::Virtual, Some(OperState::Down), false),
            (
                "br-0f9292ae80af",
                NetKind::Virtual,
                Some(OperState::Down),
                false
            ),
            ("docker0", NetKind::Virtual, Some(OperState::Up), true),
            ("veth8f36db8", NetKind::Virtual, Some(OperState::Up), true),
        ]
    );
    assert_eq!(interfaces[0].ifindex, Some(1), "loopback is always 1");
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

/// A tree with the given `/proc/net/dev` and sysfs files.
fn tree(net_dev: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("proc/net")).unwrap();
    std::fs::write(
        root.path().join("proc/net/dev"),
        format!("{HEADER}{net_dev}"),
    )
    .unwrap();
    for (path, contents) in files {
        let path = root.path().join("sys/class/net").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    root
}

const ONE: &str = "wg0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n";

#[test]
fn state_is_read_every_sample() {
    let root = tree(
        ONE,
        &[("wg0/type", "65534\n"), ("wg0/operstate", "dormant\n")],
    );
    let mut reader = NetReader::new(&Source::at(root.path()));
    let wg = &reader.sample().unwrap()[0];
    assert_eq!(wg.kind, NetKind::Virtual);
    assert_eq!(wg.state, Some(OperState::Dormant));
    assert!(!wg.is_up());

    let state = root.path().join("sys/class/net/wg0/operstate");
    std::fs::write(&state, "lowerlayerdown\n").unwrap();
    assert_eq!(
        reader.sample().unwrap()[0].state,
        Some(OperState::LowerLayerDown)
    );
    std::fs::remove_file(&state).unwrap();
    assert_eq!(reader.sample().unwrap()[0].state, None, "gone since");
    std::fs::write(&state, "sideways\n").unwrap();
    assert!(matches!(reader.sample(), Err(ProbeError::Parse { .. })));
}

#[test]
fn a_new_interface_is_described_and_the_rest_kept() {
    let root = tree(ONE, &[("wg0/device/uevent", "\n")]);
    let mut reader = NetReader::new(&Source::at(root.path()));
    assert_eq!(reader.sample().unwrap()[0].kind, NetKind::Physical);
    std::fs::remove_dir_all(root.path().join("sys/class/net/wg0/device")).unwrap();
    std::fs::write(
        root.path().join("proc/net/dev"),
        format!("{HEADER}tun0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n{ONE}"),
    )
    .unwrap();
    let interfaces = reader.sample().unwrap();
    assert_eq!(interfaces[0].stat.name, "tun0");
    assert_eq!(interfaces[0].kind, NetKind::Virtual);
    assert_eq!(interfaces[1].kind, NetKind::Physical, "looked up once");
}

#[test]
fn a_missing_net_dev_is_a_read_error() {
    let root = tempfile::tempdir().unwrap();
    let mut reader = NetReader::new(&Source::at(root.path()));
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
}

#[test]
fn an_interface_made_again_is_described_again() {
    let root = tree(ONE, &[("wg0/ifindex", "7\n"), ("wg0/device/uevent", "\n")]);
    let mut reader = NetReader::new(&Source::at(root.path()));
    let wg = &reader.sample().unwrap()[0];
    assert_eq!((wg.ifindex, wg.kind), (Some(7), NetKind::Physical));

    let dir = root.path().join("sys/class/net/wg0");
    std::fs::remove_dir_all(dir.join("device")).unwrap();
    assert_eq!(
        reader.sample().unwrap()[0].kind,
        NetKind::Physical,
        "same index"
    );
    std::fs::write(dir.join("ifindex"), "9\n").unwrap();
    let wg = &reader.sample().unwrap()[0];
    assert_eq!((wg.ifindex, wg.kind), (Some(9), NetKind::Virtual));
    assert_eq!(wg.stat.counters.rx_bytes, 1, "counters kept");
}
