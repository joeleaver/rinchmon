# rinchmon — agent notes

A rinch-based system monitor for Linux, replacing KDE's System Monitor:
cheap to leave open, no leaks, and the process and memory detail KDE's lacks.
Written in Rust.

## Where things live

- **Plan, design, decisions, knowledge base and tracking** are in Pimble, at
  `Personal/rinchmon`, read through the Pimble MCP tools. Start with its
  Board (what is in flight and what is next) and its Design. It is the only
  copy: don't recreate plan or design files in this repository.
- **This repository** holds the code, its rustdoc, the README, the user
  docs it links to under `docs/`, and these rules.
- **GitHub issues** are for issues filed from outside. Internal work is
  tracked on the Pimble Board.

## Layout

- `crates/rinchmon-probe`: reads `/proc` and `/sys`. No UI, no async
  runtime. Every collector reads through a `Source`, owns and reuses its
  buffers, has a pure parse function, and is tested on files captured from
  real machines under `tests/fixtures/<machine>/`. The `cpu` module is the
  pattern.
- `crates/rinchmon`: the rinch app.
- `xtask`: repository tasks, run as `cargo xtask <task>`.

## How work is run

One session is the project manager: it makes the decisions, briefs the work,
reviews every diff, merges, and keeps Pimble current. Implementation is done
by agents or sub-sessions, one Board card each.

If you were dispatched with a brief: do that card, report what you did and
what you could not verify, and raise a design question instead of deciding
it. Only the project manager writes to Pimble.

## How changes land

**Early days (decided 2026-12-09, until the first release or until the
owner uses rinchmon day to day):** `main` is not protected and nobody waits
on CI.

- A change is ready when `cargo fmt --all --check`, `cargo clippy
  --workspace --all-targets -- -D warnings`, `cargo xtask check-file-sizes`
  and the tests of the crates it touches pass locally, and an independent
  reviewer found no blockers. Then it merges at once (a PR, merged by the
  project manager), or a small fix is pushed straight to `main`.
- A change that touches the window or the samplers also passes the memory
  soak locally: `cargo test --release -p rinchmon --test soak -- --ignored`
  (a minute or two); one that touches the app trees, the trees' soak
  (`--test tree_soak`) as well. It is ignored by plain `cargo test` because it is slow.
  The CPU budget (`--test cpu_budget -- --ignored`, release, on a quiet
  machine) is run by hand when a change may cost CPU.
- CI (formatting, file sizes, clippy, tests, the memory soak in release,
  rustdoc) still runs on every push and pull request, after the fact. If
  `main` goes red, whoever broke it fixes it before anything else lands.
- When the early days end, `main` is protected again: a pull request with
  the `CI passed` check green, the branch up to date, admins included.

## Rules

- **No tech debt, ever.** Do it right the first time. No stubs, no TODOs
  left behind, nothing "for now".
- **Small files.** No source file much above 500 lines. Split by
  responsibility before a file gets there; long test modules go in a sibling
  `<module>_tests.rs`. `cargo xtask check-file-sizes` fails on a Rust file
  over 600.
- **Best practice is the default:** clippy clean (the workspace lint policy
  in `Cargo.toml`), tests in the same change as the code, rustdoc on public
  items, errors as typed values, no `unsafe` without a written safety
  argument, a lint exception only as `#[expect(lint, reason = "...")]` on the
  narrowest item.
- **Cheap at steady state.** A sample allocates nothing once the system is
  steady; history lives in fixed-size rings. Memory that grows over time is
  a bug.
- **Works on any Linux system.** rinchmon is a general-purpose monitor, not
  a tool for the machine it's developed on. Never decide anything from what
  one machine has: no hard-coded uids, device names, mount points, core
  counts, or lists of the hardware found here. Rules are written in terms
  the kernel defines (a mount's device number, a device's parent and class,
  a driver's documented attributes and role). A table taken from the
  kernel's own documentation (which hwmon drivers measure the CPU) is fine
  when it cites its source and anything not in it falls to a neutral
  "other". Anything a system lacks is shown as unavailable or left out,
  never guessed.
  Tests cover more than one kind of machine: fixtures captured elsewhere, or
  built from kernel documentation, for the cases this machine can't show.
- **Nothing privileged by default.** A capability that needs root or a
  capability bit is optional, and its own decision.
- **Mechanism vs policy.** Generic UI capability belongs in rinch. Never work
  around a rinch gap from here: report it. rinch is a git dependency on
  `main`, never a path dependency; unmerged rinch work is tried through a
  `[patch]` in the gitignored `.cargo/config.local.toml`. rinch is changed
  only through PRs to `joeleaver/rinch`, from a fresh clone under the
  gitignored `.work/`.
- **Temporary files are your own.** Make a directory with `mktemp -d`; never
  a fixed file name in a shared scratch directory.
