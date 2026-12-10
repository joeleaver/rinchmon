# doc-intel-desktop

Not captured: built by hand from kernel documentation, for cases the
capture machine (`desktop-32-threads`, AMD only) can't show. Values are
plausible, not measured.

- `sys/class/drm/card0`: an Intel Arc A770 on `i915`. No `product_name`
  (that is amdgpu's). Its actual frequency is `gt_act_freq_mhz` on the
  card (`drivers/gpu/drm/i915/gt/intel_gt_sysfs_pm.c`). Its hwmon chip
  writes the attributes in
  `Documentation/ABI/testing/sysfs-driver-intel-i915-hwmon`: `power1_max`
  (the sustained limit, PL1), `power1_rated_max`, `power1_max_interval`,
  `power1_crit`, `energy1_input` and `in0_input`, and no power reading:
  power is taken from the energy counter's rise between samples.
- `sys/class/hwmon`: `coretemp` (`temp1_crit` and `temp1_max`), an
  `nct6775`-family Super I/O chip whose temperature has `temp1_max` and
  `temp1_max_hyst` but no `temp1_crit` (`Documentation/hwmon/nct6775.rst`),
  the GPU's `i915` chip, and `drivetemp` on a SATA hard disk
  (`Documentation/hwmon/drivetemp.rst`: `temp1_input`, `temp1_min`,
  `temp1_max`, `temp1_lcrit` and `temp1_crit`), whose `device` is the
  SCSI disk (`type` 0) holding `block/sda`.
- `sys/class/net`: `enp5s0` (igc) up at 2500 Mbit/s, and `eno1` (e1000e)
  with its link down, whose `speed` is -1
  (`Documentation/ABI/testing/sysfs-class-net`).
- `usr/share/hwdata/pci.ids`: the database's header and Intel's A770 line,
  where Fedora and Arch install it.

`lo` has no `speed` file here. On a real system the file is there and the
kernel refuses to read it (`EINVAL`), which the probe reads as no speed; a
plain file can't reproduce that refusal, so the tests see the file missing.
