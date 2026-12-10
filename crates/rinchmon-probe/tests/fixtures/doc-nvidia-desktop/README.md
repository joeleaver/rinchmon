# doc-nvidia-desktop

Not captured: built by hand, for a desktop whose GPU runs NVIDIA's own
driver, which the capture machine (`desktop-32-threads`, AMD only) can't
show. Values are plausible, not measured.

- `sys/class/drm/card0`: a GeForce RTX 4090 (`10DE:2684`) bound to
  `nvidia` (`DRIVER=nvidia` and `PCI_SLOT_NAME` in its `device/uevent`),
  awake, with its nodes `card0` and `renderD128` under `device/drm` and
  the connector `card0-DP-1`. NVIDIA's driver, closed or open
  (`open-gpu-kernel-modules`), registers no hwmon chip and writes no busy
  share, memory or power files in sysfs: what it reports, it reports
  through NVML (`libnvidia-ml.so.1`), which reads the hardware rather than
  files. A fixture can't hold NVML, so in tests the card reads as a system
  without the library does, and the library's values come from a fake
  (`src/gpu/nvml_tests.rs`).
- `sys/class/hwmon`: only `coretemp` (`Documentation/hwmon/coretemp.rst`),
  a package sensor and eight cores.
- `usr/share/hwdata/pci.ids`: the database's header and the 4090's line.
