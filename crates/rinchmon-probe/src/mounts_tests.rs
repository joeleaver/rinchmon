use std::io::ErrorKind;

use super::*;
use crate::test_support::{desktop, scratch, write};

fn mounts(text: &str) -> Result<Vec<Mount>, ParseError> {
    let mut mounts = Vec::new();
    parse_mountinfo(text, &mut mounts).map(|()| mounts)
}

/// Each mount's point, source and type, to compare in one go.
fn summary(mounts: &[Mount]) -> Vec<(&str, &str, &str)> {
    mounts
        .iter()
        .map(|m| {
            (
                m.mount_point.as_str(),
                m.source.as_str(),
                m.fs_type.as_str(),
            )
        })
        .collect()
}

/// A `mountinfo` line, with an optional field before the separator.
fn line(id: u32, device: &str, root: &str, point: &str, fs_type: &str, source: &str) -> String {
    format!("{id} 1 {device} {root} {point} rw,relatime shared:{id} - {fs_type} {source} rw\n")
}

#[test]
fn reads_the_real_mount_table() {
    let mut reader = MountsReader::new(&desktop());
    let mounts = reader.sample().unwrap();
    // Of 68 lines, three are filesystems on a device: the claude-code bind
    // mounts share `/`'s device, `/var/lib/containerd` shares `/mnt/data`'s,
    // and the snaps are squashfs.
    assert_eq!(
        summary(mounts),
        [
            ("/", "/dev/nvme0n1p2", "xfs"),
            ("/mnt/data", "/dev/nvme1n1p1", "xfs"),
            ("/boot/efi", "/dev/nvme0n1p1", "vfat"),
        ]
    );
    assert_eq!((mounts[0].major, mounts[0].minor), (259, 3));
    assert_eq!((mounts[2].major, mounts[2].minor), (259, 2));
    assert!(mounts.iter().all(|m| !m.read_only));
    // The fixture holds no mount points but its own root, which stands for
    // `/`; the others have nothing to `statvfs`.
    assert!(mounts[0].usage.is_ok());
    for mount in &mounts[1..] {
        assert_eq!(
            mount.usage,
            Err(Unavailable::Unreadable(ErrorKind::NotFound))
        );
    }
}

#[test]
fn usage_is_read_at_each_mount_point() {
    let (dir, source) = scratch();
    let table = line(1, "259:3", "/", "/", "xfs", "/dev/nvme0n1p2")
        + &line(2, "259:4", "/", "/mnt/data", "xfs", "/dev/nvme1n1p1");
    write(&dir, "proc/self/mountinfo", &table);
    std::fs::create_dir_all(dir.path().join("mnt/data")).unwrap();
    let mut reader = MountsReader::new(&source);
    let mounts = reader.sample().unwrap();
    assert_eq!(mounts.len(), 2);
    for mount in mounts {
        let usage = mount.usage.unwrap();
        assert!(usage.total_bytes > 0, "{mount:?}");
        assert!(usage.available_bytes <= usage.free_bytes);
        assert!(usage.free_bytes <= usage.total_bytes);
    }
}

#[test]
fn usage_comes_from_statvfs_blocks() {
    // `/` on the dev machine: 4 KiB fragments, nothing kept back for root.
    let usage = MountUsage::from_blocks(4096, 499_778_185, 318_359_900, 318_359_900);
    assert_eq!(usage.total_bytes, 2_047_091_445_760);
    assert_eq!(usage.free_bytes, 1_304_002_150_400);
    assert_eq!(usage.available_bytes, 1_304_002_150_400);
    assert_eq!(usage.used_bytes(), 743_089_295_360);
    assert!((usage.used_share() - 0.363).abs() < 0.001);
}

#[test]
fn space_kept_for_root_counts_as_used_in_the_share() {
    // 100 blocks, 10 free, all 10 kept back for root: full to a user.
    let usage = MountUsage::from_blocks(1, 100, 10, 0);
    assert_eq!(usage.used_bytes(), 90);
    assert!((usage.used_share() - 1.0).abs() < f32::EPSILON);
    assert!(MountUsage::default().used_share().abs() < f32::EPSILON);
}

#[test]
fn only_filesystems_on_a_device_are_listed() {
    let table = [
        line(1, "259:3", "/", "/", "ext4", "/dev/sda2"),
        line(2, "0:28", "/", "/run", "tmpfs", "tmpfs"),
        line(3, "0:22", "/", "/proc", "proc", "proc"),
        line(4, "7:0", "/", "/snap/core/1", "squashfs", "/dev/loop0"),
        line(5, "0:53", "/", "/var/lib/docker/x", "overlay", "overlay"),
        line(6, "0:60", "/", "/mnt/nas", "nfs4", "nas:/export"),
        line(
            7,
            "0:61",
            "/",
            "/run/user/1000/doc",
            "fuse.portal",
            "portal",
        ),
        line(8, "8:17", "/", "/media/usb", "fuseblk", "/dev/sdb1"),
        line(9, "11:0", "/", "/media/cdrom", "iso9660", "/dev/sr0"),
    ]
    .concat();
    assert_eq!(
        summary(&mounts(&table).unwrap()),
        [
            ("/", "/dev/sda2", "ext4"),
            ("/media/usb", "/dev/sdb1", "fuseblk"),
            ("/media/cdrom", "/dev/sr0", "iso9660"),
        ]
    );
}

