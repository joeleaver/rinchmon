# doc-vm

Not captured: built by hand from kernel documentation, for cases the
capture machine (`desktop-32-threads`) can't show. A virtual machine:

- `sys/class/drm/card0`: a `virtio_gpu` card. Its device is a virtio
  device, not a PCI one, so its `uevent` has no `PCI_ID`; and it has no
  hwmon chip at all.
- `sys/class/net/ens3`: a `virtio_net` interface that is up but whose
  `speed` is -1: the host gave it no speed
  (`Documentation/ABI/testing/sysfs-class-net`: -1 is an unknown speed).
- No `sys/class/hwmon` and no PCI ID database.
