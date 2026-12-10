use std::io::ErrorKind;

use super::*;
use crate::test_support::{desktop, fixture, scratch, write};

/// A reader of `source` that finds block devices in `table` (source path,
/// major, minor) rather than with `stat`.
fn reader(source: &Source, table: &[(&'static str, u32, u32)]) -> MountsReader {
    MountsReader::with_lookup(source, Lookup::Table(table.to_vec()))
}

/// Each mount's point, source and device, to compare in one go.
fn rows(mounts: &[Mount]) -> Vec<(&str, &str, MountDevice)> {
    mounts
        .iter()
        .map(|m| (m.mount_point.as_str(), m.source.as_str(), m.device.clone()))
        .collect()
}

const fn block(major: u32, minor: u32) -> MountDevice {
    MountDevice::Block { major, minor }
}

fn pool(name: &str) -> MountDevice {
    MountDevice::ZfsPool(name.to_owned())
}

fn unresolved(source: &str) -> MountDevice {
    MountDevice::Unresolved(source.to_owned())
}

/// The block devices of the dev machine: two `NVMe` drives and the loop
/// devices its snaps are mounted from.
fn desktop_devices() -> Vec<(&'static str, u32, u32)> {
    const LOOPS: [&str; 23] = [
        "/dev/loop0",
        "/dev/loop1",
        "/dev/loop2",
        "/dev/loop3",
        "/dev/loop4",
        "/dev/loop5",
        "/dev/loop6",
        "/dev/loop7",
        "/dev/loop8",
        "/dev/loop9",
        "/dev/loop10",
        "/dev/loop11",
        "/dev/loop12",
        "/dev/loop13",
        "/dev/loop14",
        "/dev/loop15",
        "/dev/loop16",
        "/dev/loop17",
        "/dev/loop18",
        "/dev/loop19",
        "/dev/loop20",
        "/dev/loop21",
        "/dev/loop22",
    ];
    let mut table = vec![
        ("/dev/nvme0n1p1", 259, 2),
        ("/dev/nvme0n1p2", 259, 3),
        ("/dev/nvme1n1p1", 259, 4),
    ];
    table.extend((0..).zip(LOOPS).map(|(minor, name)| (name, 7, minor)));
    table
}

#[test]
fn reads_the_real_mount_table() {
    let mut reader = reader(&desktop(), &desktop_devices());
    let mounts = reader.sample().unwrap();
    // The claude-code bind mounts share `/`'s device and
    // `/var/lib/containerd` shares `/mnt/data`'s; tmpfs, overlay and FUSE
    // have no device, and the 23 snaps are read-only loop mounts.
    assert_eq!(
        rows(mounts),
        [
            ("/", "/dev/nvme0n1p2", block(259, 3)),
            ("/boot/efi", "/dev/nvme0n1p1", block(259, 2)),
            ("/mnt/data", "/dev/nvme1n1p1", block(259, 4)),
        ]
    );
    // The fixture holds no mount points but its own root, which stands for
    // `/`; the others have nothing to `statvfs`.
    assert!(mounts[0].usage.is_ok());
    assert_eq!(
        mounts[1].usage,
        Err(Unavailable::Unreadable(ErrorKind::NotFound))
    );
}

#[test]
fn read_only_loop_mounts_are_left_out() {
    let devices = [
        ("/dev/sda2", 8, 2),
        ("/dev/loop0", 7, 0),
        ("/dev/loop1", 7, 1),
        ("/dev/loop2", 7, 2),
        ("/dev/sr0", 11, 0),
    ];
    let mut reader = reader(&fixture("loop-images"), &devices);
    let mounts = reader.sample().unwrap();
    // The squashfs snap is read-only, and so is the mount of `loop2`,
    // though its filesystem is not. The writable image stays, as does the
    // read-only disc: it is not a loop device.
    assert_eq!(
        rows(mounts),
        [
            ("/", "/dev/sda2", block(8, 2)),
            ("/media/cdrom", "/dev/sr0", block(11, 0)),
            ("/mnt/image", "/dev/loop1", block(7, 1)),
        ]
    );
    assert!(mounts[1].read_only);
    assert!(!mounts[2].read_only);
}

#[test]
fn a_loop_device_mounted_both_ways_is_named_by_its_writable_mount() {
    let (dir, source) = scratch();
    std::fs::create_dir_all(dir.path().join("sys/dev/block/7:3/loop")).unwrap();
    write(
        &dir,
        "proc/self/mountinfo",
        "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
         2 1 7:3 / /a ro - ext4 /dev/loop3 rw\n\
         3 1 7:3 / /image rw - ext4 /dev/loop3 rw\n",
    );
    let mut reader = reader(&source, &[("/dev/sda1", 8, 1), ("/dev/loop3", 7, 3)]);
    assert_eq!(
        rows(reader.sample().unwrap()),
        [
            ("/", "/dev/sda1", block(8, 1)),
            ("/image", "/dev/loop3", block(7, 3)),
        ]
    );
}

#[test]
fn lvm_mdraid_and_a_bind_mount_of_home() {
    let devices = [
        ("/dev/mapper/vg0-root", 253, 0),
        ("/dev/md127", 9, 127),
        // A link to the partition, as udev makes it.
        (
            "/dev/disk/by-uuid/0b7d4e5c-3a1f-4c09-9d1e-6f2a8b5c4d3e",
            8,
            1,
        ),
    ];
    let mut reader = reader(&fixture("lvm-mdraid"), &devices);
    let mounts = reader.sample().unwrap();
    // NFS and sshfs drop out; the bind mounts of the RAID are its one row,
    // named by `/home`, the shortest of its three mount points.
    assert_eq!(
        rows(mounts),
        [
            ("/", "/dev/mapper/vg0-root", block(253, 0)),
            (
                "/boot",
                "/dev/disk/by-uuid/0b7d4e5c-3a1f-4c09-9d1e-6f2a8b5c4d3e",
                block(8, 1)
            ),
            ("/home", "/dev/md127", block(9, 127)),
        ]
    );
    assert!(mounts.iter().all(|m| !m.read_only));
}

#[test]
fn zfs_is_one_row_per_pool() {
    let devices = [("/dev/nvme0n1p1", 259, 1), ("/dev/zd16", 230, 16)];
    let mut reader = reader(&fixture("zfs-root"), &devices);
    let mounts = reader.sample().unwrap();
    // rpool's three datasets are one row at `/`; a zvol is a block device
    // of its own.
    assert_eq!(
        rows(mounts),
        [
            ("/", "rpool/ROOT/ubuntu_abc123", pool("rpool")),
            ("/boot", "bpool/BOOT/ubuntu_abc123", pool("bpool")),
            ("/boot/efi", "/dev/nvme0n1p1", block(259, 1)),
            ("/srv/vm", "/dev/zd16", block(230, 16)),
        ]
    );
}

#[test]
fn a_container_with_only_its_root() {
    // No `/dev/vda1` in the container: the table's numbers are enough.
    let mut reader = MountsReader::new(&fixture("root-only"));
    let mounts = reader.sample().unwrap();
    // The bind-mounted `/etc/resolv.conf` and `/etc/hostname` are files of
    // the root's device.
    assert_eq!(rows(mounts), [("/", "/dev/vda1", block(252, 1))]);
}

#[test]
fn a_root_mounted_as_dev_root_with_no_node() {
    // Booted without an initramfs, the kernel names the root `/dev/root`,
    // and nothing makes a node of that name.
    let mut reader = MountsReader::new(&fixture("no-initramfs"));
    assert_eq!(
        rows(reader.sample().unwrap()),
        [
            ("/", "/dev/root", block(179, 2)),
            ("/boot/firmware", "/dev/mmcblk0p1", block(179, 1)),
        ]
    );
}

#[test]
fn btrfs_with_no_device_node_is_keyed_by_its_source() {
    // btrfs reports an anonymous device, and the container has no
    // `/dev/sda2` to resolve: the source itself is the key, so its
    // subvolumes and bind mounts are still one row.
    let mut reader = MountsReader::new(&fixture("btrfs-container"));
    let mounts = reader.sample().unwrap();
    assert_eq!(
        rows(mounts),
        [
            ("/", "/dev/sda2", unresolved("/dev/sda2")),
            ("/srv/data", "/dev/sdb1", unresolved("/dev/sdb1")),
        ]
    );
    // The fixture's own root stands for `/`.
    assert!(mounts[0].usage.is_ok());
}

#[test]
fn btrfs_with_a_device_node_is_keyed_by_it() {
    let devices = [("/dev/sda2", 8, 2), ("/dev/sdb1", 8, 17)];
    let mut reader = reader(&fixture("btrfs-container"), &devices);
    assert_eq!(
        rows(reader.sample().unwrap()),
        [
            ("/", "/dev/sda2", block(8, 2)),
            ("/srv/data", "/dev/sdb1", block(8, 17)),
        ]
    );
}

#[test]
fn a_device_resolved_later_replaces_its_unresolved_row() {
    // One reader across samples: the source's node appears between them,
    // as when a container is given the host's device.
    let (name, major, minor) = host_block_device();
    let (dir, source) = scratch();
    std::fs::create_dir_all(dir.path().join("dev")).unwrap();
    write(
        &dir,
        "proc/self/mountinfo",
        "1 0 0:31 /@ / rw - btrfs /dev/disk rw\n",
    );
    let mut reader = MountsReader::new(&source);
    assert_eq!(
        rows(reader.sample().unwrap()),
        [("/", "/dev/disk", unresolved("/dev/disk"))]
    );
    std::os::unix::fs::symlink(format!("/dev/{name}"), dir.path().join("dev/disk")).unwrap();
    assert_eq!(
        rows(reader.sample().unwrap()),
        [("/", "/dev/disk", block(major, minor))]
    );
    std::fs::remove_file(dir.path().join("dev/disk")).unwrap();
    assert_eq!(
        rows(reader.sample().unwrap()),
        [("/", "/dev/disk", unresolved("/dev/disk"))]
    );
}

#[test]
fn the_shortest_mount_point_names_the_device_whatever_the_order() {
    let (dir, source) = scratch();
    let table = "1 0 0:1 / / rw - ext4 /dev/sda1 rw\n\
                 2 1 0:34 /@home /home rw - btrfs /dev/sdb1 rw\n\
                 3 1 0:35 /@data /data rw - btrfs /dev/sdb1 rw\n\
                 4 1 0:36 /@ /b rw - btrfs /dev/sdb1 rw\n\
                 5 1 0:36 /@ /a rw - btrfs /dev/sdb1 rw\n";
    write(&dir, "proc/self/mountinfo", table);
    let devices = [("/dev/sda1", 8, 1), ("/dev/sdb1", 8, 17)];
    let mut reader = reader(&source, &devices);
    assert_eq!(
        rows(reader.sample().unwrap()),
        [
            ("/", "/dev/sda1", block(8, 1)),
            ("/a", "/dev/sdb1", block(8, 17))
        ]
    );
}

#[test]
fn a_hidden_mount_does_not_name_its_device() {
    let (dir, source) = scratch();
    // sdb1 is mounted at `/mnt` and `/srv/b`; a tmpfs then covers `/mnt`.
    let table = "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
                 2 1 8:17 / /mnt rw - ext4 /dev/sdb1 rw\n\
                 3 1 8:17 / /srv/b rw - ext4 /dev/sdb1 rw\n\
                 4 2 0:40 / /mnt rw - tmpfs tmpfs rw\n";
    write(&dir, "proc/self/mountinfo", table);
    let mut reader = reader(&source, &[("/dev/sda1", 8, 1), ("/dev/sdb1", 8, 17)]);
    assert_eq!(
        rows(reader.sample().unwrap()),
        [
            ("/", "/dev/sda1", block(8, 1)),
            ("/srv/b", "/dev/sdb1", block(8, 17))
        ]
    );
}

#[test]
fn escaped_and_non_utf8_names() {
    let (dir, source) = scratch();
    let mut table = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n".to_vec();
    table
        .extend_from_slice(b"2 1 8:2 / /mnt/my\\040disk rw - ext4 /dev/disk/by-label/a\\040b rw\n");
    table.extend_from_slice(b"3 1 8:3 / /mnt/caf\xe9 rw - ext4 /dev/sdc1 rw\n");
    std::fs::create_dir_all(dir.path().join("proc/self")).unwrap();
    std::fs::write(dir.path().join("proc/self/mountinfo"), table).unwrap();
    let devices = [
        ("/dev/sda1", 8, 1),
        ("/dev/disk/by-label/a b", 8, 2),
        ("/dev/sdc1", 8, 3),
    ];
    let mut reader = reader(&source, &devices);
    let mounts = reader.sample().unwrap();
    assert_eq!(
        rows(mounts),
        [
            ("/", "/dev/sda1", block(8, 1)),
            ("/mnt/caf\u{fffd}", "/dev/sdc1", block(8, 3)),
            ("/mnt/my disk", "/dev/disk/by-label/a b", block(8, 2)),
        ]
    );
}

#[test]
fn rows_follow_the_table_as_it_changes() {
    let (dir, source) = scratch();
    let devices = [("/dev/sda1", 8, 1), ("/dev/sdb1", 8, 17)];
    let mut reader = reader(&source, &devices);
    write(
        &dir,
        "proc/self/mountinfo",
        "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 8:17 / /media/usb rw - ext4 /dev/sdb1 rw\n",
    );
    assert_eq!(reader.sample().unwrap().len(), 2);
    write(
        &dir,
        "proc/self/mountinfo",
        "1 0 8:1 / / ro - ext4 /dev/sda1 rw\n",
    );
    let mounts = reader.sample().unwrap();
    assert_eq!(rows(mounts), [("/", "/dev/sda1", block(8, 1))]);
    assert!(mounts[0].read_only);
}

#[test]
fn stat_resolves_block_devices_and_leaves_out_other_files() {
    // Any block device of the machine running the test, through a link
    // under the source's root, as udev's `/dev/disk/by-*` links are.
    let (name, major, minor) = host_block_device();
    let (dir, source) = scratch();
    std::fs::create_dir_all(dir.path().join("dev")).unwrap();
    std::os::unix::fs::symlink(format!("/dev/{name}"), dir.path().join("dev/disk")).unwrap();
    std::os::unix::fs::symlink("/dev/null", dir.path().join("dev/null")).unwrap();
    write(&dir, "dev/file", "not a device");
    // Anonymous devices, as btrfs reports, so the source is resolved: a
    // character device or a file is no filesystem's device, while a path
    // that is not there is kept by name.
    let table = "1 0 0:1 / / rw - btrfs /dev/disk rw\n\
                 2 1 0:2 / /a rw - btrfs /dev/null rw\n\
                 3 1 0:3 / /b rw - btrfs /dev/file rw\n\
                 4 1 0:4 / /c rw - btrfs /dev/missing rw\n";
    write(&dir, "proc/self/mountinfo", table);
    let mut reader = MountsReader::new(&source);
    let mounts = reader.sample().unwrap();
    assert_eq!(
        rows(mounts),
        [
            ("/", "/dev/disk", block(major, minor)),
            ("/c", "/dev/missing", unresolved("/dev/missing")),
        ]
    );
    assert_eq!(
        mounts[1].usage,
        Err(Unavailable::Unreadable(ErrorKind::NotFound))
    );
    let usage = mounts[0].usage.unwrap();
    assert!(usage.total_bytes > 0 && usage.free_bytes <= usage.total_bytes);
}

/// The kernel name and numbers of a block device of this machine, from
/// `/sys/class/block`, whose node is in `/dev`.
fn host_block_device() -> (String, u32, u32) {
    for entry in std::fs::read_dir("/sys/class/block").unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let Ok(numbers) = std::fs::read_to_string(entry.path().join("dev")) else {
            continue;
        };
        let (major, minor) = numbers.trim().split_once(':').unwrap();
        if Path::new("/dev").join(&name).exists() {
            return (name, major.parse().unwrap(), minor.parse().unwrap());
        }
    }
    panic!("the machine running the tests has no block device in /dev");
}

#[test]
fn usage_comes_from_statvfs_blocks() {
    let usage = MountUsage::from_blocks(4096, 499_778_185, 318_359_900, 318_000_000);
    assert_eq!(usage.total_bytes, 2_047_091_445_760);
    assert_eq!(usage.free_bytes, 1_304_002_150_400);
    assert_eq!(usage.available_bytes, 1_302_528_000_000);
    assert_eq!(usage.used_bytes(), 743_089_295_360);
}

#[test]
fn malformed_tables_and_missing_ones_are_errors() {
    let (dir, source) = scratch();
    let mut reader = reader(&source, &[]);
    assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
    write(
        &dir,
        "proc/self/mountinfo",
        "1 0 8:1 / / rw - ext4 /dev/a rw\n\n1 0 8:1\n",
    );
    let Err(ProbeError::Parse { source, .. }) = reader.sample() else {
        panic!("expected a parse error");
    };
    assert_eq!(source, ParseError::new(3, "`root` is missing"));
}
