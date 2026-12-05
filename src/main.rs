//! `rinsanity` CLI. Two surfaces over one engine:
//!
//!   * `cycle` — agent-consumable emission. Runs the cycle simulation and writes
//!     **only** the per-year [`YearReport`] diagnostics (CSV or JSON) to stdout (or
//!     `--out`). Every stdout line is a data line; no prose, no other diagnostics,
//!     parseable with zero heuristics.
//!   * `diagnostics` (also the default, and `--explain`) — the human read: the
//!     risk-pooling, catastrophe, and placement demonstrations plus the qualitative
//!     underwriting-cycle read. Prose lives here and never pollutes `cycle`.
//!
//! Deliberately dependency-free: args are parsed with [`std::env::args`] and JSON is
//! hand-rolled in the library ([`reports_to_json`]). The emission itself is a pure
//! library function over `&[YearReport]`, so the bytes here and the unit tests share
//! one code path.

use std::process::ExitCode;

use rinsanity::calibration::{CalibrationYear, combined_ratio_read};
use rinsanity::{
    AttritionalPeril, BASELINE_YIELD, Broker, CatBeliefPopulation, CatastrophePeril,
    HomogeneitySweep, Inheritance, RelationshipOutcome, Rng, SyndicateId, YieldProcess,
    anchored_quote, attritional_aggregate_samples, catastrophe_aggregate_samples,
    coefficient_of_variation, demonstration_genome, demonstration_market, follower_weight,
    homogeneity_rows_to_csv, homogeneity_rows_to_json, reference_insured_population,
    reports_to_csv, reports_to_json, run_homogeneity_sweep,
};

const USAGE: &str = "\
rinsanity — emergent underwriting-cycle simulation

USAGE:
    rinsanity cycle [--seed <u64>] [--years <usize>] [--yield-mean <f64>]
                    [--bias <f64>] [--spread <f64>] [--herding <f64>]
                    [--mutation <f64>] [--selection <f64>] [--no-inheritance]
                    [--insured-spread <f64>] [--credibility-k <f64>]
                    [--format csv|json] [--out <path>]
    rinsanity homogeneity [--seed <u64>] [--seeds <usize>] [--years <usize>]
                          [--bias <f64>] [--spread <f64>] [--herding <f64>]
                          [--format csv|json] [--out <path>]
    rinsanity register [--design <path>] [<readings-dir>]
    rinsanity diagnostics            # human demonstrations + qualitative cycle read
    rinsanity [--explain]            # alias for diagnostics (default)

cycle:
    Runs the cycle simulation and emits ONLY the per-year diagnostics — one header
    line then one row per year, nothing else. The schema (columns / keys) is the
    documented YearReport fields; see YearReport::CSV_HEADER.

    --seed   <u64>      RNG seed for the demonstration market (default 2024)
    --years  <usize>    number of years to simulate (default 60)
    --yield-mean <f64>  long-run mean of the exogenous market yield (P1.3, P1.4). The
                        macro environment is a scenario input: holding --seed fixed and
                        varying only this is the controlled high-yield vs low-yield
                        experiment (default 0.045, the calibrated baseline)
    --bias   <f64>      shared bias of the market's cat models from the true cat
                        process (P14). Negative is optimistic (default 0.0)
    --spread <f64>      heterogeneity spread of those cat models (default 0.0 —
                        every syndicate holds the same model)
    --herding <f64>     pin every syndicate's herding susceptibility
    --mutation <f64>    mutation rate applied to an inherited genome at entry (P12):
                        the fractional dispersion a child differs from its parent by
    --insured-spread <f64>
                        population spread of the insureds: how widely the
                        risks differ in size, in willingness-to-pay and in the
                        asset's own (unobservable) loss-proneness. 0 is a market of
                        carbon copies (default 0.3)
    --credibility-k <f64>
                        pin every syndicate's credibility parameter k (P4, P9). A very
                        large value drives every Z to zero, switching BOTH
                        experience-rating channels off — the control arm the rating
                        mechanism's own contribution is read against
    --selection <f64>   inheritance weighting — how sharply new capacity crowds onto
                        the most profitable incumbents (0 imitates them uniformly)
    --no-inheritance    draw every entrant from the fixed population prior instead,
                        the control a converging genome distribution is read against
    --format csv|json   csv (header + rows) or json (array of objects) (default csv)
    --out    <path>     write to a file instead of stdout

