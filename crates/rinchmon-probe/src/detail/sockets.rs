//! What a socket is, from the tables of `/proc/<pid>/net/`: the sockets of
//! the process's network namespace, by protocol, each named by its inode
//! (`proc(5)`, `/proc/net/*`).
//!
//! A process's `fd/` names a socket only by its inode (`socket:[1234]`);
//! these tables say what it is. Only the sockets asked for are kept, so a
//! table of thousands costs a scan and no more.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

/// The protocol of a socket, by the table it was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    /// TCP over IPv4 (`tcp`).
    Tcp,
    /// TCP over IPv6 (`tcp6`).
    Tcp6,
    /// UDP over IPv4 (`udp`).
    Udp,
    /// UDP over IPv6 (`udp6`).
    Udp6,
    /// A raw IPv4 socket (`raw`), of an IP protocol number.
    Raw(u16),
    /// A raw IPv6 socket (`raw6`), of an IP protocol number.
    Raw6(u16),
    /// A Unix domain socket (`unix`), of a type.
    Unix(UnixType),
    /// A netlink socket (`netlink`), talking to a part of the kernel.
    Netlink(u16),
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Tcp => f.write_str("TCP"),
            Self::Tcp6 => f.write_str("TCP6"),
            Self::Udp => f.write_str("UDP"),
            Self::Udp6 => f.write_str("UDP6"),
            Self::Raw(number) => write!(f, "raw IP, protocol {number}"),
            Self::Raw6(number) => write!(f, "raw IPv6, protocol {number}"),
            Self::Unix(kind) => write!(f, "Unix {kind}"),
            Self::Netlink(family) => match netlink_family(family) {
                Some(name) => write!(f, "netlink {name}"),
                None => write!(f, "netlink, family {family}"),
            },
        }
    }
}

/// A Unix domain socket's type, from `include/linux/net.h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnixType {
    /// `SOCK_STREAM` (1).
    Stream,
    /// `SOCK_DGRAM` (2).
    Datagram,
    /// `SOCK_SEQPACKET` (5).
    SeqPacket,
    /// A type this list does not know, by its number.
    Other(u16),
}

impl UnixType {
    fn from_number(number: u16) -> Self {
        match number {
            1 => Self::Stream,
            2 => Self::Datagram,
            5 => Self::SeqPacket,
            other => Self::Other(other),
        }
    }
}

impl fmt::Display for UnixType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stream => f.write_str("stream"),
            Self::Datagram => f.write_str("datagram"),
            Self::SeqPacket => f.write_str("seqpacket"),
            Self::Other(number) => write!(f, "type {number}"),
        }
    }
}

/// The name of netlink family `family`, as `include/uapi/linux/netlink.h`
/// defines them; `None` for one it does not.
#[must_use]
pub fn netlink_family(family: u16) -> Option<&'static str> {
    Some(match family {
        0 => "route",
        1 => "unused",
        2 => "usersock",
        3 => "firewall",
        4 => "sock_diag",
        5 => "nflog",
        6 => "xfrm",
        7 => "selinux",
        8 => "iscsi",
        9 => "audit",
        10 => "fib_lookup",
        11 => "connector",
        12 => "netfilter",
        13 => "ip6_fw",
        14 => "dnrtmsg",
        15 => "kobject_uevent",
        16 => "generic",
        18 => "scsitransport",
        19 => "ecryptfs",
        20 => "rdma",
        21 => "crypto",
        22 => "smc",
        _ => return None,
    })
}

/// A socket's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SocketState {
    /// A TCP state, by `include/net/tcp_states.h`'s number: 1 established
    /// to 12 new SYN received.
    Tcp(u8),
    /// A UDP or raw socket with a remote end set (`connect`ed: TCP's
    /// established, 1).
    Connected,
    /// A UDP or raw socket with no remote end (TCP's close, 7).
    Unconnected,
    /// A Unix socket listening for connections (`__SO_ACCEPTCON`).
    Listening,
    /// A Unix socket's `socket_state`, from `include/uapi/linux/net.h`: 0
    /// free, 1 unconnected, 2 connecting, 3 connected, 4 disconnecting.
    Unix(u8),
    /// A netlink socket, which has no state.
    Stateless,
}

impl fmt::Display for SocketState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let word = match *self {
            Self::Tcp(number) => match number {
                1 => "established",
                2 => "SYN sent",
                3 => "SYN received",
                4 => "FIN wait 1",
                5 => "FIN wait 2",
                6 => "time wait",
                7 => "closed",
                8 => "close wait",
                9 => "last ACK",
                10 => "listening",
                11 => "closing",
                12 => "new SYN received",
                other => return write!(f, "state {other}"),
            },
            Self::Connected => "connected",
            Self::Unconnected => "unconnected",
            Self::Listening => "listening",
            Self::Unix(number) => match number {
                0 => "free",
                1 => "unconnected",
                2 => "connecting",
                3 => "connected",
                4 => "disconnecting",
                other => return write!(f, "state {other}"),
            },
            Self::Stateless => "",
        };
        f.write_str(word)
    }
}

