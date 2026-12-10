//! Splitting `/proc/self/mountinfo` into its fields, and working out which
//! mounts are hidden under others.
//!
//! The file is handled as bytes: the kernel escapes only a space, tab,
//! newline and backslash in a path, so a path that is not UTF-8 reaches the
//! file as it is, and must not make the whole table unreadable.

use crate::error::ParseError;

/// The fields of one line the probe uses, still escaped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fields<'a> {
    /// The mount's id.
    pub(crate) id: u32,
    /// The id of the mount it is mounted on.
    pub(crate) parent: u32,
    /// The filesystem's device (`st_dev`), as major and minor numbers. A
    /// major of 0 is an anonymous device: a pseudo filesystem, or one such
    /// as btrfs or ZFS that makes up a device per subvolume or dataset.
    pub(crate) device: (u32, u32),
    /// Where it is mounted.
    pub(crate) point: &'a [u8],
    /// The filesystem type.
    pub(crate) fs_type: &'a [u8],
    /// What is mounted: a device path, a pool's dataset, or a name.
    pub(crate) source: &'a [u8],
    /// Whether the mount, or the filesystem under it, is read-only.
    pub(crate) read_only: bool,
}

/// Where one line's mount sits in the tree, kept for every line of the file
/// so hidden mounts can be found without reading it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Node {
    pub(crate) id: u32,
    pub(crate) parent: u32,
    /// The byte range of the escaped mount point in the file.
    pub(crate) point: (usize, usize),
    /// The byte range of the whole line in the file.
    pub(crate) line: (usize, usize),
    /// The line's 1-based number.
    pub(crate) number: usize,
}

/// Records every line's place in the mount tree into `nodes`, reusing it.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a line lacks a field the kernel
/// writes.
pub(crate) fn index(text: &[u8], nodes: &mut Vec<Node>) -> Result<(), ParseError> {
    nodes.clear();
    let mut start = 0;
    for (number, line) in (1..).zip(text.split(|&b| b == b'\n')) {
        let line_start = start;
        start += line.len() + 1;
        if line.is_empty() {
            continue;
        }
        let fields = split(line, number)?;
        let point = offset(text, fields.point);
        nodes.push(Node {
            id: fields.id,
            parent: fields.parent,
            point: (point, point + fields.point.len()),
            line: (line_start, line_start + line.len()),
            number,
        });
    }
    Ok(())
}

/// Where `part`, a slice of `text`, starts in it.
fn offset(text: &[u8], part: &[u8]) -> usize {
    part.as_ptr().addr() - text.as_ptr().addr()
}

impl Node {
    /// This line's fields, in `text`, the file it was indexed from.
    pub(crate) fn fields<'a>(&self, text: &'a [u8]) -> Result<Fields<'a>, ParseError> {
        split(slice(text, self.line), self.number)
    }
}

/// Splits a line: `36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3
/// /dev/root rw,errors=continue`, with any number of optional fields before
/// the `-`.
pub(crate) fn split(line: &[u8], number: usize) -> Result<Fields<'_>, ParseError> {
    let mut fields = line
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty());
    let mut next = |name: &str| {
        fields
            .next()
            .ok_or_else(|| ParseError::new(number, format!("`{name}` is missing")))
    };
    let id = mount_id(next("mount id")?, number, "mount id")?;
    let parent = mount_id(next("parent id")?, number, "parent id")?;
    let device = device_numbers(next("major:minor")?, number)?;
    next("root")?;
    let point = next("mount point")?;
    let mount_options = next("mount options")?;
    while next("-")? != b"-" {}
    let fs_type = next("filesystem type")?;
    let source = next("source")?;
    let super_options = next("super options")?;
    let read_only = has_ro(mount_options) || has_ro(super_options);
    Ok(Fields {
        id,
        parent,
        device,
        point,
        fs_type,
        source,
        read_only,
    })
}

/// `major:minor`, both decimal.
fn device_numbers(field: &[u8], number: usize) -> Result<(u32, u32), ParseError> {
    let decimal = |part: &[u8]| {
        std::str::from_utf8(part)
            .ok()
            .filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|text| text.parse().ok())
    };
    let mut parts = field.splitn(2, |&b| b == b':');
    parts
        .next()
        .and_then(decimal)
        .zip(parts.next().and_then(decimal))
        .ok_or_else(|| {
            let shown = String::from_utf8_lossy(field);
            ParseError::new(number, format!("`major:minor` is not a device: {shown:?}"))
        })
}

fn has_ro(options: &[u8]) -> bool {
    options.split(|&b| b == b',').any(|option| option == b"ro")
}

fn mount_id(field: &[u8], number: usize, name: &str) -> Result<u32, ParseError> {
    std::str::from_utf8(field)
        .ok()
        .filter(|text| text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| {
            let shown = String::from_utf8_lossy(field);
            ParseError::new(number, format!("`{name}` is not an id: {shown:?}"))
        })
}

