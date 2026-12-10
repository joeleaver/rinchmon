# doc-intel-laptop

Not captured: built by hand from kernel documentation and driver source,
for a laptop with Intel graphics and a sleeping NVIDIA GPU on `nouveau`,
which the capture machine (`desktop-32-threads`, AMD only) can't show.
Values are plausible, not measured.

- `sys/class/drm/card0`: the Alder Lake-P iGPU (`8086:46A6`) on `i915`,
  awake. Its actual frequency, `gt_act_freq_mhz`, and its limits,
  `gt_min_freq_mhz` and `gt_max_freq_mhz`, are the files `i915` writes on
  the card (`drivers/gpu/drm/i915/gt/intel_gt_sysfs_pm.c`). It has no hwmon
  chip: `i915` registers one on discrete GPUs only (`i915_hwmon_register`
  returns early unless `IS_DGFX`, `drivers/gpu/drm/i915/i915_hwmon.c`),
  and writes no busy share, power or memory of its own.
- `sys/class/drm/card1`: a GA107M, GeForce RTX 3050 Ti Mobile
  (`10DE:25A0`), on `nouveau`, runtime-suspended (`power/runtime_status` is `suspended`,
  `Documentation/ABI/testing/sysfs-devices-power`). Its hwmon chip,
  `hwmon2`, has the files `nouveau` creates
  (`drivers/gpu/drm/nouveau/nouveau_hwmon.c`): `temp1_input` with `_max`,
  `_crit` and `_emergency` (each with `_hyst`), `in0_input` labelled
  `GPU core` with `_min` and `_max`, and `update_interval`. There is no
  `power1_input`, which needs a current sensor (`iccsense`) the board
  lacks, no fan, and no busy share.
- `sys/class/drm/card*/device/drm`: each card's nodes, `cardN` and
  `renderD12x`, with their `dev` numbers (major 226, `Documentation/
  admin-guide/devices.txt`), and the connector `card0-eDP-1`.
- `sys/class/hwmon`: `acpitz` (`hwmon0`), the hwmon side of an ACPI
  thermal zone (`drivers/thermal/thermal_hwmon.c`: `temp1_input` and
  `temp1_crit`), whose `device` is in the `thermal` class with `type`
  `acpitz`; `coretemp` (`hwmon1`) for an Alder Lake-P, a package sensor
  and one per core, numbered as the cores' ids are
  (`Documentation/hwmon/coretemp.rst`); and the `nouveau` chip as
  `hwmon2`, whose `device` is the card.
- `proc/<pid>/fd` and `proc/<pid>/fdinfo`: three processes holding DRM
  files, with the keys of `Documentation/gpu/drm-usage-stats.rst` as
  `i915` writes them (`drivers/gpu/drm/i915/i915_drm_client.c`: classes
  `render`, `copy`, `video` and `video-enhance`, with
  `drm-engine-capacity-video` for a part with two video engines).
  - 1200 (`kwin_wayland`): `card0` as client 40, idle, and `renderD128`
    twice (fds 14 and 15, one `dup`ed file) as client 41; also `/dev/null`
    and a socket, which are not DRM files.
  - 2100 (`firefox`): `renderD128` as client 57.
  - 3300 (`glxgears`): `renderD129`, on `nouveau`, whose `fdinfo` has only
    the generic keys every file has (`Documentation/filesystems/proc.rst`):
    `nouveau` writes no engine keys.
- `usr/share/hwdata/pci.ids`: the database's header and the lines naming
  both GPUs.
