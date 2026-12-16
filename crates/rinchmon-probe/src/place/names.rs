//! The forms the kernel names devices in, as the steps of a device's path
//! under `/sys/devices` show them. Each cites where the kernel makes it.

/// Whether `text` is one or more decimal digits.
fn is_decimal(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether `text` is `min` or more lowercase hexadecimal digits, and at
/// most `max`.
fn is_hex(text: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether `name` is `prefix` and a decimal number: an instance the
/// kernel numbered (`host0`, `nvme1`, `virtio2`, `usb3`, `ata4`, `mmc5`).
pub(super) fn is_numbered(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(is_decimal)
}

/// Whether `name` is a PCI root bus, `pci<domain>:<bus>`
/// (`pci_register_host_bridge` in `drivers/pci/probe.c`: `"pci%04x:%02x"`,
/// so a domain may have more than four digits).
pub(super) fn is_pci_root(name: &str) -> bool {
    name.strip_prefix("pci")
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(domain, bus)| is_hex(domain, 4, 8) && is_hex(bus, 2, 2))
}

/// Whether `name` is a PCI device's address,
/// `<domain>:<bus>:<device>.<function>` (`pci_setup_device` in
/// `drivers/pci/probe.c`: `"%04x:%02x:%02x.%d"`).
pub(super) fn is_pci_address(name: &str) -> bool {
    let mut parts = name.splitn(3, ':');
    let (Some(domain), Some(bus), Some(slot)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let Some((device, function)) = slot.split_once('.') else {
        return false;
    };
    is_hex(domain, 4, 8)
        && is_hex(bus, 2, 2)
        && is_hex(device, 2, 2)
        && function.len() == 1
        && function.bytes().all(|byte| (b'0'..=b'7').contains(&byte))
}

/// Whether `name` is a USB device, `<bus>-<port>[.<port>]…`: its bus
/// number and the ports from the root hub down (`usb_alloc_dev` in
/// `drivers/usb/core/usb.c`: `"%d-%s"`, the bus number and `devpath`).
pub(super) fn is_usb_device(name: &str) -> bool {
    name.split_once('-')
        .is_some_and(|(bus, ports)| is_decimal(bus) && ports.split('.').all(is_decimal))
}

/// Whether `name` is an interface of a USB device,
/// `<device>:<configuration>.<interface>` (`usb_set_configuration` in
/// `drivers/usb/core/message.c`: `"%d-%s:%d.%d"`).
pub(super) fn is_usb_interface(name: &str) -> bool {
    name.split_once(':').is_some_and(|(device, rest)| {
        is_usb_device(device)
            && rest
                .split_once('.')
                .is_some_and(|(config, interface)| is_decimal(config) && is_decimal(interface))
    })
}

/// A USB device's or interface's ports and what follows them, without its
/// bus number: `2.3:1.0` from `1-2.3:1.0`. `None` for a name of neither
/// form. The bus number is given to root hubs in the order they register
/// (`usb_register_bus` in `drivers/usb/core/hcd.c`), so another controller
/// found first changes it; udev's `path_id` drops it too.
pub(super) fn usb_ports(name: &str) -> Option<&str> {
    (is_usb_device(name) || is_usb_interface(name))
        .then(|| name.split_once('-').map(|(_, ports)| ports))
        .flatten()
}

/// The USB revision a root hub's `speed` says it runs: 1 for 1.5 and 12
/// Mbit/s, 2 for 480, 3 for 5000, 10000 and 20000; `None` for anything
/// else, such as `Unknown`. The stable ABI documents `speed` as "Speed the
/// device is connected with to the usb-host in Mbit / second. IE one of
/// 1.5 / 12 / 480 / 5000" (`Documentation/ABI/stable/sysfs-bus-usb`,
/// since 2.6.18), and `Documentation/ABI/testing/sysfs-bus-usb` adds
/// 10000 and 20000 (the USB 3.1 and 3.2 rates). A root hub's speed is its
/// controller's (`usb_add_hcd` in `drivers/usb/core/hcd.c`), so the USB 2
/// and USB 3 root hubs of one xHCI controller read 480 and 5000 or more.
pub(super) fn usb_revision(speed: &str) -> Option<u8> {
    match speed {
        "1.5" | "12" => Some(1),
        "480" => Some(2),
        "5000" | "10000" | "20000" => Some(3),
        _ => None,
    }
}

/// Whether `name` is a SCSI target, `target<host>:<channel>:<id>`
/// (`scsi_alloc_target` in `drivers/scsi/scsi_scan.c`).
pub(super) fn is_scsi_target(name: &str) -> bool {
    name.strip_prefix("target")
        .is_some_and(|rest| numbers(rest) == Some(3))
}

/// A SCSI device's `<channel>:<id>:<lun>`, from its name
/// `<host>:<channel>:<id>:<lun>` (`scsi_sysfs_device_initialize` in
/// `drivers/scsi/scsi_sysfs.c`: `"%d:%d:%d:%llu"`): everything after the
/// host's number, which the kernel gives hosts in the order they come.
pub(super) fn scsi_position(name: &str) -> Option<&str> {
    let (host, position) = name.split_once(':')?;
    (is_decimal(host) && numbers(position) == Some(3)).then_some(position)
}

/// How many decimal numbers `text` is, separated by `:`; `None` when
/// any part is not one.
fn numbers(text: &str) -> Option<usize> {
    let mut count = 0;
    for part in text.split(':') {
        if !is_decimal(part) {
            return None;
        }
        count += 1;
    }
    Some(count)
}

/// Whether `name` is an MMC or SD card, `<host>:<rca>`: its host's name
/// and its relative card address, four hex digits (`mmc_add_card` in
/// `drivers/mmc/core/bus.c`: `"%s:%04x"`).
pub(super) fn is_mmc_card(name: &str) -> bool {
    name.split_once(':')
        .is_some_and(|(host, rca)| is_numbered(host, "mmc") && is_hex(rca, 4, 4))
}

/// An SDIO function's number, from its name `<card>:<function>`
/// (`sdio_init_func` in `drivers/mmc/core/sdio_bus.c`: `"%s:%d"`).
pub(super) fn sdio_function(name: &str) -> Option<&str> {
    let (card, function) = name.rsplit_once(':')?;
    (is_mmc_card(card) && is_decimal(function)).then_some(function)
}

/// The name a platform device was registered under, when the kernel
/// numbered it itself: `<name>.<id>.auto` (`PLATFORM_DEVID_AUTO`, given
/// in the order devices come, in `platform_device_add` in
/// `drivers/base/platform.c`). Other platform devices are `<name>` or
/// `<name>.<id>` with the id chosen by the code or firmware that made them,
/// or named for their device tree node (`of_device_make_bus_id` in
/// `drivers/of/platform.c`, such as `fe320000.mmc`).
pub(super) fn auto_numbered(name: &str) -> Option<&str> {
    let (stem, id) = name.strip_suffix(".auto")?.rsplit_once('.')?;
    (!stem.is_empty() && is_decimal(id)).then_some(stem)
}

/// An eMMC area's name, from a disk's kernel name: what follows
/// `mmcblk<N>`, empty for the card's main (user) area, `boot0` and `boot1`
/// for its boot areas (`Documentation/driver-api/mmc/mmc-dev-parts.rst`:
/// "/dev/mmcblkXboot0 and /dev/mmcblkXboot1, where X is the index of the
/// parent /dev/mmcblkX"). `None` for a name not of that form.
pub(crate) fn mmc_area(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("mmcblk")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &rest[digits..])
}

/// Whether `area` is one the kernel documents: the main area (empty), or
/// a boot area. Others (`gp1`, `rpmb`) are not in its documentation.
pub(super) fn is_documented_area(area: &str) -> bool {
    matches!(area, "" | "boot0" | "boot1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernels_name_forms_are_told_apart() {
        assert!(is_pci_root("pci0000:00") && is_pci_root("pci10000:e0"));
        assert!(!is_pci_root("pci0000") && !is_pci_root("pcie"));
        assert!(is_pci_address("0000:3d:00.0") && is_pci_address("10000:e1:00.7"));
        assert!(!is_pci_address("0000:3d:00.8") && !is_pci_address("0000:3d:00"));
        assert!(is_usb_device("1-2") && is_usb_device("3-1.4.2"));
        assert!(!is_usb_device("1-") && !is_usb_device("usb1") && !is_usb_device("1-2:1.0"));
        assert!(is_usb_interface("1-1.4:1.0") && !is_usb_interface("1-1.4:1"));
        assert_eq!(usb_ports("1-2.3"), Some("2.3"));
        assert_eq!(usb_ports("12-1:1.0"), Some("1:1.0"));
        assert_eq!(usb_ports("usb1"), None);
        assert_eq!(usb_ports("1-1.4:1"), None);
        assert_eq!(usb_revision("480"), Some(2));
        assert_eq!(usb_revision("1.5"), Some(1));
        assert_eq!(usb_revision("20000"), Some(3));
        assert_eq!(usb_revision("Unknown"), None);
        assert_eq!(usb_revision("53.3-480"), None);
        assert!(is_scsi_target("target6:0:0") && !is_scsi_target("target6:0"));
        assert_eq!(scsi_position("6:0:0:1"), Some("0:0:1"));
        assert_eq!(scsi_position("6:0:0"), None);
        assert!(is_mmc_card("mmc1:aaaa") && !is_mmc_card("mmc1:aaa") && !is_mmc_card("mmc1"));
        assert_eq!(sdio_function("mmc0:0001:2"), Some("2"));
        assert_eq!(sdio_function("mmc0:0001"), None);
        assert_eq!(auto_numbered("xhci-hcd.3.auto"), Some("xhci-hcd"));
        assert_eq!(auto_numbered("serial8250"), None);
        assert_eq!(auto_numbered("fe320000.mmc"), None);
        assert!(is_numbered("host12", "host") && !is_numbered("host", "host"));
    }

    #[test]
    fn an_emmc_area_is_what_follows_its_cards_index() {
        assert_eq!(mmc_area("mmcblk0"), Some(""));
        assert_eq!(mmc_area("mmcblk12boot1"), Some("boot1"));
        assert_eq!(mmc_area("mmcblk"), None);
        assert_eq!(mmc_area("sda"), None);
        assert!(is_documented_area("boot0") && !is_documented_area("gp1"));
        assert!(!is_documented_area("rpmb"));
    }
}
