# doc-vm

Not captured: built by hand from kernel documentation, for cases the
capture machine (`desktop-32-threads`) can't show. A virtual machine:

- `sys/class/drm/card0`: a `virtio_gpu` card. Its `device` is a
  symbolic link to its virtio device,
  `sys/devices/pci0000:00/0000:00:02.0/virtio1`, not a PCI one, so that
  device's `uevent` has no `PCI_ID` or `PCI_SLOT_NAME`; and it has no
  hwmon chip at all. virtio-pci (`drivers/virtio/virtio_pci_common.c`)
  makes the PCI function that carries the virtio device its parent
  (`vp_dev->vdev.dev.parent = &pci_dev->dev` in `virtio_pci_probe`):
  `0000:00:02.0`, a virtio GPU (`1AF4:1050`: vendor 0x1AF4 and device
  0x1040 plus the virtio device id 16, per the virtio spec's "PCI Device
  Discovery"; class `0x0380`), whose `uevent` is the one `pci_uevent`
  (`drivers/pci/pci-driver.c`) writes. Each device's `subsystem` is a
  link to its bus, `bus/virtio` and `bus/pci`, as `device_add` makes it;
  the bus directories themselves are left out, since only the links'
  last element is read (`Documentation/admin-guide/sysfs-rules.rst`). An
  earlier version of this fixture had a plain `device` directory with
  the virtio `uevent` in it and no PCI parent: the card then had no PCI
  slot to be saved by.
- `sys/class/net/ens3`: a `virtio_net` interface that is up but whose
  `speed` is -1: the host gave it no speed
  (`Documentation/ABI/testing/sysfs-class-net`: -1 is an unknown speed).
  Its `device` is a symbolic link to its virtio device,
  `sys/devices/pci0000:00/0000:00:03.0/virtio0`, as on a real VM, where
  the kernel links a class device to its parent
  (`device_add_class_symlinks` in `drivers/base/core.c`). An earlier
  version of this fixture had a plain `device` directory there instead,
  which no kernel makes: the interface then had no place to be told
  apart by.
- No `sys/class/hwmon` and no PCI ID database.

`lo` has no `speed` file here. On a real system the file is there and the
kernel refuses to read it (`EINVAL`), which the probe reads as no speed; a
plain file can't reproduce that refusal, so the tests see the file missing.
