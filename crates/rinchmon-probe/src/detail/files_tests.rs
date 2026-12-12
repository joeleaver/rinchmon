use std::io::ErrorKind;

use super::*;
use crate::detail::sockets::UnixType;
use crate::test_support::{fixture, scratch};

/// The open files of process `pid` of fixture `machine`.
fn read(machine: &str, pid: u32) -> Files {
    let mut files = Files::default();
    FileReader::new()
        .read(&fixture(machine), pid, &mut files)
        .unwrap();
    files
}

/// What each open file is, as words: its number, its target, and its
/// socket's protocol, state and ends.
fn described(files: &Files) -> Vec<String> {
    files
        .open
        .iter()
        .map(|file| {
            let mut words = format!(
                "{} {:?} {}",
                file.fd,
                file.kind,
                files.texts.get(file.target)
            );
            if let Some(socket) = file.socket {
                let _written = write!(
                    words,
                    " = {} {} {} {}",
                    socket.protocol,
                    socket.state,
                    files.texts.get(socket.local),
                    files.texts.get(socket.remote)
                );
            }
            words.trim_end().to_owned()
        })
        .collect()
}

#[test]
fn a_links_target_says_what_it_is_open_on() {
    assert_eq!(classify(b"/dev/null"), (FileKind::Path, None));
    assert_eq!(
        classify(b"/tmp/x/gone.txt (deleted)"),
        (FileKind::Deleted, None)
    );
    assert_eq!(classify(b"socket:[123]"), (FileKind::Socket, Some(123)));
    assert_eq!(classify(b"pipe:[77]"), (FileKind::Pipe, Some(77)));
    assert_eq!(
        classify(b"anon_inode:[eventfd]"),
        (FileKind::AnonInode, None)
    );
    assert_eq!(classify(b"anon_inode:inotify"), (FileKind::AnonInode, None));
    assert_eq!(classify(b"net:[4026531840]"), (FileKind::Other, None));
    assert_eq!(classify(b"socket:[x]"), (FileKind::Other, None));
}

#[test]
fn a_captured_process_s_files_and_sockets_are_resolved() {
    let files = read("detail-own-process", 1_700_532);
    assert_eq!(files.count, 18);
    assert_eq!(
        described(&files),
        [
            "0 Socket socket:[485712490] = Unix stream connected",
            "1 Path /tmp/tmp.N4TQzQGUIE/out",
            "2 Path /tmp/tmp.N4TQzQGUIE/err",
            "3 Socket socket:[485591742] = TCP listening 127.0.0.1:55977",
            "4 Socket socket:[485591743] = TCP established 127.0.0.1:40886 127.0.0.1:55977",
            "5 Socket socket:[485591744] = TCP established 127.0.0.1:55977 127.0.0.1:40886",
            "6 Socket socket:[485591745] = UDP unconnected 127.0.0.1:58409",
            "7 Socket socket:[485591746] = TCP6 listening [::1]:55089",
            "8 Socket socket:[485591747] = UDP6 connected [::1]:47687 [::1]:55089",
            "9 Socket socket:[485591748] = Unix stream listening /tmp/tmp.N4TQzQGUIE/subject.sock",
            "10 Socket socket:[485591749] = Unix datagram unconnected @rinchmon-fixture",
            "11 Socket socket:[485591750] = Unix stream connected",
            "12 Socket socket:[485591751] = Unix stream connected",
            "13 Socket socket:[485591752] = netlink route  port 1700532",
            "14 Pipe pipe:[485591753]",
            "15 Pipe pipe:[485591753]",
            "16 AnonInode anon_inode:[eventfd]",
            "17 Deleted /tmp/tmp.N4TQzQGUIE/gone.txt (deleted)",
        ]
    );
}

#[test]
fn sockets_the_captures_cannot_show_are_resolved_from_the_documentation() {
    let files = read("doc-detail", 5_000);
    assert_eq!(
        described(&files),
        [
            "3 Socket socket:[9001] = TCP listening 0.0.0.0:80",
            "4 Socket socket:[9002] = TCP close wait 192.168.1.2:80 192.168.1.100:54321",
            "5 Socket socket:[9003] = TCP6 established [2001:db8::1]:443 [2001:db8::10]:50000",
            "6 Socket socket:[9004] = raw IP, protocol 1 unconnected 0.0.0.0",
            "7 Socket socket:[9005] = Unix seqpacket listening /run/server.sock",
            "8 Socket socket:[9006] = Unix stream connected",
            "9 Socket socket:[9007] = netlink kobject_uevent  port 5000",
            // In no table this namespace has: left as the kernel names it.
            "10 Socket socket:[9999]",
            "11 Path /var/log/server.log",
            "12 AnonInode anon_inode:[timerfd]",
            "13 Other net:[4026531840]",
            "14 Path /dev/null",
            // Open again on sockets above: described on each descriptor.
            "15 Socket socket:[9006] = Unix stream connected",
            "16 Socket socket:[9002] = TCP close wait 192.168.1.2:80 192.168.1.100:54321",
        ]
    );
    let unix = files.open[4].socket.unwrap();
    assert_eq!(unix.protocol, Protocol::Unix(UnixType::SeqPacket));
}

#[test]
fn a_kernel_thread_has_no_open_files() {
    let files = read("doc-detail", 4_242);
    assert_eq!(files.count, 0);
    assert_eq!(files.open, []);
}

#[test]
fn only_the_lowest_numbers_are_kept_and_all_are_counted() {
    let (dir, source) = scratch();
    let fd = dir.path().join("proc/7/fd");
    std::fs::create_dir_all(&fd).unwrap();
    for number in 0..FILES_KEPT + 100 {
        std::os::unix::fs::symlink("/dev/null", fd.join(number.to_string())).unwrap();
    }
    let mut files = Files::default();
    FileReader::new().read(&source, 7, &mut files).unwrap();
    assert_eq!(files.count, FILES_KEPT + 100);
    assert_eq!(files.open.len(), FILES_KEPT);
    let numbers: Vec<u32> = files.open.iter().map(|file| file.fd).collect();
    let lowest: Vec<u32> = (0..u32::try_from(FILES_KEPT).unwrap()).collect();
    assert_eq!(numbers, lowest);
}

#[test]
fn a_process_whose_files_cannot_be_listed_says_why() {
    let (_dir, source) = scratch();
    let mut files = Files::default();
    let error = FileReader::new().read(&source, 7, &mut files).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(files.count, 0);
}

#[test]
fn a_descriptor_closed_while_listed_is_not_counted() {
    let (dir, source) = scratch();
    let fd = dir.path().join("proc/7/fd");
    std::fs::create_dir_all(&fd).unwrap();
    std::os::unix::fs::symlink("/dev/null", fd.join("0")).unwrap();
    // Listed, but no longer a link when it is read.
    std::fs::write(fd.join("1"), "").unwrap();
    let mut files = Files::default();
    FileReader::new().read(&source, 7, &mut files).unwrap();
    assert_eq!(files.count, 1);
    assert_eq!(described(&files), ["0 Path /dev/null"]);
}
