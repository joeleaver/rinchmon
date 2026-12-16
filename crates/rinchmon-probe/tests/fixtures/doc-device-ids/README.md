# doc-device-ids

Not captured: built by hand from kernel documentation and sources, for the
ways drives and interfaces identify themselves that the capture machine
(`desktop-32-threads`) can't show. Unlike the captured fixtures, each
`device` here is a symbolic link into `sys/devices`, as on a real system,
so a device's place in the device tree can be read.

Block devices (`sys/class/block`):

- `nvme0n1` and `nvme0n2`: two namespaces of one NVMe controller, `nsid`
  1 and 2 (`nvme_ns_attrs` in `drivers/nvme/host/sysfs.c`), each with
  its own `wwid`, an EUI-64 (`eui.0025385b71b0a1c2`; `wwid_show`). The
  controller `nvme0` is under a PCI bridge and has a `model` and a
  `serial` padded with spaces. `nvme0n1p1` is a partition of the first:
  its entry has a `partition` number (`part_partition_show` in
  `block/partitions/core.c`), and the disk's own entry holds a directory
  for it, as `/sys/block/<disk>/<partition>` does
  (`Documentation/ABI/stable/sysfs-block`).
- `sda` and `sdc`: SATA drives through libata on ports 1 and 2 of one
  controller (`ata1` and `ata2`, each with its `ata_port/ataX/port_no`,
  `Documentation/ABI/testing/sysfs-ata`). Each SCSI device has a `wwid`
  from its device identification VPD page (`sdev_show_wwid` in
  `drivers/scsi/scsi_sysfs.c`): `sda`'s an NAA name
  (`naa.5002538f4123abcd`), `sdc`'s a T10 vendor id, which holds spaces
  (`t10.ATA     WDC WD40EFRX-68N32N0 …`).
- `sdb`: a USB stick behind a hub on port 2 (`1-2`, the stick on its
  port 3, `1-2.3`), a SCSI disk through `usb-storage`, with no `wwid` and
  no serial in sysfs: only its place. Its controller, `0000:00:14.0`, is
  an xHCI controller with two root hubs, as `usb_create_shared_hcd` in
  `drivers/usb/host/xhci-pci.c` makes them: `usb1` for its USB 2 ports
  and `usb2` for its USB 3 ports, each with the `speed` the stable ABI
  documents (`Documentation/ABI/stable/sysfs-bus-usb`), 480 and 10000
  Mbit/s.
- `mmcblk0`: an SD card on a platform MMC host (each platform device
  has its `subsystem` link to `sys/bus/platform`, as `device_add` makes
  it), whose card has a `name`
  and a `serial` (`drivers/mmc/core/sd.c`).
- `mmcblk1`, `mmcblk1boot0` and `mmcblk1boot1`: an eMMC's main area and
  its two boot areas (`Documentation/driver-api/mmc/mmc-dev-parts.rst`),
  all three linked to the one card, which has a `name` and a `serial`.
- `vda`: a virtio disk given a serial by the host (`serial_show` in
  `drivers/block/virtio_blk.c`, a disk attribute).
- `vdb`: a virtio disk with no serial: only its place.
- `loop0`: a loop device, made in software, with no `device` link.

Interfaces (`sys/class/net`; `Documentation/ABI/testing/sysfs-class-net`
for `addr_assign_type`, whose values are `NET_ADDR_*` in
`include/linux/netdevice.h`):

- `eno1`: wired Ethernet on PCI, its address read from the hardware
  (`addr_assign_type` 0, permanent).
- `wlp2s0`: Wi-Fi whose address was set by user space for privacy
  (`addr_assign_type` 3, set).
- `enp0s20f0u1`: a USB NIC, a phone's USB tethering (RNDIS) on the
  xHCI controller's USB 2 port 1 (`1-1:1.0`), whose driver makes up a random address
  (`addr_assign_type` 1, random).
- `wg0`: a WireGuard interface: virtual, no `device` link and no address
  (`type` 65534, `ARPHRD_NONE`).
- `lo`: loopback.
