# rinsanity

An agent-based model of the Lloyd's insurance market, in which the underwriting cycle and the market's other phenomena emerge from syndicates' rules rather than being written in. One Rust crate, no dependencies.

@~/.claude/commons/guides/rust.md

@~/.claude/commons/guides/emergent-systems.md

## Where things live

- **Code**: `src/lib.rs` (the engine, with its tests in `mod tests`) and `src/main.rs` (the CLI).
- **System design**: [docs/system-design/README.md](docs/system-design/README.md), the model and why it has its shape, including the two test lanes.
- **Domain**: [domain-source-material.md](domain-source-material.md), the market as it is, with its sources.
- **Language**: [CONTEXT.md](CONTEXT.md).

## Commands

- **Inner loop, and the check before committing** (fast lane): `cargo test -- --skip slow_`
- **Slow lane** (the phenomenon experiments): `cargo test slow_`. For now it reports rather than blocks: run it before opening a PR and say in the PR what it read, but a failing experiment is a reading, not a reason to hold the PR (#58 wires it into CI).
- **Full run**: `cargo test` (both lanes).
- **Lint**: `cargo fmt --all --check` and `cargo clippy --all-targets --all-features -- -D warnings`.
- **CLI**: `cargo run --release -- --help`; `cycle` emits the per-year diagnostics (CSV or JSON), `homogeneity` the cat-model homogeneity sweep, `diagnostics` the human read.

The toolchain is pinned in `rust-toolchain.toml`, and the crate builds optimised under `cargo test` (`Cargo.toml`), since its tests run multi-decade simulations.