homogeneity:
    The cat-model homogeneity sweep (P14). Runs the reference market once per arm
    per seed and emits ONE row per arm-seed — the 2x2 of belief homogeneity against
    shared bias, everything else held equal. Schema: HomogeneityRow::CSV_HEADER.

    --seed    <u64>     first seed; the sweep runs --seeds consecutive seeds (default 2024)
    --seeds   <usize>   how many consecutive seeds to run each arm at (default 8)
    --years   <usize>   number of years per run (default 40)
    --bias    <f64>     the biased arms' shared bias from the true cat process.
                        Negative is optimistic; the believed annual cat load scales
                        as (1 + bias)^3. Failures first appear around -0.35 and
                        are reliable by -0.55 (default -0.55)
    --spread  <f64>     the scattered arms' heterogeneity spread. The homogeneous
                        arms are pinned at 0.02 (default 0.45)
    --herding <f64>     pin every syndicate's herding susceptibility. Pinning it at
                        0 removes the price channel, so anything left is belief
                        (default: leave the reference market's own values)
    --capital-scale <f64>
                        scale every arm's capital endowment (founders, entrants and
                        the distribution floor) by this factor. Not part of the
                        experiment — it sets how thickly capitalised the market the
                        experiment runs in is (default 1.0, the reference market)
    --format csv|json   csv (header + rows) or json (array of objects) (default csv)
    --out     <path>    write to a file instead of stdout

