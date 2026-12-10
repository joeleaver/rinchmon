# rinchmon

A system monitor for Linux, built with [rinch](https://github.com/joeleaver/rinch).

It aims to be cheap to leave open (small, light on CPU, memory that stays
flat over time) and to show what other monitors don't: where memory goes,
the page cache included, and what a process and all its subprocesses use
together.

Status: early. The probe library is being written; the window follows.

## Crates

- [`rinchmon-probe`](crates/rinchmon-probe): reads system and process
  statistics from `/proc` and `/sys`, with no UI and no async runtime.

## Building

The toolchain is pinned in `rust-toolchain.toml`; rustup installs it.

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

## Licence

MIT OR Apache-2.0, at your option.
