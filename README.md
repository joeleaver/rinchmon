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
