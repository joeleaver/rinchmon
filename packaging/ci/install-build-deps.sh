#!/bin/sh
# Installs what `cargo xtask package` needs, on the Ubuntu 22.04 the release
# workflow builds on (.github/workflows/release.yml), as root, from the
# repository's root: the build's C libraries, the packaging tools, rustup
# with the toolchain rust-toolchain.toml pins, and cargo-about.
#
# To build the release packages the same way on any machine with Docker:
#
#   docker run --rm -v "$PWD:/src" -w /src ubuntu:22.04 \
#     sh -c 'packaging/ci/install-build-deps.sh && . "$HOME/.cargo/env" && cargo xtask package --out dist'
set -eu

# rustup-init, pinned by version and checksum.
RUSTUP_VERSION=1.29.3
RUSTUP_SHA256_x86_64=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
RUSTUP_SHA256_aarch64=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282
CARGO_ABOUT_VERSION=0.9.3

export DEBIAN_FRONTEND=noninteractive
apt-get update
# The build: a C toolchain for build scripts, Python for stylo's (rinch's
# CSS engine), and fontconfig, which the binary links. Packaging: dpkg-dev (dpkg-shlibdeps), rpm (rpmbuild), and
# the desktop entry's and metainfo's validators.
apt-get install --yes --no-install-recommends \
  appstream ca-certificates curl desktop-file-utils dpkg-dev file gcc git \
  libc6-dev libfontconfig-dev pkg-config python3 rpm xz-utils

arch=$(uname -m)
case "$arch" in
  x86_64) sum=$RUSTUP_SHA256_x86_64 ;;
  aarch64) sum=$RUSTUP_SHA256_aarch64 ;;
  *) echo "no pinned rustup-init for $arch" >&2; exit 1 ;;
esac
work=$(mktemp -d)
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
  --output "$work/rustup-init" \
  "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/$arch-unknown-linux-gnu/rustup-init"
echo "$sum  $work/rustup-init" | sha256sum --check --strict
chmod +x "$work/rustup-init"
"$work/rustup-init" -y --no-modify-path --profile minimal --default-toolchain none
rm -r "$work"

# rustup writes it, above.
# shellcheck source=/dev/null
. "$HOME/.cargo/env"
# With no argument, rustup installs what rust-toolchain.toml names.
rustup toolchain install
cargo install --locked --features cli --version "$CARGO_ABOUT_VERSION" cargo-about
