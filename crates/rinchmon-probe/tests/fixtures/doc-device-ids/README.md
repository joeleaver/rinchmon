# doc-device-ids

Not captured: built by hand from kernel documentation and sources, for the
ways drives and interfaces identify themselves that the capture machine
(`desktop-32-threads`) can't show. Unlike the captured fixtures, each
`device` here is a symbolic link into `sys/devices`, as on a real system,
so a device's place in the device tree can be read.

Block devices (`sys/class/block`):

- `nvme0n1`: an NVMe namespace whose `wwid` is its EUI-64
  (`eui.0025385b71b0a1c2`; `wwid_show` in `drivers/nvme/host/sysfs.c`),
  on the controller `nvme0` under a PCI bridge, which has a `model` and a
  `serial` padded with spaces. `nvme0n1p1` is a partition of it.
- `sda`: a SATA SSD through libata, whose SCSI device has a `wwid` from its
  device identification VPD page (`naa.5002538f4123abcd`;
  `sdev_show_wwid` in `drivers/scsi/scsi_sysfs.c`).
- `sdb`: a USB stick, a SCSI disk through `usb-storage`, with no `wwid` and
  no serial in sysfs: only its place on the USB port.
- `mmcblk0`: an SD card on a platform MMC host, whose card has a `name`
  and a `serial` (`drivers/mmc/core/sd.c`).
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
- `enp0s20f0u1`: a phone's USB tethering (RNDIS), whose driver makes up a
  random address (`addr_assign_type` 1, random).
- `wg0`: a WireGuard interface: virtual, no `device` link and no address
  (`type` 65534, `ARPHRD_NONE`).
- `lo`: loopback.