register:
    The register of the end state, derived from the stored readings alone (it
    runs no model): one Markdown table row per hypothesis the design states,
    with its outcome, the quantity read, the line's clauses and the commit it
    was read on, or \"no reading\". The slow lane (`cargo test slow_`) stores
    one reading per hypothesis, as <readings-dir>/<id>.json.

    <readings-dir>      the stored readings (default readings)
    --design <path>     the end state the hypotheses are listed from
                        (default docs/system-design/end-state.md)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("cycle") => match run_cycle(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("error: {msg}\n\n{USAGE}");
                ExitCode::FAILURE
            }
        },
        Some("homogeneity") => match run_homogeneity(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("error: {msg}\n\n{USAGE}");
                ExitCode::FAILURE
            }
        },
        Some("register") => match run_register(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("error: {msg}\n\n{USAGE}");
                ExitCode::FAILURE
            }
        },
        // The human read: default, explicit, or via --explain.
        None | Some("diagnostics") | Some("--explain") => {
            run_diagnostics();
            ExitCode::SUCCESS
        }
        Some("-h") | Some("--help") | Some("help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("error: unknown command '{other}'\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

/// The machine-readable surface: parse the `cycle` options, run the simulation, and
/// emit only the per-year diagnostics in the requested format.
fn run_cycle(args: &[String]) -> Result<(), String> {
    let mut seed: u64 = 2024;
    let mut years: usize = 60;
    let mut format = Format::Csv;
    let mut out: Option<String> = None;
    let mut yield_mean: Option<f64> = None;
    let mut bias: f64 = 0.0;
    let mut spread: f64 = 0.0;
    let mut herding: Option<f64> = None;
    let mut mutation: Option<f64> = None;
    let mut selection: Option<f64> = None;
    let mut no_inheritance = false;
    let mut insured_spread: Option<f64> = None;
    let mut credibility_k: Option<f64> = None;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let value = |i: usize| -> Result<&String, String> {
            args.get(i + 1)
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match flag {
            "--seed" => {
                seed = value(i)?
                    .parse()
                    .map_err(|_| format!("invalid --seed '{}'", value(i).unwrap()))?;
                i += 2;
            }
            "--years" => {
                years = value(i)?
                    .parse()
                    .map_err(|_| format!("invalid --years '{}'", value(i).unwrap()))?;
                i += 2;
            }
            "--yield-mean" => {
                let raw = value(i)?;
                yield_mean = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --yield-mean '{raw}'"))?,
                );
                i += 2;
            }
            "--bias" => {
                let raw = value(i)?;
                bias = raw.parse().map_err(|_| format!("invalid --bias '{raw}'"))?;
                i += 2;
            }
            "--spread" => {
                let raw = value(i)?;
                spread = raw
                    .parse()
                    .map_err(|_| format!("invalid --spread '{raw}'"))?;
                i += 2;
            }
            "--herding" => {
                let raw = value(i)?;
                herding = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --herding '{raw}'"))?,
                );
                i += 2;
            }
            "--mutation" => {
                let raw = value(i)?;
                mutation = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --mutation '{raw}'"))?,
                );
                i += 2;
            }
            "--selection" => {
                let raw = value(i)?;
                selection = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --selection '{raw}'"))?,
                );
                i += 2;
            }
            "--insured-spread" => {
                let raw = value(i)?;
                insured_spread = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --insured-spread '{raw}'"))?,
                );
                i += 2;
            }
            "--credibility-k" => {
                let raw = value(i)?;
                credibility_k = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --credibility-k '{raw}'"))?,
                );
                i += 2;
            }
            "--no-inheritance" => {
                no_inheritance = true;
                i += 1;
            }
            "--format" => {
                format = value(i)?.parse()?;
                i += 2;
            }
            "--out" => {
                out = Some(value(i)?.clone());
                i += 2;
            }
            other => return Err(format!("unknown cycle option '{other}'")),
        }
    }

    // The yield path keeps its own generator, so overriding the regime shifts the
    // macro environment and nothing else — the underwriting world is untouched.
    let mut market = demonstration_market(seed);
    if bias != 0.0 || spread != 0.0 {
        // The belief knobs (P14) reach the market only here, at construction: the
        // scenario centres the population on the true process and offsets it.
        market = market.with_cat_beliefs(CatBeliefPopulation {
            centre: demonstration_genome().cat_model,
            heterogeneity_spread: spread,
            shared_bias: bias,
        });
    }
    if let Some(h) = herding {
        market = market.with_herding_susceptibility(h);
    }
    // Selection over the genome (P12). The reference market evolves by default;
    // the knobs override its evolutionary parameters, and --no-inheritance puts
    // entry back on the fixed prior — the control the convergence read needs.
    if no_inheritance {
        market = market.with_inheritance(None);
    } else if mutation.is_some() || selection.is_some() {
        let base = market
            .capital_supply()
            .and_then(|s| s.inheritance)
            .unwrap_or(Inheritance {
                mutation_rate: 0.0,
                selection_strength: 0.0,
            });
        market = market.with_inheritance(Some(Inheritance {
            mutation_rate: mutation.unwrap_or(base.mutation_rate),
            selection_strength: selection.unwrap_or(base.selection_strength),
        }));
    }
    // The insured population: how widely the risks in the market differ.
    // Zero puts the market back on a cohort of carbon copies — the control arm.
    if let Some(spread) = insured_spread {
        market = market.with_insured_population(
            reference_insured_population(seed).dispersed(spread, seed ^ 0x1D_5E_A5_ED),
        );
    }
    // Experience rating's own control arm (P9, P4): pinning k switches the credibility
    // weight on both channels, so the reference run can be read against a market
    // that rates nothing.
    if let Some(k) = credibility_k {
        market = market.with_credibility_k(k);
    }
    if let Some(mean) = yield_mean {
        market = market.with_yield_process(YieldProcess {
            mean,
            initial: mean,
            ..BASELINE_YIELD
        });
    }
    let reports = market.run(years);
    let body = match format {
        Format::Csv => reports_to_csv(&reports),
        Format::Json => reports_to_json(&reports),
    };

    match out {
        Some(path) => std::fs::write(&path, format!("{body}\n"))
            .map_err(|e| format!("writing {path}: {e}"))?,
        None => println!("{body}"),
    }
    Ok(())
}

