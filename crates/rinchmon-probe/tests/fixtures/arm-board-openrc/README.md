A four-core ARM single-board computer running OpenRC, built by hand in the
kernel's documented formats. Its host name is `board`; it has no GPU, no
swap, no scheduler statistics (a kernel built without `CONFIG_SCHEDSTATS`)
and no `/proc/pressure` (built without `CONFIG_PSI`), and no `DirectMap`
lines in `proc/meminfo`, which only x86 kernels print.

- **Storage:** one SD card, `mmcblk0`, with a vfat `/boot` on `mmcblk0p1`
  and an ext4 root on `mmcblk0p2` (block major 179, the MMC driver's, per
  Documentation/admin-guide/devices.txt). Its `device/name` and
  `device/type` follow Documentation/ABI/testing/sysfs-bus-mmc (as
  `drivers/mmc/core/bus.c` prints them).
- **Network:** a wired `eth0` (driver `stmmaceth`) that is up at 1000 Mb/s
  and a wireless `wlan0` (driver `brcmfmac`) that is down, besides loopback
  (Documentation/ABI/testing/sysfs-class-net).
- **Temperatures:** no hwmon driver of its own; three device-tree thermal
  zones, named as Documentation/devicetree/bindings/thermal/thermal-zones.yaml
  requires (`cpu-thermal`, `gpu-thermal`, `soc-thermal`), each with the
  `type`, `temp`, `mode` and `trip_point_N_*` files of
  Documentation/ABI/testing/sysfs-class-thermal. Zones registered from the
  device tree get no hwmon device (`drivers/thermal/thermal_of.c` sets
  `no_hwmon`) unless their sensor driver adds one with
  `devm_thermal_add_hwmon_sysfs()` (as several SoC drivers do). Here
  `soc-thermal`'s did: it carries the `hwmon0` child that
  `drivers/thermal/thermal_hwmon.c` makes (its `name` is the type with `-`
  turned to `_`), linked from `sys/class/hwmon`.
  Cooling devices sit beside the zones, as they do in `sys/class/thermal`.
- **Processes:** copied from the `openrc-no-systemd` fixture: OpenRC's
  `init`, kernel threads, `sshd` and `crond`, with no cgroup v2 hierarchy.
- `proc/meminfo` (scaled), `proc/vmstat` are copied from `vm-2-threads`.
