//! A process's open files, from `/proc/<pid>/fd/`: each descriptor's link
//! says what it is open on, a path or a kernel object, and a socket's is
//! resolved through the tables of the process's own network namespace
//! ([`sockets`](super::sockets)).

use std::fmt::Write as _;
use std::io;
use std::ops::Range;
use std::path::PathBuf;

use super::sockets::{
    ByteOrder, Protocol, SocketState, parse_inet_line, parse_netlink_line, parse_unix_line,
};
use super::text::{Span, Texts};
use crate::process::listing::Lister;
use crate::source::Source;

/// The most open files a [`Files`] keeps: those of the lowest numbers. A
/// server can hold hundreds of thousands.
pub const FILES_KEPT: usize = 500;

/// What a descriptor is open on, from its link in `fd/` (`proc(5)`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FileKind {
    /// A file, device or directory, by its path.
    #[default]
    Path,
    /// A file deleted since it was opened (` (deleted)` after its path).
    Deleted,
    /// A pipe (`pipe:[inode]`).
    Pipe,
    /// A socket (`socket:[inode]`).
    Socket,
    /// An object with no file of its own (`anon_inode:<kind>`): an
    /// eventfd, an epoll set, a timerfd, an inotify watch, and the like.
    AnonInode,
    /// Anything else the kernel names, such as a namespace
    /// (`net:[inode]`).
    Other,
}

/// A socket, as its namespace's tables describe it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Socket {
    /// Its protocol.
    pub protocol: Protocol,
    /// Its state.
    pub state: SocketState,
    /// Its local end: an address and port, a Unix path, or a netlink port,
    /// in the [`Files`]' text; empty for an unbound Unix socket.
    pub local: Span,
    /// Its remote end, in the [`Files`]' text; empty when it has none.
    pub remote: Span,
}

/// One open descriptor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct OpenFile {
    /// Its number.
    pub fd: u32,
    /// What it is open on.
    pub kind: FileKind,
    /// Its link's target, in the [`Files`]' text: a path, or the kernel's
    /// name for the object (`anon_inode:[eventfd]`).
    pub target: Span,
    /// The socket, when it is one the tables describe.
    pub socket: Option<Socket>,
}

/// A process's open files, by number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Files {
    /// The open files of the lowest numbers, at most [`FILES_KEPT`].
    pub open: Vec<OpenFile>,
    /// How many descriptors it has open, kept or not.
    pub count: usize,
    /// Their text.
    pub texts: Texts,
}

/// What reading open files needs, kept between reads.
#[derive(Debug)]
pub(super) struct FileReader {
    lister: Lister,
    numbers: Vec<u32>,
    path: PathBuf,
    buf: String,
    /// A descriptor's number, as its name in `fd/`.
    name: String,
    /// The sockets still to resolve: inode and index in the list.
    wanted: Vec<(u64, usize)>,
    order: ByteOrder,
}

/// The tables a socket can be in, under `/proc/<pid>/net/`, and the
/// protocol each holds.
const INET_TABLES: [(&str, Protocol); 6] = [
    ("tcp", Protocol::Tcp),
    ("tcp6", Protocol::Tcp6),
    ("udp", Protocol::Udp),
    ("udp6", Protocol::Udp6),
    ("raw", Protocol::Raw(0)),
    ("raw6", Protocol::Raw6(0)),
];

impl FileReader {
    pub(super) fn new() -> Self {
        Self {
            lister: Lister::new(),
            numbers: Vec::new(),
            path: PathBuf::new(),
            buf: String::new(),
            name: String::new(),
            wanted: Vec::new(),
            order: ByteOrder::native(),
        }
    }

    /// Reads `pid`'s open files into `files`, replacing what it held.
    ///
    /// # Errors
    ///
    /// The system's error when `fd/` cannot be listed: another user's
    /// process's is [`io::ErrorKind::PermissionDenied`]. A descriptor
    /// closed between the listing and its link is left out.
    pub(super) fn read(&mut self, source: &Source, pid: u32, files: &mut Files) -> io::Result<()> {
        files.open.clear();
        files.texts.clear();
        files.count = 0;
        let fd_dir = source.proc_path(format!("{pid}/fd"));
        self.lister.numbers(&fd_dir, &mut self.numbers)?;
        self.numbers.sort_unstable();
        files.count = self.numbers.len();
        self.wanted.clear();
        for &fd in self.numbers.iter().take(FILES_KEPT) {
            self.name.clear();
            // Writing into a `String` cannot fail.
            let _written = write!(self.name, "{fd}");
            self.path.clone_from(&fd_dir);
            self.path.push(&self.name);
            let Ok(target) = self.lister.read_link(&self.path) else {
                // Closed since the listing: not counted.
                files.count -= 1;
                continue;
            };
            let (kind, inode) = classify(target);
            if kind == FileKind::Socket
                && let Some(inode) = inode
            {
                self.wanted.push((inode, files.open.len()));
            }
            files.open.push(OpenFile {
                fd,
                kind,
                target: files.texts.push_lossy(target),
                socket: None,
            });
        }
        self.wanted.sort_unstable();
        self.resolve_sockets(source, pid, files);
        Ok(())
    }