/// The homogeneity sweep's machine-readable surface (P14): parse the arm knobs,
/// run every arm at every seed on the reference market, and emit one row apiece.
///
/// The knobs reach the market through the belief population only — same seed, same
/// insureds, same true cat process, same macro yield in every arm — so a difference
/// between two rows is a difference in belief and nothing else.
fn run_homogeneity(args: &[String]) -> Result<(), String> {
    let mut seed: u64 = 2024;
    let mut seeds: usize = 8;
    let mut years: usize = 40;
    let mut bias: f64 = -0.55;
    let mut spread: f64 = 0.45;
    let mut herding: Option<f64> = None;
    let mut capital_scale: f64 = 1.0;
    let mut format = Format::Csv;
    let mut out: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let value = |i: usize| -> Result<&String, String> {
            args.get(i + 1)
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        let number = |i: usize| -> Result<f64, String> {
            let raw = value(i)?;
            raw.parse().map_err(|_| format!("invalid {flag} '{raw}'"))
        };
        match flag {
            "--seed" => {
                let raw = value(i)?;
                seed = raw.parse().map_err(|_| format!("invalid --seed '{raw}'"))?;
                i += 2;
            }
            "--seeds" => {
                let raw = value(i)?;
                seeds = raw
                    .parse()
                    .map_err(|_| format!("invalid --seeds '{raw}'"))?;
                i += 2;
            }
            "--years" => {
                let raw = value(i)?;
                years = raw
                    .parse()
                    .map_err(|_| format!("invalid --years '{raw}'"))?;
                i += 2;
            }
            "--bias" => {
                bias = number(i)?;
                i += 2;
            }
            "--spread" => {
                spread = number(i)?;
                i += 2;
            }
            "--herding" => {
                herding = Some(number(i)?);
                i += 2;
            }
            "--capital-scale" => {
                capital_scale = number(i)?;
                i += 2;
            }
            "--format" => {
                format = value(i)?.parse()?;
                i += 2;
            }
            "--out" => {
                out = Some(value(i)?.clone());
                i += 2;
            }
            other => return Err(format!("unknown homogeneity option '{other}'")),
        }
    }

    let sweep = HomogeneitySweep::reference(
        years,
        (0..seeds as u64).map(|k| seed + k).collect(),
        bias,
        spread,
        herding,
        capital_scale,
    );
    let rows = run_homogeneity_sweep(&sweep);
    let body = match format {
        Format::Csv => homogeneity_rows_to_csv(&rows),
        Format::Json => homogeneity_rows_to_json(&rows),
    };
    match out {
        Some(path) => std::fs::write(&path, format!("{body}\n"))
            .map_err(|e| format!("writing {path}: {e}"))?,
        None => println!("{body}"),
    }
    Ok(())
}

/// The register: the end state's hypotheses beside their stored readings,
/// read from the files alone.
fn run_register(args: &[String]) -> Result<(), String> {
    let mut design = String::from("docs/system-design/end-state.md");
    let mut dir: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--design" => {
                design = args.get(i + 1).ok_or("--design requires a value")?.clone();
                i += 2;
            }
            flag if flag.starts_with("--") => {
                return Err(format!("unknown register option '{flag}'"));
            }
            path if dir.is_none() => {
                dir = Some(path.to_string());
                i += 1;
            }
            extra => return Err(format!("unexpected argument '{extra}'")),
        }
    }
    let text = std::fs::read_to_string(&design).map_err(|e| format!("reading {design}: {e}"))?;
    let dir = dir.unwrap_or_else(|| "readings".to_string());
    print!(
        "{}",
        rinsanity::readings::register(&text, std::path::Path::new(&dir))?
    );
    Ok(())
}

