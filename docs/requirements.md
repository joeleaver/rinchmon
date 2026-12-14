# Requirements

Linux 3.14 or later: the first kernel to write `MemAvailable` in
`/proc/meminfo`, which the Memory card is built on. Everything else the
window needs is older: `/proc/stat`, `/proc/diskstats` (the fourteen fields
of Linux 2.6.25), `/proc/self/mountinfo` (2.6.26), `/proc/net/dev`,
`/proc/loadavg`, `/proc/uptime` and `/sys/devices/system/cpu/online`.
rinchmon runs as an ordinary user; nothing it reads needs root or a
capability. Any architecture works: nothing assumes x86.

Each source below is optional. A system without it shows that value as
unavailable, with the reason, or leaves the card or row out.

- **A process's time waiting for a CPU** (the Load tree's Waiting column):
  each thread's `/proc/<pid>/task/<tid>/schedstat`, which kernels built
  with `CONFIG_SCHEDSTATS` write (distribution kernels are). The Load
  card's own Waiting for CPU needs nothing beyond `/proc/stat`.
- **Pressure** card: pressure stall information in `/proc/pressure`,
  Linux 4.20 or later built with `CONFIG_PSI` (some distributions also need
  `psi=1` on the kernel command line).
- **Apps** by systemd unit, with each unit's memory and CPU: the unified
  cgroup v2 hierarchy, mounted as `cgroup2`, with systemd's units in it.
  A unit's CPU comes from its `cpu.stat`, which has existed whether or not
  the cpu controller is on since Linux 4.15, and its memory from
  `memory.current`, written where the memory controller is on. Without
  systemd or cgroup v2, apps are grouped by parent process. An app that
  splits one launch across two units (Chromium and Electron apps move their
  main process into a scope of their own) is shown as one app; apps that
  are still named alike are told apart by when they started, from
  `/proc/stat`'s boot time.
- **Temperatures:** hwmon drivers' sensors in `/sys/class/hwmon`, and
  thermal zones in `/sys/class/thermal` (most ARM boards report their CPU's
  temperature only there). A sensor that is both a thermal zone and a
  hwmon chip's input is shown once, as the chip's.
- **Disk models and kinds:** `/sys/class/block`; **link speed and kind of
  interface:** `/sys/class/net`; **zram:** `/sys/block/zram*/mm_stat`.

