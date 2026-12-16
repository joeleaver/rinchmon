# doc-vm

Not captured: built by hand from kernel documentation, for cases the
capture machine (`desktop-32-threads`) can't show. A virtual machine:

- `sys/class/drm/card0`: a `virtio_gpu` card. Its device is a virtio
  device, not a PCI one, so its `uevent` has no `PCI_ID`; and it has no
  hwmon chip at all.
- `sys/class/net/ens3`: a `virtio_net` interface that is up but whose
  `speed` is -1: the host gave it no speed
  (`Documentation/ABI/testing/sysfs-class-net`: -1 is an unknown speed).
  Its `device` is a symbolic link to its virtio device,
  `sys/devices/pci0000:00/0000:00:03.0/virtio0`, as on a real VM, where
  the kernel links a class device to its parent
  (`device_add_class_symlinks` in `drivers/base/core.c`). An earlier
  version of this fixture had a plain `device` directory there instead,
  which no kernel makes: the interface then had no place to be told
  apart by. `card0`'s `device` is still a plain directory; nothing here
  reads its place.
- No `sys/class/hwmon` and no PCI ID database.

`lo` has no `speed` file here. On a real system the file is there and the
kernel refuses to read it (`EINVAL`), which the probe reads as no speed; a
plain file can't reproduce that refusal, so the tests see the file missing.
