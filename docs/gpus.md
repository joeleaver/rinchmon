# GPUs

Every card in `/sys/class/drm` is listed, with its driver's name, whether or
not the driver reports anything else.

Reading a GPU never keeps it awake (drawing on one can: see "Renderer" in the
[README](../README.md#renderer)). A runtime-suspended card is not read, since
reading it would wake it, and shows as asleep. Many of a driver's values
take a runtime-PM reference to read, which restarts the card's autosuspend
timer; on a card under runtime PM (`power/control` is `auto`) they are read
no more often than about one and a half autosuspend delays, while it is
awake, and the card says how often. So a GPU that sleeps when idle, such as
a laptop's discrete GPU, shows its values updating only while something
else is using it. Which values update slowly, on such a card:

- **amdgpu:** all but VRAM (its sensors and hwmon chip take a reference).
- **i915** (Intel integrated and discrete): the clock and the hwmon chip's
  power and sensors. How busy it is still updates every second: its
  clients' `fdinfo` takes no reference.
- **xe:** everything, how busy it is included.
- **nvidia:** everything. Opening NVML attaches every NVIDIA card, so it
  is opened only while all of them are awake and due a read, and closed
  after it: their values update at the slowest of their paces. It is kept
  open only when none of them can runtime suspend.
- **nouveau:** its hwmon chip takes no reference, and updates every second.
- **Any other driver:** everything, since nothing says its reads take no
  reference.

So on a typical hybrid laptop the discrete GPU's figures move every 15
seconds or so (with the default 10 s delay), and the integrated Intel
GPU's busy figure every second.

What each driver gives:

- **amdgpu:** how busy (`gpu_busy_percent`) and VRAM (`mem_info_vram_*`)
  from the device's attributes; temperatures, power, power cap, fan and
  clock from its hwmon chip.
- **i915 and xe** (Intel): the clock from the driver's frequency files
  (i915's `gt_act_freq_mhz`; xe's `tile0/gt0/freq0/act_freq`). On a
  discrete card, power from its hwmon chip's energy counter and the power
  limit and temperatures from the same chip (`i915` registers it on
  discrete cards only; temperatures since Linux 6.12 on i915 and 6.15 on
  xe). Integrated graphics have no hwmon chip, and no power or VRAM.
- **nvidia** (NVIDIA's driver, closed or open): busy, VRAM, power, power
  limit, clock and temperature through NVML, `libnvidia-ml.so.1`, which the
  driver's packages install. It is opened at run time when an `nvidia`
  card is awake, and is no build dependency; without it each value says it
  needs the library.
- **nouveau** and any other driver: whatever its hwmon chip reports.
- **How busy, for a driver that writes no figure of its own** (i915, xe,
  and drivers of ARM GPUs such as panfrost, panthor, msm and v3d): from
  the engine time its DRM clients report in `/proc/<pid>/fdinfo`
  (`Documentation/gpu/drm-usage-stats.rst`; i915 since Linux 5.19, xe
  since 6.11). Only your own processes' files can be read, so the figure
  leaves out other users' work, and the card says so.


## Who holds the VRAM

Each GPU's card lists the apps holding the most of its VRAM, largest first,
an app's processes together as in the app trees; then how much the others
hold, and how much of the card's used VRAM none of them accounts for. The
Memory tree's Advanced view has a VRAM column (all GPUs together), and a
row's name card splits it by GPU. The figure is resident VRAM.

- **From the DRM clients' `fdinfo`** (`Documentation/gpu/drm-usage-stats.rst`):
  the `drm-resident-<region>` keys (or `drm-memory-<region>`, the older
  name amdgpu still writes) of the regions that are the card's own memory:
  amdgpu's `vram`, xe's `vram0`, `vram1`… and discrete i915's `local0`,
  `local1`…, on kernels whose driver writes them. The memory the firmware
  sets aside from it (xe's `stolen`, i915's `stolen-local0`) is not
  counted, so it falls under not accounted for. Unless rinchmon runs as
  root (with the privilege to trace every process), only your own
  processes' files can be read, so the list leaves out other users'
  processes and the display server's when it runs as another user, and
  the card's heading says the list is yours. It says so whenever the last
  look through the processes read none of another user's, or failed on
  one: with `/proc` mounted `hidepid=invisible`, other users' processes
  are not even listed. Memory the kernel and driver hold
  themselves is in no process's files: with other users' processes, that
  is what the card counts as not accounted for. A client open in several
  processes (handed to a child, or across `fork`) is counted once, under
  the lowest pid holding it. A buffer
  shared between clients counts in full in each, as the driver writes it,
  so an app's figure can include memory another app holds too, and when
  the apps together hold more than the card uses, nothing is shown as not
  accounted for.
- **On NVIDIA's driver**, from NVML's lists of the compute and graphics
  processes running on each card, which cover every user's processes.
- **Any other driver** (nouveau, the ARM GPUs' drivers) and Intel's
  integrated graphics, whose memory is the system's, report none, and the
  card lists nothing. An AMD APU's VRAM carve-out is listed like a
  discrete card's.