/// How the kernel writes an address's 32-bit words in the `tcp` and `udp`
/// tables: each as the number its bytes, in network order, make in the
/// machine's own order (`%08X`), so the same address reads differently on
/// a little-endian and a big-endian machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    /// x86, most ARM and RISC-V systems.
    Little,
    /// s390x, some PowerPC and MIPS systems.
    Big,
}

impl ByteOrder {
    /// The running machine's.
    #[must_use]
    pub fn native() -> Self {
        if cfg!(target_endian = "big") {
            Self::Big
        } else {
            Self::Little
        }
    }

    /// The bytes, in network order, of a word the kernel wrote as `word`.
    fn bytes(self, word: u32) -> [u8; 4] {
        match self {
            Self::Little => word.to_le_bytes(),
            Self::Big => word.to_be_bytes(),
        }
    }
}

/// An internet socket's line of a `tcp`, `tcp6`, `udp`, `udp6`, `raw` or
/// `raw6` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InetLine {
    /// Its inode.
    pub inode: u64,
    /// Its local address and port (for a raw socket, its protocol).
    pub local: SocketAddr,
    /// Its remote address and port: all zeros when it has none.
    pub remote: SocketAddr,
    /// The state number (`st`).
    pub state: u8,
}

/// Parses one socket's line of an internet table, as `proc(5)` lays it
/// out: `sl local_address rem_address st tx_queue:rx_queue tr:tm->when
/// retrnsmt uid timeout inode …`. `None` for the header and for a line
/// that is not a socket's.
#[must_use]
pub fn parse_inet_line(line: &str, order: ByteOrder) -> Option<InetLine> {
    let mut fields = line.split_ascii_whitespace();
    fields.next()?.strip_suffix(':')?;
    let local = address(fields.next()?, order)?;
    let remote = address(fields.next()?, order)?;
    let state = u8::from_str_radix(fields.next()?, 16).ok()?;
    let inode = fields.nth(5)?.parse().ok()?;
    Some(InetLine {
        inode,
        local,
        remote,
        state,
    })
}

/// An address and port as the tables write them: `0100007F:0277`, or 32
/// hex digits for IPv6.
fn address(field: &str, order: ByteOrder) -> Option<SocketAddr> {
    let (host, port) = field.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let word = |at: usize| {
        host.get(at..at + 8)
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .map(|word| order.bytes(word))
    };
    match host.len() {
        8 => Some(SocketAddr::new(Ipv4Addr::from(word(0)?).into(), port)),
        32 => {
            let mut bytes = [0; 16];
            for (index, chunk) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *chunk = word(index * 8)?;
            }
            Some(SocketAddr::new(Ipv6Addr::from(bytes).into(), port))
        }
        _ => None,
    }
}

/// A Unix socket's line of the `unix` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnixLine<'a> {
    /// Its inode.
    pub inode: u64,
    /// Its type.
    pub kind: UnixType,
    /// Its state.
    pub state: SocketState,
    /// The path it is bound to, `@` first for an abstract name; empty when
    /// it is bound to none.
    pub path: &'a str,
}

/// The `__SO_ACCEPTCON` flag of the `unix` table's `Flags`: listening.
const SO_ACCEPTCON: u32 = 0x0001_0000;

/// Parses one socket's line of the `unix` table, as `proc(5)` lays it
/// out: `Num RefCount Protocol Flags Type St Inode Path`. `None` for the
/// header and for a line that is not a socket's.
#[must_use]
pub fn parse_unix_line(line: &str) -> Option<UnixLine<'_>> {
    let mut rest = line;
    let mut field = || {
        rest = rest.trim_start_matches(' ');
        let end = rest.find(' ').unwrap_or(rest.len());
        let (field, after) = rest.split_at(end);
        rest = after;
        field
    };
    field().strip_suffix(':')?;
    let _refcount = field();
    let _protocol = field();
    let flags = u32::from_str_radix(field(), 16).ok()?;
    let kind = UnixType::from_number(u16::from_str_radix(field(), 16).ok()?);
    let state = u8::from_str_radix(field(), 16).ok()?;
    let inode = field().parse().ok()?;
    let state = if flags & SO_ACCEPTCON != 0 {
        SocketState::Listening
    } else {
        SocketState::Unix(state)
    };
    Some(UnixLine {
        inode,
        kind,
        state,
        path: rest.trim_matches(' '),
    })
}

/// A netlink socket's line of the `netlink` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetlinkLine {
    /// Its inode.
    pub inode: u64,
    /// The netlink family (`Eth`).
    pub family: u16,
    /// Its port id (`Pid`): the process's pid for its first socket of a
    /// family, a number the kernel picks for others.
    pub port: u32,
}

/// Parses one socket's line of the `netlink` table: `sk Eth Pid Groups
/// Rmem Wmem Dump Locks Drops Inode`. `None` for the header and for a line
/// that is not a socket's.
#[must_use]
pub fn parse_netlink_line(line: &str) -> Option<NetlinkLine> {
    let mut fields = line.split_ascii_whitespace();
    u64::from_str_radix(fields.next()?, 16).ok()?;
    let family = fields.next()?.parse().ok()?;
    let port = fields.next()?.parse().ok()?;
    let inode = fields.nth(6)?.parse().ok()?;
    Some(NetlinkLine {
        inode,
        family,
        port,
    })
}

#[cfg(test)]
#[path = "sockets_tests.rs"]
mod tests;