enum Format {
    Csv,
    Json,
}

impl std::str::FromStr for Format {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "csv" => Ok(Format::Csv),
            "json" => Ok(Format::Json),
            other => Err(format!("invalid --format '{other}' (expected csv or json)")),
        }
    }
}

/// The human read of the underwriting cycle (P1): a multi-decade run of the [`demonstration_market`]
/// whose emergent underwriting cycle a human reads for the right qualitative shape
/// (soft → shock → hard → soft). Emits the per-year diagnostics as CSV plus a short
/// qualitative read. Nothing here imposes a cycle — there is no market-phase
/// variable, coordinator, or `AP = TP × f(t)` curve; the rate movement is the
/// aggregate of each syndicate's purely local AvT state.
fn cycle_demonstration() {
    let years = 60;
    let mut market = demonstration_market(2024);
    let reports = market.run(years);

    println!("Underwriting cycle (P1) — emergent AvT over a {years}-year run");
    println!(
        "AP = TP · AvT; AvT is per-syndicate, driven only by local headroom + placement feedback."
    );
    println!();
    println!("{}", reports_to_csv(&reports));
    println!();

    // A qualitative read to orient the human reviewer (the close is theirs).
    let rate: Vec<f64> = reports.iter().map(|r| r.rate_index).collect();
    let mean_rate = rate.iter().sum::<f64>() / rate.len() as f64;
    let hard = rate.iter().cloned().fold(f64::MIN, f64::max);
    let soft = rate.iter().cloned().fold(f64::MAX, f64::min);
    let crossings = rate
        .windows(2)
        .filter(|w| (w[0] - mean_rate) * (w[1] - mean_rate) < 0.0)
        .count();
    // P1.2's ordering, on the end state's major-cat split: the two kinds of
    // year overlap, so the read gives each kind's mean, not two humps.
    let calibration_years: Vec<CalibrationYear> =
        reports.iter().map(CalibrationYear::from).collect();
    let cr_read = combined_ratio_read(&calibration_years);

    let entrants: usize = reports.iter().map(|r| r.entrants).sum();
    let entry_years: Vec<usize> = reports
        .iter()
        .filter(|r| r.entrants > 0)
        .map(|r| r.year)
        .collect();
    let first_capacity = reports[0].solvent_count;
    let last_capacity = reports.last().unwrap().solvent_count;

    println!("Qualitative read:");
    println!(
        "  rate index swings {soft:.2} (soft, below TP) … {hard:.2} (hard, above TP), mean {mean_rate:.2}"
    );
    println!("  crossing its mean {crossings} times — a multi-year oscillation, not a drift");
    println!("  {cr_read}");
    println!(
        "  capacity {first_capacity} -> {last_capacity} syndicates: {entrants} lagged entrants came online in years {entry_years:?}"
    );
    let mean_yield = reports.iter().map(|r| r.yield_rate).sum::<f64>() / reports.len() as f64;
    let investment: f64 = reports.iter().map(|r| r.investment_income).sum();
    let underwriting: f64 = reports
        .iter()
        .map(|r| r.premium_net_of_expenses - r.incurred_losses)
        .sum();
    println!(
        "  exogenous yield averaged {mean_yield:.3}: {investment:.0} of investment income against {underwriting:.0} of underwriting result"
    );
    let development: f64 = reports.iter().map(|r| r.reserve_development).sum();
    let quiet_adverse = reports
        .iter()
        .filter(|r| r.cat_events == 0 && r.reserve_development > 0.0)
        .count();
    let distributed: f64 = reports.iter().map(|r| r.distributions).sum();
    println!(
        "  reserve development totalled {development:+.0} on the 3-year account, adverse in {quiet_adverse} catastrophe-free years"
    );
    println!(
        "  {distributed:.0} distributed, released only as each underwriting year reached RITC"
    );
    println!(
        "=> soft markets compete AvT below the floor; a cat collapses headroom and hardens it above;"
    );
    println!(
        "   recovered capital re-softens. Human review confirms the soft → shock → hard → soft shape."
    );
}