    /// Describes each socket in `files` that its namespace's tables list.
    /// A table that cannot be read leaves its sockets undescribed.
    fn resolve_sockets(&mut self, source: &Source, pid: u32, files: &mut Files) {
        let net = source.proc_path(format!("{pid}/net"));
        for (table, protocol) in INET_TABLES {
            if self.wanted.is_empty() {
                return;
            }
            if self.read_table(&net, table) {
                self.resolve_inet(protocol, files);
            }
        }
        if !self.wanted.is_empty() && self.read_table(&net, "unix") {
            for line in self.buf.lines() {
                let Some(socket) = parse_unix_line(line) else {
                    continue;
                };
                if let Some(run) = wanted_run(&self.wanted, socket.inode) {
                    let local = files.texts.push(socket.path);
                    let socket = Socket {
                        protocol: Protocol::Unix(socket.kind),
                        state: socket.state,
                        local,
                        remote: Span::default(),
                    };
                    resolve(&mut self.wanted, run, files, socket);
                }
            }
        }
        if !self.wanted.is_empty() && self.read_table(&net, "netlink") {
            for line in self.buf.lines() {
                let Some(socket) = parse_netlink_line(line) else {
                    continue;
                };
                if let Some(run) = wanted_run(&self.wanted, socket.inode) {
                    let local = files.texts.push_fmt(format_args!("port {}", socket.port));
                    let socket = Socket {
                        protocol: Protocol::Netlink(socket.family),
                        state: SocketState::Stateless,
                        local,
                        remote: Span::default(),
                    };
                    resolve(&mut self.wanted, run, files, socket);
                }
            }
        }
    }

    /// Reads table `name` of the namespace at `net` into the buffer;
    /// whether it could be read.
    fn read_table(&mut self, net: &PathBuf, name: &str) -> bool {
        self.path.clone_from(net);
        self.path.push(name);
        Source::read_raw(&self.path, &mut self.buf).is_ok()
    }

    /// Describes the sockets the internet table in the buffer lists.
    fn resolve_inet(&mut self, protocol: Protocol, files: &mut Files) {
        for line in self.buf.lines() {
            let Some(socket) = parse_inet_line(line, self.order) else {
                continue;
            };
            let Some(run) = wanted_run(&self.wanted, socket.inode) else {
                continue;
            };
            let (protocol, state, local) = match protocol {
                // A raw socket's port is its IP protocol number.
                Protocol::Raw(_) => (
                    Protocol::Raw(socket.local.port()),
                    datagram_state(socket.state),
                    files.texts.push_fmt(format_args!("{}", socket.local.ip())),
                ),
                Protocol::Raw6(_) => (
                    Protocol::Raw6(socket.local.port()),
                    datagram_state(socket.state),
                    files.texts.push_fmt(format_args!("{}", socket.local.ip())),
                ),
                Protocol::Udp | Protocol::Udp6 => (
                    protocol,
                    datagram_state(socket.state),
                    files.texts.push_fmt(format_args!("{}", socket.local)),
                ),
                _ => (
                    protocol,
                    SocketState::Tcp(socket.state),
                    files.texts.push_fmt(format_args!("{}", socket.local)),
                ),
            };
            let remote = if socket.remote.ip().is_unspecified() && socket.remote.port() == 0 {
                Span::default()
            } else {
                files.texts.push_fmt(format_args!("{}", socket.remote))
            };
            let socket = Socket {
                protocol,
                state,
                local,
                remote,
            };
            resolve(&mut self.wanted, run, files, socket);
        }
    }
}

/// A UDP or raw socket's state, from the TCP state number the kernel
/// writes for it: established when connected, close when not.
fn datagram_state(state: u8) -> SocketState {
    if state == 1 {
        SocketState::Connected
    } else {
        SocketState::Unconnected
    }
}

/// Where `inode` stands in the sorted list of sockets still to resolve:
/// the run of its entries, one per descriptor open on it, when it was
/// wanted.
fn wanted_run(wanted: &[(u64, usize)], inode: u64) -> Option<Range<usize>> {
    let start = wanted.partition_point(|&(wanted, _)| wanted < inode);
    let end = wanted.partition_point(|&(wanted, _)| wanted <= inode);
    (start < end).then_some(start..end)
}

/// Gives `socket` to every descriptor of `run` in `wanted`, and takes them
/// from the list: a socket open on several descriptors (stdout and stderr
/// both on the journal) is described on each.
fn resolve(wanted: &mut Vec<(u64, usize)>, run: Range<usize>, files: &mut Files, socket: Socket) {
    for (_, at) in wanted.drain(run) {
        files.open[at].socket = Some(socket);
    }
}

/// What a descriptor's link `target` is open on, and the inode a pipe or
/// socket names.
#[must_use]
pub fn classify(target: &[u8]) -> (FileKind, Option<u64>) {
    let inode = |prefix: &[u8]| {
        target
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(b"]"))
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| digits.parse().ok())
    };
    if target.starts_with(b"/") {
        let kind = if target.ends_with(b" (deleted)") {
            FileKind::Deleted
        } else {
            FileKind::Path
        };
        (kind, None)
    } else if let Some(inode) = inode(b"socket:[") {
        (FileKind::Socket, Some(inode))
    } else if let Some(inode) = inode(b"pipe:[") {
        (FileKind::Pipe, Some(inode))
    } else if target.starts_with(b"anon_inode:") {
        (FileKind::AnonInode, None)
    } else {
        (FileKind::Other, None)
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
