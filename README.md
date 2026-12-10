# rinchmon

A system monitor for Linux, built with [rinch](https://github.com/joeleaver/rinch).

It aims to be cheap to leave open (small, light on CPU, memory that stays
flat over time) and to show what other monitors don't: where memory goes,
the page cache included, and what a process and all its subprocesses use
together.

Status: early. The probe library is being written. The window shows its
graphs fed by a made-up source until the probe is wired in.

## Crates

- [`rinchmon-probe`](crates/rinchmon-probe): reads system and process
  statistics from `/proc` and `/sys`, with no UI and no async runtime.
- [`rinchmon`](crates/rinchmon): the window, its fixed-size histories and
  its SVG graphs.
- [`xtask`](xtask): repository tasks, run as `cargo xtask <task>`.

## Requirements

### GPUs

Every card in `/sys/class/drm` is listed, with its driver's name, whether or
not the driver reports anything else.

rinchmon never keeps a GPU awake. A runtime-suspended card is not read, since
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

## Building

The toolchain is pinned in `rust-toolchain.toml`; rustup installs it.
Building needs fontconfig's development files (`libfontconfig-dev` on
Debian and Ubuntu) and `pkg-config`.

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
