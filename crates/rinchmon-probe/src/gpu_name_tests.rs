use super::*;
use crate::test_support::{desktop, scratch, write};

/// A database laid out as `pci.ids` is, with a second vendor after the
/// first and the class list after both.
const DATABASE: &str = "\
# a comment
1002  Advanced Micro Devices, Inc. [AMD/ATI]
\t13c0  Granite Ridge [Radeon Graphics]
\t7550  Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]
\t\t1da2 e490  Navi 48 XTX [Sapphire Pulse Radeon RX 9070 XT]
\t7551  Navi 48 [Radeon AI PRO R9700]
\t\t1043 0633  Not this board: it is under another device
10de  NVIDIA Corporation
\t7550  Not AMD's device
\t\t1043 0633  Nor this board

C 03  Display controller
\t00  VGA compatible controller
";

#[test]
fn a_board_listed_by_its_subsystem_is_named_for_it() {
    assert_eq!(
        lookup(DATABASE, 0x1002, 0x7550, Some((0x1da2, 0xe490))),
        Some((
            "Navi 48 XTX [Sapphire Pulse Radeon RX 9070 XT]",
            NameSource::PciSubsystem
        ))
    );
}

#[test]
fn a_board_not_listed_is_named_for_its_chip() {
    let chip = Some((
        "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]",
        NameSource::PciDevice,
    ));
    assert_eq!(
        lookup(DATABASE, 0x1002, 0x7550, Some((0x1043, 0x0633))),
        chip,
        "the board listed under the next device and vendor is not it"
    );
    assert_eq!(lookup(DATABASE, 0x1002, 0x7550, None), chip);
    assert_eq!(
        lookup(DATABASE, 0x1002, 0x13c0, None),
        Some(("Granite Ridge [Radeon Graphics]", NameSource::PciDevice)),
        "a device with no boards under it"
    );
}

#[test]
fn ids_the_database_lacks_have_no_name() {
    assert_eq!(lookup(DATABASE, 0x1002, 0x1234, None), None);
    assert_eq!(lookup(DATABASE, 0x8086, 0x7550, None), None);
    assert_eq!(
        lookup(DATABASE, 0x10de, 0x7551, None),
        None,
        "a device id is looked for under its own vendor only"
    );
    assert_eq!(lookup("", 0x1002, 0x7550, None), None);
}

#[test]
fn id_pairs_parse_as_uevent_writes_them() {
    assert_eq!(parse_id_pair("1002:13C0"), Some((0x1002, 0x13c0)));
    assert_eq!(parse_id_pair("1002"), None);
    assert_eq!(parse_id_pair("1002:zz"), None);
}

#[test]
fn the_capture_machine_s_cards_are_named_from_its_database() {
    let source = desktop();
    let mut pci_ids = PciIds::new(&source);
    let device = source.sys_path("class/drm/card1/device");
    assert_eq!(
        find(&device, Some("1002:7550"), Some("1043:0633"), &mut pci_ids),
        Some(Ok(GpuName {
            name: "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]".to_owned(),
            source: NameSource::PciDevice,
        }))
    );
}

#[test]
fn a_name_the_card_carries_wins() {
    let (root, source) = scratch();
    write(&root, "dev/product_name", "AMD Radeon PRO W7900\n");
    write(&root, "usr/share/misc/pci.ids", DATABASE);
    let mut pci_ids = PciIds::new(&source);
    assert_eq!(
        find(
            &root.path().join("dev"),
            Some("1002:7550"),
            None,
            &mut pci_ids
        ),
        Some(Ok(GpuName {
            name: "AMD Radeon PRO W7900".to_owned(),
            source: NameSource::Driver,
        }))
    );
    assert!(!pci_ids.read, "the database was not looked for");
}

#[test]
fn the_database_is_found_where_distributions_put_it() {
    for relative in PCI_IDS_PATHS {
        let (root, source) = scratch();
        write(&root, &format!("usr/share/{relative}"), DATABASE);
        let mut pci_ids = PciIds::new(&source);
        let name = find(root.path(), Some("1002:13C0"), None, &mut pci_ids);
        assert_eq!(
            name.unwrap().unwrap().name,
            "Granite Ridge [Radeon Graphics]",
            "{relative}"
        );
    }
}

#[test]
fn without_a_name_or_database_there_is_none() {
    let (root, source) = scratch();
    let mut pci_ids = PciIds::new(&source);
    assert_eq!(
        find(root.path(), Some("1002:7550"), None, &mut pci_ids),
        None
    );
    assert_eq!(find(root.path(), None, None, &mut pci_ids), None);
}

#[test]
fn an_unreadable_name_or_database_is_unavailable() {
    let directory = Unavailable::Unreadable(ErrorKind::IsADirectory);
    let (root, source) = scratch();
    std::fs::create_dir_all(root.path().join("dev/product_name")).unwrap();
    let mut pci_ids = PciIds::new(&source);
    assert_eq!(
        find(
            &root.path().join("dev"),
            Some("1002:7550"),
            None,
            &mut pci_ids
        ),
        Some(Err(directory))
    );

    std::fs::create_dir_all(root.path().join("usr/share/hwdata/pci.ids")).unwrap();
    write(&root, "usr/share/misc/pci.ids", DATABASE);
    assert_eq!(
        find(root.path(), Some("1002:7550"), None, &mut pci_ids),
        Some(Err(directory)),
        "the first database there is the one read"
    );
}
