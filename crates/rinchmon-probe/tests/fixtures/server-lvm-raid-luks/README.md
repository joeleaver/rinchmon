An eight-thread x86 server with its storage stacked the way installers
commonly build it, built by hand in the kernel's documented formats. Its
host name is `server`; it has no GPU; `proc/schedstat` is version 15
(Documentation/scheduler/sched-stats.rst) and `proc/pressure` is present
(Documentation/accounting/psi.rst).

- **Storage:** two SATA disks, `sda` and `sdb`, each with two partitions.
  The first partitions make the RAID 1 array `md0`, the second `md1`
  (Documentation/admin-guide/md.rst: `md/level`, `md/raid_disks`,
  `md/array_state`, and the `slaves`/`holders` links of
  Documentation/ABI/stable/sysfs-block). `md1` holds an ext4 `/boot`.
  `md0` holds the LUKS2 mapping `dm-0`, which holds the LVM physical volume
  of volume group `vg0`, whose logical volumes are `dm-1` (`vg0-root`, ext4
  `/`), `dm-2` (`vg0-swap`, the swap device) and `dm-3` (`vg0-home`, xfs
  `/home`). Each `dm-N` has the `dm/name` and `dm/uuid` of
  Documentation/ABI/testing/sysfs-block-dm; the `CRYPT-LUKS2-` and `LVM-`
  uuid prefixes are the ones cryptsetup and LVM give their mappings.
  `proc/diskstats` lists every device, in Documentation/admin-guide/iostats.rst's
  format, and `proc/self/mountinfo` names each mount by its device number
  (proc(5)): 253 for device-mapper, 9 for md.
- **Network:** two wired interfaces of the `igb` driver: `eno1` up at
  1000 Mb/s and `eno2` down with no speed (`-1`), besides loopback
  (Documentation/ABI/testing/sysfs-class-net).
- **Temperatures:** a `coretemp` hwmon chip on the platform bus with the
  package and four cores, each with `max` and `crit` limits
  (Documentation/hwmon/coretemp.rst). The thermal zones are ACPI's `acpitz`,
  with a critical trip and the `hwmon0` child that
  `drivers/thermal/thermal_hwmon.c` makes for it (linked from
  `sys/class/hwmon`), and `x86_pkg_temp`, which gets no hwmon device
  (`drivers/thermal/intel/x86_pkg_temp_thermal.c` sets `no_hwmon`) and
  measures what coretemp's package sensor does
  (Documentation/driver-api/thermal/x86_pkg_temperature_thermal.rst).
- **Processes:** systemd on cgroup v2 (Documentation/admin-guide/cgroup-v2.rst):
  `systemd` in `init.scope`, kernel threads (`PF_KTHREAD` in `stat`'s
  flags), `sshd` in `ssh.service`, two `postgres` processes in
  `postgresql.service`, and a logged-in user's `sshd` and `bash` in
  `user.slice/user-1000.slice/session-3.scope`, with no `user@1000.service`
  (a server without a user manager). Each unit has the `cpu.stat`,
  `memory.current` and `cgroup.procs` files the sampler reads.
- `proc/meminfo` (scaled), `proc/vmstat` and `proc/pressure` are copied
  from `vm-2-threads`.