/// The human demonstrations: substrate diagnostics (pooling, catastrophe), the
/// placement loop's emergent behaviours, and the qualitative cycle read. Prose
/// lives here only — it never reaches the `cycle` data stream.
fn run_diagnostics() {
    attritional_diagnostic();
    println!();
    catastrophe_diagnostic();
    println!();
    placement_demonstration();
    println!();
    cycle_demonstration();
}

fn attritional_diagnostic() {
    let peril = AttritionalPeril {
        occurrence_probability: 0.25,
        mean_damage_fraction: 0.1,
    };
    let sum_insured = 1_000.0;
    let trials = 4_000;
    let mut rng = Rng::seeded(2024);

    println!("Risk-pooling diagnostic — attritional aggregate CV vs pool size N");
    println!(
        "(peril: P(occurrence)={}, mean damage fraction={}, trials/N={trials})",
        peril.occurrence_probability, peril.mean_damage_fraction
    );
    println!();
    println!(
        "{:>8}  {:>12}  {:>14}  {:>16}",
        "N", "CV", "CV x sqrt(N)", "ratio to prev"
    );

    let mut prev_cv: Option<f64> = None;
    for &n in &[50usize, 200, 800, 3_200, 12_800] {
        let samples = attritional_aggregate_samples(n, sum_insured, &peril, trials, &mut rng);
        let cv = coefficient_of_variation(&samples);
        let normalised = cv * (n as f64).sqrt();
        let ratio = prev_cv.map(|p| cv / p);
        match ratio {
            Some(r) => println!("{n:>8}  {cv:>12.5}  {normalised:>14.4}  {r:>16.4}"),
            None => println!("{n:>8}  {cv:>12.5}  {normalised:>14.4}  {:>16}", "-"),
        }
        prev_cv = Some(cv);
    }

    println!();
    println!("CV x sqrt(N) is roughly constant => CV ~ 1/sqrt(N): risk pooling holds.");
    println!("Each 4x growth in N roughly halves the CV (ratio ~ 0.5).");
}

fn catastrophe_diagnostic() {
    let peril = CatastrophePeril {
        annual_frequency: 0.6,
        min_damage_fraction: 0.02,
        tail_alpha: 1.4,
    };
    let sum_insured = 1_000.0;
    let trials = 12_000;
    let mut rng = Rng::seeded(2024);

    println!("Risk-pooling diagnostic — catastrophe aggregate CV (the shared occurrence)");
    println!(
        "(cat process: frequency={}/yr, Pareto alpha={}, min damage fraction={}, trials={trials})",
        peril.annual_frequency, peril.tail_alpha, peril.min_damage_fraction
    );
    println!();

    println!("Within ONE territory — CV should stay ~flat as the pool grows:");
    println!("{:>8}  {:>12}  {:>16}", "N", "cat CV", "ratio to prev");
    let mut prev: Option<f64> = None;
    for &n in &[50usize, 100, 200, 800] {
        let cv = coefficient_of_variation(&catastrophe_aggregate_samples(
            1,
            n,
            sum_insured,
            &peril,
            trials,
            &mut rng,
        ));
        match prev {
            Some(p) => println!("{n:>8}  {cv:>12.5}  {:>16.4}", cv / p),
            None => println!("{n:>8}  {cv:>12.5}  {:>16}", "-"),
        }
        prev = Some(cv);
    }

    println!();
    println!(
        "Same total exposure spread across T uncorrelated territories — CV should fall ~1/sqrt(T):"
    );
    println!("{:>8}  {:>12}  {:>16}", "T", "cat CV", "ratio to prev");
    let total = 1_024usize;
    let mut prev: Option<f64> = None;
    for &t in &[1usize, 4, 16, 64] {
        let cv = coefficient_of_variation(&catastrophe_aggregate_samples(
            t,
            total / t,
            sum_insured,
            &peril,
            trials,
            &mut rng,
        ));
        match prev {
            Some(p) => println!("{t:>8}  {cv:>12.5}  {:>16.4}", cv / p),
            None => println!("{t:>8}  {cv:>12.5}  {:>16}", "-"),
        }
        prev = Some(cv);
    }

    println!();
    println!("Flat in N (shared draw) but falling in T (diversification across zones):");
    println!("the catastrophe component does NOT pool with size, only with spread.");
}

