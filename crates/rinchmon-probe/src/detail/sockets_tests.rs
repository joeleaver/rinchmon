use std::net::{IpAddr, Ipv6Addr};

use super::*;

#[test]
fn an_ipv4_line_reads_in_the_machines_byte_order() {
    // A captured line from a little-endian machine.
    let line = " 194: 0100007F:DAA9 0100007F:9FB6 01 00000000:00000000 00:00000000 \
                00000000  1000        0 485591744 1 0000000000000000 20 0 0 10 -1";
    let parsed = parse_inet_line(line, ByteOrder::Little).unwrap();
    assert_eq!(parsed.inode, 485_591_744);
    assert_eq!(parsed.local, "127.0.0.1:55977".parse().unwrap());
    assert_eq!(parsed.remote, "127.0.0.1:40886".parse().unwrap());
    assert_eq!(parsed.state, 1);
    // The same socket on a big-endian machine, which writes each word in
    // network order.
    let line = " 194: 7F000001:DAA9 7F000001:9FB6 01 00000000:00000000 00:00000000 \
                00000000  1000        0 485591744 1 0000000000000000 20 0 0 10 -1";
    let parsed = parse_inet_line(line, ByteOrder::Big).unwrap();
    assert_eq!(parsed.local, "127.0.0.1:55977".parse().unwrap());
}

#[test]
fn an_ipv6_line_reads_each_word_in_the_machines_byte_order() {
    let little = "16037: 00000000000000000000000001000000:BA47 \
                  B80D0120000000000000000010000000:D731 01 00000000:00000000 \
                  00:00000000 00000000  1000        0 485591747 2 0000000000000000 0";
    let parsed = parse_inet_line(little, ByteOrder::Little).unwrap();
    assert_eq!(parsed.local.ip(), IpAddr::V6(Ipv6Addr::LOCALHOST));
    assert_eq!(parsed.local.port(), 0xBA47);
    assert_eq!(
        parsed.remote.ip(),
        "2001:db8::10".parse::<IpAddr>().unwrap()
    );
    let big = little
        .replace(
            "00000000000000000000000001000000",
            "00000000000000000000000000000001",
        )
        .replace(
            "B80D0120000000000000000010000000",
            "20010DB8000000000000000000000010",
        );
    assert_eq!(parse_inet_line(&big, ByteOrder::Big), Some(parsed));
}

#[test]
fn headers_and_odd_lines_are_not_sockets() {
    let header = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when \
                  retrnsmt   uid  timeout inode";
    assert_eq!(parse_inet_line(header, ByteOrder::Little), None);
    assert_eq!(
        parse_inet_line("   0: 0100007F:0050", ByteOrder::Little),
        None
    );
    assert_eq!(
        parse_inet_line(
            "   0: 01007F:0050 00000000:0000 0A 0 0 0 0 0 1",
            ByteOrder::Little
        ),
        None,
        "an address of neither length"
    );
    assert_eq!(
        parse_unix_line("Num       RefCount Protocol Flags    Type St Inode Path"),
        None
    );
    assert_eq!(
        parse_netlink_line("sk               Eth Pid        Groups   Rmem     Wmem"),
        None
    );
}

#[test]
fn unix_lines_give_type_state_and_path() {
    let listening = parse_unix_line(
        "0000000000000000: 00000002 00000000 00010000 0001 01 485591748 /tmp/x/subject.sock",
    )
    .unwrap();
    assert_eq!(listening.inode, 485_591_748);
    assert_eq!(listening.kind, UnixType::Stream);
    assert_eq!(listening.state, SocketState::Listening);
    assert_eq!(listening.path, "/tmp/x/subject.sock");
    let abstract_name =
        parse_unix_line("0000000000000000: 00000002 00000000 00000000 0002 01 9 @rinchmon-fixture")
            .unwrap();
    assert_eq!(abstract_name.kind, UnixType::Datagram);
    assert_eq!(abstract_name.state, SocketState::Unix(1));
    assert_eq!(abstract_name.path, "@rinchmon-fixture");
    let unnamed =
        parse_unix_line("0000000000000000: 00000003 00000000 00000000 0005 03 485591750").unwrap();
    assert_eq!(unnamed.kind, UnixType::SeqPacket);
    assert_eq!(unnamed.state, SocketState::Unix(3));
    assert_eq!(unnamed.path, "");
    let spaced =
        parse_unix_line("0000000000000000: 00000002 00000000 00000000 0001 01 10 /run/a b.sock")
            .unwrap();
    assert_eq!(spaced.path, "/run/a b.sock");
}

#[test]
fn netlink_lines_give_family_and_port() {
    let line = "0000000000000000 15  5000       00000001 0        0        0     2        0        9007    ";
    assert_eq!(
        parse_netlink_line(line),
        Some(NetlinkLine {
            inode: 9007,
            family: 15,
            port: 5000,
        })
    );
}

#[test]
fn protocols_and_states_read_as_words() {
    assert_eq!(Protocol::Tcp6.to_string(), "TCP6");
    assert_eq!(Protocol::Raw(1).to_string(), "raw IP, protocol 1");
    assert_eq!(Protocol::Unix(UnixType::Stream).to_string(), "Unix stream");
    assert_eq!(
        Protocol::Unix(UnixType::Other(9)).to_string(),
        "Unix type 9"
    );
    assert_eq!(Protocol::Netlink(0).to_string(), "netlink route");
    assert_eq!(Protocol::Netlink(15).to_string(), "netlink kobject_uevent");
    assert_eq!(Protocol::Netlink(30).to_string(), "netlink, family 30");
    assert_eq!(SocketState::Tcp(10).to_string(), "listening");
    assert_eq!(SocketState::Tcp(8).to_string(), "close wait");
    assert_eq!(SocketState::Tcp(99).to_string(), "state 99");
    assert_eq!(SocketState::Unix(3).to_string(), "connected");
    assert_eq!(SocketState::Unconnected.to_string(), "unconnected");
    assert_eq!(SocketState::Stateless.to_string(), "");
}
