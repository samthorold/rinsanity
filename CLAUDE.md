# rinsanity

An agent-based model of the Lloyd's insurance market, in which the underwriting cycle and the market's other phenomena emerge from syndicates' rules rather than being written in. One Rust crate, no dependencies.

@~/.claude/commons/guides/rust.md

@~/.claude/commons/guides/emergent-systems.md

## Where things live

- **Code**: `src/lib.rs` (the engine, with its tests in `mod tests`), `src/readings.rs` (what a slow test stores, and the register derived from it), `src/calibration.rs` (the calibration statistics, C1–C12 and P5, read off the emission, and their slow test) and `src/main.rs` (the CLI).
- **System design**: [docs/system-design/README.md](docs/system-design/README.md), the model and why it has its shape, including the two test lanes.
- **End state**: [docs/system-design/end-state.md](docs/system-design/end-state.md), the end state as hypotheses with reading rules, each with a stable id (`S…`, `C…`, `P…`).
- **Domain**: [docs/lloyds/README.md](docs/lloyds/README.md), the market as it is, with its sources.
- **Language**: [CONTEXT.md](CONTEXT.md).

## Commands

- **Inner loop, and the check before committing** (fast lane): `cargo test -- --skip slow_`
- **Slow lane** (the phenomenon experiments): `cargo test slow_`. It reports rather than blocks: each test stores one reading per hypothesis in `readings/<id>.json` (gitignored) and stays green when the phenomenon is outside its line; it fails only on a broken run or an exact (`E`) counterexample. CI's `readings` job runs it on every PR touching `src/`, `Cargo.*` or the toolchain, uploads `readings/` as an artifact and prints the register in the job summary; nothing there holds the PR.
- **Register**: `cargo run -- register [readings]`, derived from the stored readings alone (no model run); a hypothesis with no file shows "no reading".
- **Full run**: `cargo test` (both lanes).
- **Lint**: `cargo fmt --all --check` and `cargo clippy --all-targets --all-features -- -D warnings`.
- **Checks**: pre-commit 4.7.0, a uv tool: `uv tool install pre-commit==4.7.0`, then `pre-commit install` once per fresh clone. `pre-commit run --all-files` runs the hooks: file hygiene, actionlint, shellcheck, cargo fmt, clippy and the fast lane (never a `slow_` test). CI's `pre-commit` job (`.github/workflows/ci.yml`, `ubuntu-latest`) runs exactly those. It is the one check the `main` ruleset requires, by that job name, with the branch up to date with `main`: renaming the job breaks merging until the ruleset is updated.
- **CLI**: `cargo run --release -- --help`; `cycle` emits the per-year diagnostics (CSV or JSON), `homogeneity` the cat-model homogeneity sweep, `diagnostics` the human read.

The toolchain is pinned in `rust-toolchain.toml`, and the crate builds optimised under `cargo test` (`Cargo.toml`), since its tests run multi-decade simulations.

## Deviations

- **CI runs one job beyond the hooks** (Global Guide, *Checks and CI*: CI runs exactly the hooks). `.github/workflows/readings.yml`'s `readings` job runs the slow lane as a report: `continue-on-error`, so it stays green whatever the readings, and never a required check. The slow lane reads emergent phenomena, and a result outside its line is a finding that changes the design (the end-state Stance), not a regression that fails a build. Exact substrate checks belong in the fast lane, where they block.
- **The readings run on Linux** (`ubuntu-latest`), and a value captured on a Mac may read differently there: glibc's transcendental functions can differ from Apple's libm in the last bits.

## End state

- **The end state is a draft.** Only the owner declares it; an agent never marks it declared. While it is a draft there is no Due review and the register binds nothing (it can be derived, under *Commands*): no change waits on reading a hypothesis, and the phenomenon tests (the slow lane) report rather than block (CI's `readings` job, under *Deviations*).
- **House rule (a Deviation, stricter than the Project knowledge Guide's draft stage):** an agent may add a finer hypothesis under an existing one, but doesn't change an existing hypothesis, its rule or its lines on its own judgement; it proposes the change in its PR body for the owner to accept. *Why:* work here is delegated, and a draft rewritten freely by agents would let the hypotheses be fitted to results instead of shaping the work.
- **The sources outrank the design.** A claim in the domain, the design or the end state that is contrary to what the domain's sources show about Lloyd's is wrong. The domain cites a source for each claim wherever one exists. Bringing a hypothesis into line with the sources is a correction, not a judgement call, so the house rule doesn't hold it back: the PR cites the source and says what changed. Fitting a hypothesis to the model's readings remains the owner's call.
- **The domain holds only what is shown at Lloyd's.** Market behaviour and phenomena in the domain must be shown at Lloyd's; material from other markets (another country's insurers, another market's crisis) doesn't go in, and a phenomenon the sources don't show at Lloyd's is not a target. Physical inputs Lloyd's writes against, such as US hurricane frequency from NOAA, stay, with their citations.
- **A source need not be Lloyd's own.** Academic, regulatory, rating-agency and broker studies count, as long as they speak to Lloyd's or to the business it writes. For example, a study of commercial-property renewal retention can anchor a figure Lloyd's doesn't publish. Say which market a study covers.
- **A figure is compared with the model on the model's basis.** Lloyd's reports its ratios net of reinsurance, and the reference market buys none. A net figure therefore needs its gross counterpart, from the same source or another one, before a hypothesis reads the model against it.
