# rinchmon

A system monitor for Linux, built with [rinch](https://github.com/joeleaver/rinch).

It aims to be cheap to leave open (small, light on CPU, memory that stays
flat over time) and to show what other monitors don't: where memory goes,
the page cache included, and what a process and all its subprocesses use
together.

Status: early, and not yet released.

## Crates

- [`rinchmon-probe`](crates/rinchmon-probe): reads system and process
  statistics from `/proc` and `/sys`, with no UI and no async runtime.
- [`rinchmon`](crates/rinchmon): the window, its fixed-size histories and
  its SVG graphs.
- [`xtask`](xtask): repository tasks, run as `cargo xtask <task>`.

## Requirements

Linux 3.14 or later: the first kernel to write `MemAvailable` in
`/proc/meminfo`, which the Memory card is built on. Everything else the
window needs is older: `/proc/stat`, `/proc/diskstats` (the fourteen fields
of Linux 2.6.25), `/proc/self/mountinfo` (2.6.26), `/proc/net/dev`,
`/proc/loadavg`, `/proc/uptime` and `/sys/devices/system/cpu/online`.
rinchmon runs as an ordinary user; nothing it reads needs root or a
capability. Any architecture works: nothing assumes x86.

Each source below is optional. A system without it shows that value as
unavailable, with the reason, or leaves the card or row out.

- **Threads waiting for a CPU** (Load card): `/proc/schedstat`, format
  version 15, 16 or 17 (`Documentation/scheduler/sched-stats.rst`), which
  kernels built with `CONFIG_SCHEDSTATS` write (distribution kernels are).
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

### Renderer

The window is drawn on the GPU, through Vulkan, by rinch's GPU renderer
(Vello on wgpu). On a machine where the GPU renderer cannot start (no
Vulkan driver, a virtual machine without a virtual GPU, or only a driver
that renders on the CPU, such as Mesa's lavapipe) rinchmon draws with
rinch's software renderer instead, and says so in its log. To use the
software renderer anyway, set `RINCH_RENDERER=software`.

On a machine with two GPUs, rinch picks the high-performance one, the
discrete GPU, and holds it for as long as the window is open. On a laptop
whose compositor runs on the integrated GPU, that keeps the discrete one
awake (joeleaver/rinch#3364); set `RINCH_RENDERER=software` there until
rinch picks the GPU the compositor uses. Drawing on the GPU also makes
rinchmon one of that GPU's clients, so it appears in its own per-process
GPU figures.

The GPU renderer costs less CPU and memory than the software one, but it
holds some video memory and takes longer to show the first frame.
Measured on one desktop (AMD RX 9070 XT, Mesa RADV, release build,
sampling once a second, 2026-12-11), both renderers side by side for two
minutes with other work running:

| | GPU | Software |
|---|---|---|
| CPU (one core) | 4.2 % | 4.8 % |
| Paint and present, a frame | 2.8 ms | 8.0 ms |
| Memory (PSS) | 44 MB | 52 MB |
| Video memory | 87 MB at start, 110 MB after 45 min | none |
| First frame (median of five) | 166 ms | 97 ms |

Most of the CPU is sampling and layout, which cost the same either way.
The video memory grows in steps with the largest frame drawn so far: rinch
keeps Vello's working buffers at the most a frame has needed.

### GPUs

Every card in `/sys/class/drm` is listed, with its driver's name, whether or
not the driver reports anything else.

Reading a GPU never keeps it awake (drawing on one can: see "Renderer"
above). A runtime-suspended card is not read, since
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

## Icon

rinchmon's logo is a tongue of fire, in the colours its gauges turn when
warm and hot. Its app id is `io.github.joeleaver.rinchmon`, and its icons
are laid out as the freedesktop `hicolor` theme, under
[`assets/icons/hicolor`](assets/icons/hicolor):

- `scalable/apps/io.github.joeleaver.rinchmon.svg`: the logo, in colour.
- `symbolic/apps/io.github.joeleaver.rinchmon-symbolic.svg`: its
  one-colour silhouette, for panels and themes that draw icons in the text
  colour.

The window carries the logo as its icon, rendered from the SVG at build
time. On Wayland a compositor finds a window's icon through the desktop
entry named after its app id. Until rinchmon is installed with a
system-wide entry, rinch writes a copy of the icon to
`$XDG_DATA_HOME/rinch/icons` and a hidden entry naming it to
`$XDG_DATA_HOME/applications` (`~/.local/share` by default) when the window
opens.

## Building

The toolchain is pinned in `rust-toolchain.toml`; rustup installs it.
Building needs fontconfig's development files (`libfontconfig-dev` on
Debian and Ubuntu) and `pkg-config`. The GPU renderer needs nothing more
to build: the Vulkan loader is opened at run time.

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo xtask check-file-sizes   # no Rust file over 600 lines
```

`cargo run -p rinchmon` opens the window. With `--features debug` it also
starts rinch's debug server, which the rinch MCP tools use to inspect,
screenshot and drive it.

## Licence

MIT OR Apache-2.0, at your option.