/// `field` with the kernel's octal escapes undone: it writes a space, tab,
/// newline or backslash in a path as `\040`, `\011`, `\012` or `\134`. A
/// backslash not followed by three octal digits is kept as it is.
pub(crate) fn unescaped(field: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let mut rest = field;
    std::iter::from_fn(move || {
        let (&first, after) = rest.split_first()?;
        if first == b'\\'
            && let Some(code) = rest.get(1..4)
            && code.iter().all(|b| (b'0'..=b'7').contains(b))
            && let Some(byte) = code
                .iter()
                .try_fold(0_u8, |acc, &b| acc.checked_mul(8)?.checked_add(b - b'0'))
        {
            rest = &rest[4..];
            return Some(byte);
        }
        rest = after;
        Some(first)
    })
}

/// Replaces `into` with `bytes` as text, each run of bytes that is not
/// UTF-8 written as U+FFFD, reusing its buffer.
pub(crate) fn replace_lossy(into: &mut String, bytes: &[u8]) {
    into.clear();
    for chunk in bytes.utf8_chunks() {
        into.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            into.push(char::REPLACEMENT_CHARACTER);
        }
    }
}

/// Replaces `into` with `field` unescaped, reusing its buffer.
pub(crate) fn replace_unescaped(into: &mut Vec<u8>, field: &[u8]) {
    into.clear();
    into.extend(unescaped(field));
}

/// Whether the mount at `nodes[index]` is hidden: a path to its mount point
/// reaches some other mount, as the kernel resolves it.
///
/// A mount is visible when nothing is stacked on it (a child at the same
/// mount point) and it is reachable. It is reachable when it is the root of
/// the table, no sibling (another child of its parent) is mounted on its
/// mount point or a directory above it, and its parent is reachable too: when
/// it is stacked on its parent; otherwise, the parent must be visible. The
/// order of the lines plays no part, so a mount moved on top of an older one
/// (`mount --move`, whose line comes first) is found too.
pub(crate) fn hidden(text: &[u8], nodes: &[Node], index: usize) -> bool {
    if stacked_on(text, nodes, index) {
        return true;
    }
    let mut current = index;
    // A malformed table cannot loop: the walk takes at most one step a mount.
    for _ in 0..nodes.len() {
        let me = nodes[current];
        let Some(parent) = nodes
            .iter()
            .position(|n| n.id == me.parent && n.id != me.id)
        else {
            return false;
        };
        let point = slice(text, me.point);
        // A sibling at a directory above covers this mount; one at the same
        // point covers it only when mounted after it, as kernels before
        // 4.11 left such mounts side by side rather than stacking them.
        let covered = nodes.iter().enumerate().any(|(other, n)| {
            let above = slice(text, n.point);
            other != current
                && n.parent == me.parent
                && is_at_or_above(above, point)
                && (above != point || other > current)
        });
        if covered {
            return true;
        }
        if point != slice(text, nodes[parent].point) && stacked_on(text, nodes, parent) {
            return true;
        }
        current = parent;
    }
    false
}

/// Whether a mount is stacked on `nodes[index]`: mounted on it, at its own
/// mount point.
fn stacked_on(text: &[u8], nodes: &[Node], index: usize) -> bool {
    let me = nodes[index];
    let point = slice(text, me.point);
    nodes
        .iter()
        .any(|n| n.parent == me.id && n.id != me.id && slice(text, n.point) == point)
}

fn slice(text: &[u8], (start, end): (usize, usize)) -> &[u8] {
    &text[start..end]
}

