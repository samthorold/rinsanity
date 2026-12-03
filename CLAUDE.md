# rinsanity

An agent-based model of the Lloyd's insurance market, in which the underwriting cycle and the market's other phenomena emerge from syndicates' rules rather than being written in. One Rust crate, no dependencies.

@~/.claude/commons/guides/rust.md

@~/.claude/commons/guides/emergent-systems.md

## Where things live

- **Code**: `src/lib.rs` (the engine, with its tests in `mod tests`) and `src/main.rs` (the CLI).
- **System design**: [docs/system-design/README.md](docs/system-design/README.md), the model and why it has its shape, including the two test lanes.
- **Domain**: [docs/lloyds/README.md](docs/lloyds/README.md), the market as it is, with its sources.
- **Language**: [CONTEXT.md](CONTEXT.md).

## Commands

- **Inner loop, and the check before committing** (fast lane): `cargo test -- --skip slow_`
- **Slow lane** (the phenomenon experiments): `cargo test slow_`. It reports rather than blocks: CI's `readings` job runs it on every PR touching `src/`, `Cargo.*` or the toolchain and lists each test's outcome in the job summary; a failing experiment is a reading, not a reason to hold the PR.
- **Full run**: `cargo test` (both lanes).
- **Lint**: `cargo fmt --all --check` and `cargo clippy --all-targets --all-features -- -D warnings`.
- **Checks**: pre-commit 4.7.0, a uv tool: `uv tool install pre-commit==4.7.0`, then `pre-commit install` once per fresh clone. `pre-commit run --all-files` runs the hooks: file hygiene, actionlint, shellcheck, cargo fmt, clippy and the fast lane (never a `slow_` test). CI's `pre-commit` job (`.github/workflows/ci.yml`, `ubuntu-latest`) runs exactly those, and is the required check.

## Deviations

- **CI runs one job beyond the hooks** (Global Guide, *Checks and CI*: CI runs exactly the hooks). `.github/workflows/readings.yml`'s `readings` job runs the slow lane as a report: `continue-on-error`, so it stays green whatever the readings, and never a required check. The slow lane reads emergent phenomena, and a result outside its line is a finding that changes the design (the end-state Stance), not a regression that fails a build. Exact substrate checks belong in the fast lane, where they block. The job runs on `macos-15` so its readings are of the same trajectories the slow lane reads on a Mac (libm's last bits move every later year of a run); no test pins such bits, so nothing needs re-pinning if it moves.
- **CLI**: `cargo run --release -- --help`; `cycle` emits the per-year diagnostics (CSV or JSON), `homogeneity` the cat-model homogeneity sweep, `diagnostics` the human read.

The toolchain is pinned in `rust-toolchain.toml`, and the crate builds optimised under `cargo test` (`Cargo.toml`), since its tests run multi-decade simulations.
