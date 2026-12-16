<p align="center">
  <img src="assets/icons/hicolor/scalable/apps/io.github.joeleaver.rinchmon.svg" width="96" alt="rinchmon's logo, a tongue of fire">
</p>

<h1 align="center">rinchmon</h1>

<p align="center">A very sexy system monitor.</p>

![rinchmon's main window in the dark theme](docs/screenshots/main-dark.png)

rinchmon shows what your machine is doing and which programs are doing it:
CPU, memory, swap, pressure, disks, network, temperatures and every GPU, on
one screen, with processes grouped by the app they belong to.

It is early: 0.1.0 is its first release.

## Features

**Low memory.** Measured on 2026-12-14 on one desktop (KDE Plasma 6.6,
AMD GPU, between 1,200 and 1,800 processes running), the release build
open beside KDE's System Monitor, read from `/proc/<pid>/smaps_rollup`
once a minute for five minutes:

| | RSS | PSS |
|---|---|---|
| rinchmon | 68–71 MB | 59–62 MB |
| KDE System Monitor 6.6.6 | 309–320 MB | 200–209 MB |
| its `ksystemstats` daemon | 38 MB | 10 MB |

rinchmon reads `/proc` and `/sys` itself and needs no daemon. Its history
lives in fixed-size rings, a sample allocates nothing once the system is
steady, and a soak test in CI fails if the heap grows over time.

**A concise view.** Processes are grouped by the app they belong to, by
systemd unit where there is one and by parent process where there isn't, so
a browser and its dozens of processes are one row. The Load and Memory
cards each list apps by what they cost. Each card has a Simple mode, only
the apps, and an Advanced mode that opens each app to its processes, with
every figure and a filter you type into. The Memory card shows where memory
goes, the page cache and zram included, and each app's total counts all of
its processes. Along the top, dials show CPU, memory, swap, GPU, video
memory and IO, with rings for pressure and small graphs for disk and
network.

**Built on [rinch](https://github.com/joeleaver/rinch).** rinch is a Rust
GUI framework: HTML and CSS for layout, fine-grained reactive signals, and
a native renderer (Vello on the GPU, tiny-skia on the CPU), with no web
view.

Also:

- Details for a process, from a row's right-click menu: its history, a
  memory breakdown down to each mapping, open files and sockets, threads,
  environment and limits, as far as the kernel lets you read them.
- Process actions: end, kill, stop, continue, send a signal, change
  priority, or end or kill a whole tree. Signals go through pidfds, so a
  pid the kernel has reused is never hit. rinchmon acts with your own
  rights, so as an ordinary user only on your own processes, and never
  asks for root.
- A card for each GPU: how busy, video memory, clock, power and
  temperatures, from amdgpu, i915, xe, nouveau, NVIDIA's driver, and
  whatever other drivers report, and the apps holding the most of its
  VRAM. A card that is asleep is left asleep. See
  [docs/gpus.md](docs/gpus.md).
- Any Linux system: any architecture, kernel 3.14 or later, no root.
  Something a machine lacks is shown as unavailable or left out, never
  guessed. See [docs/requirements.md](docs/requirements.md).
- Light and dark themes.

![The Details dialog for a process](docs/screenshots/details-dark.png)

## Install

rinchmon has an apt repository and a dnf and zypper repository, for x86_64
and aarch64: add one once, and new releases arrive with the system's
updates. Its page, [joeleaver.github.io/rinchmon](https://joeleaver.github.io/rinchmon/),
has the same commands.

**Debian 12 and later, Ubuntu 22.04 LTS and later:**

```bash
sudo wget -O /etc/apt/sources.list.d/rinchmon.sources https://joeleaver.github.io/rinchmon/rinchmon.sources
sudo apt update && sudo apt install rinchmon
```

**Fedora, AlmaLinux and RHEL 10:**

```bash
sudo curl --create-dirs -fsSLo /etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon https://joeleaver.github.io/rinchmon/key.asc
sudo curl -fsSLo /etc/yum.repos.d/rinchmon.repo https://joeleaver.github.io/rinchmon/rinchmon.repo
sudo dnf install rinchmon
```

**openSUSE Tumbleweed:**

```bash
sudo curl --create-dirs -fsSLo /etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon https://joeleaver.github.io/rinchmon/key.asc
sudo curl -fsSLo /etc/zypp/repos.d/rinchmon.repo https://joeleaver.github.io/rinchmon/rinchmon-zypper.repo
sudo rpm --import /etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon
sudo zypper install rinchmon
```

The repository and its packages are signed by the key
[`packaging/repository/key.asc`](packaging/repository/key.asc), fingerprint
`06B5 695B 0696 7379 A144  8D32 664C E11A 8D3D BD48`; apt, dnf and zypper
check every signature. zypper asks once to trust a key it has not
seen; `rpm --import` above trusts this one, so it does not ask. RHEL 9 and openSUSE Leap 15 are older than glibc
2.35, which the packages need, and are not supported.

Each release also has its packages attached to its
[GitHub release](https://github.com/joeleaver/rinchmon/releases), with a
`SHA256SUMS` file. To build rinchmon from source instead, see
[Building](#building).

- **A downloaded `.deb` or `.rpm`:** `sudo apt install
  ./rinchmon_<version>-1_amd64.deb` (or `arm64`), `sudo dnf install
  ./rinchmon-<version>-1.x86_64.rpm` (or `zypper install`). From 0.1.1 on,
  the package adds the repository above by itself, so later releases come
  as updates.
- **Arch Linux:** the PKGBUILDs in [`packaging/arch`](packaging/arch):
  `rinchmon` builds from source, `rinchmon-bin` repackages the release's
  tarball.
- **Anywhere else:** `rinchmon-<version>-<arch>-linux.tar.gz` holds the same
  files under `usr/`, to copy to `/usr` or `/usr/local`.

Each installs the binary, the desktop entry (rinchmon is listed under
System), the icons, the AppStream metadata, a manual page and the licences.
The libraries rinchmon opens at run time come as dependencies: libxkbcommon
always, and the Wayland, X11 and Vulkan libraries as recommended ones, since
a Wayland session needs no X11 library and the software renderer needs no
Vulkan. [`docs/packaging.md`](docs/packaging.md) says how the packages are
made, and how to build them yourself (`cargo xtask package`).

## Building

The toolchain is pinned in `rust-toolchain.toml`; rustup installs it.
Building needs fontconfig's development files (`libfontconfig-dev` on
Debian and Ubuntu) and `pkg-config`. The GPU renderer needs nothing more
to build: the Vulkan loader is opened at run time.

```sh
cargo build --release -p rinchmon
./target/release/rinchmon
```

For development:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo xtask check-file-sizes   # no Rust file over 600 lines
```

With `--features debug`, rinchmon also starts rinch's debug server, which
the rinch MCP tools use to inspect, screenshot and drive the window.

The workspace has three crates:

- [`rinchmon-probe`](crates/rinchmon-probe): reads system and process
  statistics from `/proc` and `/sys`, with no UI and no async runtime.
- [`rinchmon`](crates/rinchmon): the window.
- [`xtask`](xtask): repository tasks, run as `cargo xtask <task>`.

## Renderer

The window is drawn on the GPU, through Vulkan, by rinch's GPU renderer
(Vello on wgpu). On a machine where the GPU renderer cannot start (no
Vulkan driver, a virtual machine without a virtual GPU, or only a driver
that renders on the CPU, such as Mesa's lavapipe) rinchmon draws with
rinch's software renderer instead, and says so in its log. To use the
software renderer anyway, set `RINCH_RENDERER=software`.

On a machine with more than one GPU, rinch draws on the system's GPU: the
first hardware GPU, integrated or discrete, in the order the platform lists
them (joeleaver/rinch#3364). On Linux, Mesa's device-select Vulkan layer
puts first the GPU the compositor (Wayland) or X server draws with, so on a
laptop whose desktop runs on the integrated GPU, rinchmon does too, and the
discrete GPU can stay asleep; `DRI_PRIME=1` puts the other GPU first. To
choose by kind instead, set `RINCH_GPU_PREFERENCE` to `low-power` (the
integrated GPU) or `high-performance` (the discrete GPU, which it then
keeps awake while the window is open); either overrides `DRI_PRIME`, and
`system` is the default. A GPU driver that renders on the CPU never wins
over a hardware GPU, and where it is all there is, rinchmon uses the
software renderer, as above. Drawing on the GPU also makes rinchmon one of
that GPU's clients, so it appears in its own per-process GPU figures.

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

These figures come from an earlier build and a different run than the
comparison under [Features](#features), which is why the memory figures
differ.

## Icon

The logo is a tongue of fire. Its app id is `io.github.joeleaver.rinchmon`;
see [docs/icon.md](docs/icon.md) for the icon files.

## Licence

MIT OR Apache-2.0, at your option.