/// Whether escaped mount point `above` is `point` or a directory above it.
/// Both are escaped the same way, so comparing them escaped is exact.
fn is_at_or_above(above: &[u8], point: &[u8]) -> bool {
    if above == point || above == b"/" {
        return true;
    }
    point.starts_with(above) && point.get(above.len()) == Some(&b'/')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(text: &[u8]) -> Vec<Node> {
        let mut nodes = Vec::new();
        index(text, &mut nodes).unwrap();
        nodes
    }

    fn hidden_of(text: &str) -> Vec<bool> {
        let nodes = nodes(text.as_bytes());
        (0..nodes.len())
            .map(|i| hidden(text.as_bytes(), &nodes, i))
            .collect()
    }

    #[test]
    fn fields_are_split() {
        let line =
            b"36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue";
        let fields = split(line, 1).unwrap();
        assert_eq!((fields.id, fields.parent), (36, 35));
        assert_eq!(fields.device, (98, 0));
        assert_eq!(fields.point, b"/mnt2");
        assert_eq!(fields.fs_type, b"ext3");
        assert_eq!(fields.source, b"/dev/root");
        assert!(!fields.read_only);
    }

    #[test]
    fn read_only_comes_from_the_mount_or_the_filesystem() {
        let mount = split(b"1 0 8:1 / / ro - ext4 /dev/a rw", 1).unwrap();
        // ext4 remounted read-only after an error, under `errors=remount-ro`.
        let fs = split(b"1 0 8:1 / / rw - ext4 /dev/a ro,errors=remount-ro", 1).unwrap();
        assert!(mount.read_only && fs.read_only);
    }

    #[test]
    fn malformed_lines_are_errors() {
        let cases: [(&[u8], &str); 9] = [
            (
                b"1 0 8 / / rw - ext4 /dev/a rw",
                "`major:minor` is not a device: \"8\"",
            ),
            (
                b"1 0 8:x / / rw - ext4 /dev/a rw",
                "`major:minor` is not a device: \"8:x\"",
            ),
            (
                b"1 0 :1 / / rw - ext4 /dev/a rw",
                "`major:minor` is not a device: \":1\"",
            ),
            (b"1 0 8:1 / /", "`mount options` is missing"),
            (b"1 0 8:1 / / rw shared:1", "`-` is missing"),
            (b"1 0 8:1 / / rw -", "`filesystem type` is missing"),
            (
                b"1 0 8:1 / / rw - ext4 /dev/a",
                "`super options` is missing",
            ),
            (
                b"x 0 8:1 / / rw - ext4 /dev/a rw",
                "`mount id` is not an id: \"x\"",
            ),
            (
                b"1 +2 8:1 / / rw - ext4 /dev/a rw",
                "`parent id` is not an id: \"+2\"",
            ),
        ];
        for (line, message) in cases {
            let error = split(line, 3).unwrap_err();
            assert_eq!(error, ParseError::new(3, message));
        }
    }

    #[test]
    fn escapes_are_undone_bytewise() {
        let undo = |field: &[u8]| unescaped(field).collect::<Vec<u8>>();
        assert_eq!(undo(br"/mnt/my\040disk\011\134x"), b"/mnt/my disk\t\\x");
        assert_eq!(undo(br"a\04"), br"a\04");
        assert_eq!(undo(br"\400\x\08"), br"\400\x\08");
        assert_eq!(undo(b"caf\xe9\\040"), b"caf\xe9 ");
    }

    #[test]
    fn bytes_that_are_not_utf8_become_replacement_characters() {
        let mut text = String::from("old");
        replace_lossy(&mut text, b"/mnt/caf\xe9/x");
        assert_eq!(text, "/mnt/caf\u{fffd}/x");
    }

    #[test]
    fn a_mount_stacked_on_another_hides_it_in_either_order() {
        let later = "1 0 8:1 / / rw - ext4 /dev/a rw\n\
                     2 1 8:2 / /mnt rw - ext4 /dev/b rw\n\
                     3 2 8:3 / /mnt rw - ext4 /dev/c rw\n";
        assert_eq!(hidden_of(later), [false, true, false]);
        // `mount --move` of 2 onto 3: the visible mount's line comes first.
        let moved = "1 0 8:1 / / rw - ext4 /dev/a rw\n\
                     2 3 8:2 / /mnt rw - ext4 /dev/b rw\n\
                     3 1 8:3 / /mnt rw - ext4 /dev/c rw\n";
        assert_eq!(hidden_of(moved), [false, false, true]);
    }

    #[test]
    fn a_mount_over_a_directory_above_hides_what_is_below() {
        let text = "1 0 8:1 / / rw - ext4 /dev/a rw\n\
                    2 1 8:2 / /mnt/usb rw - ext4 /dev/b rw\n\
                    3 1 0:40 / /mnt rw - tmpfs tmpfs rw\n\
                    4 3 8:3 / /mnt/usb rw - ext4 /dev/c rw\n";
        assert_eq!(hidden_of(text), [false, true, false, false]);
    }

    #[test]
    fn of_two_side_by_side_at_one_point_the_later_is_on_top() {
        // Kernels before 4.11 gave both mounts the same parent.
        let text = "1 0 8:1 / / rw - ext4 /dev/a rw\n\
                    2 1 8:2 / /mnt rw - ext4 /dev/b rw\n\
                    3 1 8:3 / /mnt rw - ext4 /dev/c rw\n";
        assert_eq!(hidden_of(text), [false, true, false]);
    }

    #[test]
    fn mounts_inside_a_mount_and_beside_it_are_not_hidden() {
        let text = "1 0 8:1 / / rw - ext4 /dev/a rw\n\
                    2 1 8:2 / /home rw - ext4 /dev/b rw\n\
                    3 2 8:3 / /home/me/disk rw - ext4 /dev/c rw\n\
                    4 1 8:4 / /homework rw - ext4 /dev/d rw\n";
        assert_eq!(hidden_of(text), [false, false, false, false]);
    }

    #[test]
    fn a_parent_loop_ends() {
        let text = "1 2 8:1 / /a rw - ext4 /dev/a rw\n2 1 8:2 / /b rw - ext4 /dev/b rw\n";
        assert_eq!(hidden_of(text), [false, false]);
    }
}