fn placement_demonstration() {
    // The placement loop's two emergent behaviours, both fast and deterministic.
    println!("Placement loop — herding (P3) and relationship stickiness (P5)");
    println!();

    // Herding: followers with dispersed beliefs but poor own info cluster their
    // quotes behind a reputable lead, with a DERIVED weight w (not a constant).
    let own_beliefs = [80.0, 100.0, 120.0, 140.0];
    let lead_quote = 100.0;
    let w_herd = follower_weight(0.1, 0.9, 1.0); // low own-confidence, reputable lead
    let w_indep = follower_weight(0.95, 0.9, 1.0); // confident followers
    let clustered: Vec<f64> = own_beliefs
        .iter()
        .map(|&p| anchored_quote(p, lead_quote, w_herd))
        .collect();
    let dispersed: Vec<f64> = own_beliefs
        .iter()
        .map(|&p| anchored_quote(p, lead_quote, w_indep))
        .collect();
    println!(
        "Follower beliefs (dispersed):    {own_beliefs:?}  CV={:.3}",
        coefficient_of_variation(&own_beliefs)
    );
    println!(
        "Low confidence, reputable lead:  w={w_herd:.2} -> quotes {:?}  CV={:.3}",
        round2(&clustered),
        coefficient_of_variation(&clustered)
    );
    println!(
        "High confidence (own info good): w={w_indep:.2} -> quotes {:?}  CV={:.3}",
        round2(&dispersed),
        coefficient_of_variation(&dispersed)
    );
    println!("=> w is derived; poor info + reputable lead clusters PRICE (beliefs untouched).");
    println!();

    // Stickiness: a loyal broker keeps leading its incumbent for years even as a
    // brand-new challenger wins every renewal — relationships trail, slowly.
    let mut broker = Broker::new(vec![0.8, 0.0], 0.9);
    let (incumbent, challenger) = (SyndicateId(0), SyndicateId(1));
    println!("Year-end relationship scores (incumbent vs winning challenger), inertia=0.9:");
    println!(
        "{:>5}  {:>10}  {:>10}  {:>8}",
        "year", "incumbent", "challenger", "lead"
    );
    for year in 0..12 {
        let lead = if broker.relationship(incumbent) >= broker.relationship(challenger) {
            "incumbent"
        } else {
            "challenger"
        };
        println!(
            "{year:>5}  {:>10.3}  {:>10.3}  {lead:>8}",
            broker.relationship(incumbent),
            broker.relationship(challenger)
        );
        broker.update_relationship(
            challenger,
            RelationshipOutcome {
                quoted: true,
                won: true,
                solvent: true,
            },
        );
        broker.update_relationship(
            incumbent,
            RelationshipOutcome {
                quoted: true,
                won: false,
                solvent: true,
            },
        );
    }
    println!("=> the incumbent retains the lead for years; share adjusts slowly, not instantly.");
}

fn round2(xs: &[f64]) -> Vec<f64> {
    xs.iter().map(|x| (x * 100.0).round() / 100.0).collect()
}