#[test]
fn each_device_is_listed_once() {
    // btrfs subvolumes on `/` and `/home`, a bind mount of a directory of
    // `/home`, and a snapshot directory: all one filesystem.
    let table = [
        line(1, "0:34", "/@", "/", "btrfs", "/dev/sda2"),
        line(2, "0:35", "/@home", "/home", "btrfs", "/dev/sda2"),
        line(3, "0:35", "/@home/me/src", "/srv/src", "btrfs", "/dev/sda2"),
        line(
            4,
            "0:36",
            "/@snapshots",
            "/.snapshots",
            "btrfs",
            "/dev/sda2",
        ),
    ]
    .concat();
    let mounts = mounts(&table).unwrap();
    assert_eq!(summary(&mounts), [("/", "/dev/sda2", "btrfs")]);
    assert_eq!((mounts[0].major, mounts[0].minor), (0, 34));
}

#[test]
fn the_mount_of_the_filesystems_root_is_preferred() {
    // A directory of the data disk bound on first, then the disk itself.
    let table = line(
        1,
        "8:1",
        "/containerd",
        "/var/lib/containerd",
        "xfs",
        "/dev/sdb1",
    ) + &line(2, "8:1", "/", "/mnt/data", "xfs", "/dev/sdb1")
        + &line(3, "8:1", "/", "/mnt/again", "xfs", "/dev/sdb1");
    assert_eq!(
        summary(&mounts(&table).unwrap()),
        [("/mnt/data", "/dev/sdb1", "xfs")]
    );
}

#[test]
fn a_mount_hidden_under_a_later_one_is_left_out() {
    let table = line(1, "8:1", "/", "/mnt/usb", "ext4", "/dev/sdb1")
        + &line(2, "0:40", "/", "/mnt/usb", "tmpfs", "tmpfs")
        + &line(3, "8:17", "/", "/mnt/other", "ext4", "/dev/sdc1")
        + &line(4, "8:33", "/", "/mnt/other", "ext4", "/dev/sdd1");
    assert_eq!(
        summary(&mounts(&table).unwrap()),
        [("/mnt/other", "/dev/sdd1", "ext4")]
    );
}

#[test]
fn escapes_are_undone() {
    let table = line(
        1,
        "8:1",
        "/",
        r"/mnt/my\040disk\011\134x",
        "ext4",
        r"/dev/disk/by-label/a\040b",
    ) + &line(
        2,
        "8:1",
        "/",
        "/mnt/second",
        "ext4",
        r"/dev/disk/by-label/a\040b",
    );
    let mounts = mounts(&table).unwrap();
    assert_eq!(
        summary(&mounts),
        [("/mnt/my disk\t\\x", "/dev/disk/by-label/a b", "ext4")]
    );
    assert_eq!(unescaped(r"a\04").collect::<String>(), r"a\04");
    assert_eq!(unescaped(r"\400\x").collect::<String>(), r"\400\x");
    assert_eq!(unescaped("é\\040").collect::<String>(), "é ");
}

#[test]
fn optional_fields_and_read_only_mounts() {
    let table = "1 0 8:1 / / ro,relatime - ext4 /dev/sda1 ro\n\
                 2 1 8:2 / /data rw shared:1 master:2 propagate_from:3 - xfs /dev/sda2 rw\n\n";
    let mounts = mounts(table).unwrap();
    assert_eq!(
        summary(&mounts),
        [("/", "/dev/sda1", "ext4"), ("/data", "/dev/sda2", "xfs")]
    );
    assert!(mounts[0].read_only);
    assert!(!mounts[1].read_only);
}

#[test]
fn malformed_lines_are_errors() {
    let cases = [
        ("1 0 8:1 / /\n", "`mount options` is missing"),
        ("1 0 8:1 / / rw shared:1\n", "`-` is missing"),
        ("1 0 8:1 / / rw -\n", "`filesystem type` is missing"),
        ("1 0 8:1 / / rw - ext4\n", "`source` is missing"),
        (
            "1 0 81 / / rw - ext4 /dev/a rw\n",
            "expected `major:minor`: \"81\"",
        ),
        (
            "1 0 x:1 / / rw - ext4 /dev/a rw\n",
            "`major` is not a count: \"x\"",
        ),
        (
            "1 0 8:4294967296 / / rw - ext4 /dev/a rw\n",
            "`minor` is too large",
        ),
    ];
    for (text, message) in cases {
        assert_eq!(mounts(text), Err(ParseError::new(1, message)), "{text:?}");
    }
    let second = "1 0 8:1 / / rw - ext4 /dev/a rw\n1 0 8:1\n";
    assert_eq!(mounts(second), Err(ParseError::new(2, "`root` is missing")));
}

#[test]
fn entries_are_reused_and_dropped() {
    let mut list = Vec::new();
    let two = line(1, "8:1", "/", "/a", "ext4", "/dev/sda1")
        + &line(2, "8:2", "/", "/b", "ext4", "/dev/sda2");
    parse_mountinfo(&two, &mut list).unwrap();
    let one = line(1, "8:2", "/", "/b", "ext4", "/dev/sda2");
    parse_mountinfo(&one, &mut list).unwrap();
    assert_eq!(summary(&list), [("/b", "/dev/sda2", "ext4")]);
}

#[test]
fn a_missing_mount_table_is_a_read_error() {
    let (_dir, source) = scratch();
    let mut reader = MountsReader::new(&source);
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
}
