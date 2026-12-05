//! Readings: what a phenomenon test stores, and the register derived from them.
//!
//! Each `slow_` test reads one or more hypotheses of the end state
//! (`docs/system-design/end-state.md`) and stores one [`Reading`] per hypothesis:
//! a small JSON file at `<readings dir>/<id>.json`. The test *reports* the
//! phenomenon rather than asserting on it: a phenomenon outside its line is
//! recorded as such and the test stays green. What still fails a test is a
//! broken run (a panic, a substrate invariant violated mid-run) and an exact
//! (`E`) hypothesis's counterexample, which is recorded first and then asserted.
//!
//! The register ([`register`]) is derived from the files alone, beside the list
//! of hypotheses the design states, without running the model. The format is
//! flat on purpose: one object of strings, numbers, nulls and arrays of those,
//! keys sorted, one key per line, ending in a newline (written as the hooks
//! would leave it), and the parser here accepts exactly that and nothing looser.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The Commons' three outcomes of reading a hypothesis against its rule, and
/// the two of reading an exploration ([`Reader::exploration`]), which has no
/// real-world target to support or refute: its line either shows in the model
/// or doesn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Supported,
    Refuted,
    Undecided,
    /// An exploration's line holds: the model shows what it names.
    Shown,
    /// An exploration's line doesn't hold, or a counterexample broke the run.
    NotShown,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Supported => "supported",
            Outcome::Refuted => "refuted",
            Outcome::Undecided => "undecided",
            Outcome::Shown => "shown",
            Outcome::NotShown => "not shown",
        }
    }

    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "supported" => Ok(Outcome::Supported),
            "refuted" => Ok(Outcome::Refuted),
            "undecided" => Ok(Outcome::Undecided),
            "shown" => Ok(Outcome::Shown),
            "not shown" => Ok(Outcome::NotShown),
            other => Err(format!("unknown outcome '{other}'")),
        }
    }

    /// An exploration's outcome: shown only where the rule would support the
    /// line, else not shown.
    fn explored(self) -> Self {
        match self {
            Outcome::Supported | Outcome::Shown => Outcome::Shown,
            _ => Outcome::NotShown,
        }
    }

    fn is_exploration(self) -> bool {
        matches!(self, Outcome::Shown | Outcome::NotShown)
    }
}

/// How a test's checks turn into an outcome: the end state's rule kinds, as far
/// as a test can apply them today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// `E`: supported if every check holds, refuted by any one counterexample.
    Exact,
    /// `T`, where the refuted line is "not yet declared", or is `D` with no
    /// measured sensitivity (#54): supported if every check holds, otherwise
    /// undecided. Never refuted: no refuted line is declared to cross.
    TestLine,
    /// `D`: each signed quantity the hypothesis names, read over the panel
    /// ([`directional_outcome`], through [`Reader::direction`]). Supported only
    /// if every direction is and every check holds; never refuted while no
    /// panel's sensitivity is measured (#54). With no direction read, the checks
    /// are a necessary condition alone and the reading is undecided.
    Directional,
    /// `R`: the panel's interval read against the domain's range
    /// ([`range_outcome`], through [`Reader::against`]). Read against more than
    /// one figure (where the design hasn't declared which), the outcome is the
    /// one every figure gives, else undecided. Pass/fail checks don't decide it.
    Range,
}

impl Rule {
    pub fn outcome(self, checks: &[bool]) -> Outcome {
        let all_hold = checks.iter().all(|&c| c);
        match self {
            Rule::Exact if all_hold => Outcome::Supported,
            Rule::Exact => Outcome::Refuted,
            Rule::TestLine if all_hold => Outcome::Supported,
            Rule::TestLine | Rule::Directional | Rule::Range => Outcome::Undecided,
        }
    }

    /// The rule's letter in the end state.
    pub fn code(self) -> &'static str {
        match self {
            Rule::Exact => "E",
            Rule::TestLine => "T",
            Rule::Directional => "D",
            Rule::Range => "R",
        }
    }

    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "E" => Ok(Rule::Exact),
            "T" => Ok(Rule::TestLine),
            "D" => Ok(Rule::Directional),
            "R" => Ok(Rule::Range),
            other => Err(format!("unknown rule '{other}'")),
        }
    }
}

/// Rule R: the panel's interval read against the domain's range, either end of
/// which may be open (C2's "> 1"). *Supported* if the interval lies inside the
/// range, *refuted* if it lies wholly outside (touching a bound from outside
/// counts as outside: "at or below"), *undecided* if it straddles a bound or
/// there is no interval to read.
pub fn range_outcome(interval: Option<(f64, f64)>, low: Option<f64>, high: Option<f64>) -> Outcome {
    let Some((lo, hi)) = interval else {
        return Outcome::Undecided;
    };
    let inside = low.is_none_or(|l| lo >= l) && high.is_none_or(|h| hi <= h);
    let outside = low.is_some_and(|l| hi <= l) || high.is_some_and(|h| lo >= h);
    if inside && !outside {
        Outcome::Supported
    } else if outside {
        Outcome::Refuted
    } else {
        Outcome::Undecided
    }
}

/// The sign a directional hypothesis predicts for its signed quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Positive,
    Negative,
}

impl Sign {
    fn agrees(self, x: f64) -> bool {
        match self {
            Sign::Positive => x > 0.0,
            Sign::Negative => x < 0.0,
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Sign::Positive => ">",
            Sign::Negative => "<",
        }
    }
}

/// The panel mean and its interval, the mean ± 2 standard errors over seeds
/// (none on fewer than two seeds). `None` on no seeds.
fn mean_interval(values: &[f64]) -> Option<(f64, Option<(f64, f64)>)> {
    if values.is_empty() {
        return None;
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let interval = (values.len() >= 2).then(|| {
        let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
        let half = 2.0 * (variance / n).sqrt();
        (mean - half, mean + half)
    });
    Some((mean, interval))
}

/// Rule D on one signed quantity, one value per seed. *Supported* if more
/// than half the seeds take the predicted sign and the panel mean's interval
/// lies wholly on that side of zero; otherwise *undecided*. Never *refuted*:
/// D's refuted line is the panel's sensitivity, and none is measured yet (#54).
/// One seed has no interval, and a value that isn't finite has none either.
pub fn directional_outcome(per_seed: &[f64], sign: Sign) -> Outcome {
    let agreeing = per_seed.iter().filter(|&&x| sign.agrees(x)).count();
    let most_agree = 2 * agreeing > per_seed.len();
    let excludes_zero = match mean_interval(per_seed) {
        Some((_, Some((lo, hi)))) if lo.is_finite() && hi.is_finite() => match sign {
            Sign::Positive => lo > 0.0,
            Sign::Negative => hi < 0.0,
        },
        _ => false,
    };
    if most_agree && excludes_zero {
        Outcome::Supported
    } else {
        Outcome::Undecided
    }
}

/// One clause of a line checked on every seed of a panel, given each seed's
/// failures (counterexamples, for an invariant) in the order of `seeds`. It
/// holds only if no seed has one; the returned line names each seed that has,
/// with its count and the first.
/// Pass it to [`Reader::check`] or [`Reader::check_exact`].
pub fn on_each_seed(
    clause: &str,
    seeds: &[u64],
    counterexamples: &[Vec<String>],
) -> (String, bool) {
    assert_eq!(
        seeds.len(),
        counterexamples.len(),
        "one list of counterexamples per seed"
    );
    let failing: Vec<String> = seeds
        .iter()
        .zip(counterexamples)
        .filter(|(_, c)| !c.is_empty())
        .map(|(seed, c)| format!("seed {seed} ({}, first: {})", c.len(), c[0]))
        .collect();
    if failing.is_empty() {
        (
            format!("{clause}: holds on all {} seeds", seeds.len()),
            true,
        )
    } else {
        (
            format!(
                "{clause}: fails on {} of {} seeds: {}",
                failing.len(),
                seeds.len(),
                failing.join("; ")
            ),
            false,
        )
    }
}

/// One clause of a line counted across a panel rather than checked on each
/// seed, as S10's entry preconditions are: it held on the seeds in `held`, and
/// holds as a whole if they number at least `at_least`. The returned line names
/// the count, the line and the seeds of `panel` it missed on.
/// Pass it to [`Reader::check_precondition`] or [`Reader::check`].
pub fn on_enough_seeds(
    clause: &str,
    panel: &[u64],
    held: &[u64],
    at_least: usize,
) -> (String, bool) {
    let count = panel.iter().filter(|s| held.contains(s)).count();
    let missed: Vec<u64> = panel
        .iter()
        .copied()
        .filter(|s| !held.contains(s))
        .collect();
    let missed = if missed.is_empty() {
        "none".to_string()
    } else {
        format!("{missed:?}")
    };
    (
        format!(
            "{clause}: on {count} of {} seeds (line: at least {at_least}); missed on {missed}",
            panel.len()
        ),
        count >= at_least,
    )
}

/// One hypothesis's reading, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// The hypothesis's id in the end state (`P1.1`).
    pub hypothesis: String,
    /// The test that took the reading.
    pub test: String,
    pub rule: Rule,
    pub seeds: Vec<u64>,
    pub horizon_years: usize,
    /// What the rule reads, in words.
    pub quantity: String,
    /// Its value: the panel mean over seeds, or the one seed's value.
    pub value: Option<f64>,
    /// The panel mean ± 2 standard errors over seeds (the seed is the
    /// independent unit); `None` on one seed or where the test can't compute it.
    pub interval: Option<(f64, f64)>,
    /// The statistic on each seed, in the order of `seeds`, where the test
    /// gave them ([`Reader::per_seed`]); empty otherwise. A value that isn't
    /// finite is stored as `null` and reads back as NaN.
    pub per_seed: Vec<f64>,
    /// Each clause of the line, prefixed `holds:` or `fails:`; under rule R,
    /// each figure it was read against, and under rule D each signed quantity
    /// (its per-seed values and mean ± 2 SE), prefixed with its outcome.
    pub lines: Vec<String>,
    pub outcome: Outcome,
    pub note: String,
    pub commit: String,
}

/// What a test builds while it reads: the clauses of a hypothesis's line and
/// the quantity it reads, turned into a [`Reading`] (and stored) at the end.
#[derive(Debug, Clone)]
pub struct Reader {
    hypothesis: String,
    test: String,
    rule: Rule,
    seeds: Vec<u64>,
    horizon_years: usize,
    quantity: String,
    value: Option<f64>,
    interval: Option<(f64, f64)>,
    per_seed: Vec<f64>,
    /// Each clause, whether it holds, and whether it is a precondition
    /// ([`Reader::check_precondition`]) rather than a clause of the line.
    checks: Vec<(String, bool, bool)>,
    /// Whether an exact clause ([`Reader::check_exact`]) has failed: a
    /// counterexample, which refutes the reading under any rule.
    counterexample: bool,
    ranges: Vec<(String, Outcome)>,
    note: String,
    /// Reads an exploration ([`Reader::exploration`]).
    exploration: bool,
}

impl Reader {
    pub fn new(
        hypothesis: &str,
        test: &str,
        rule: Rule,
        seeds: &[u64],
        horizon_years: usize,
        quantity: &str,
    ) -> Self {
        Reader {
            hypothesis: hypothesis.to_string(),
            test: test.to_string(),
            rule,
            seeds: seeds.to_vec(),
            horizon_years,
            quantity: quantity.to_string(),
            value: None,
            interval: None,
            per_seed: Vec::new(),
            checks: Vec::new(),
            counterexample: false,
            ranges: Vec::new(),
            note: String::new(),
            exploration: false,
        }
    }

    /// Read an exploration rather than a hypothesis with a real-world target
    /// (`**P9.** *Exploration:* …` in the end state): what the model does where
    /// the sources show nothing at Lloyd's. The rule and the line are read as
    /// for any hypothesis, but the outcome, and each direction's or figure's
    /// line, says whether the model shows what the line names ([`Outcome::Shown`])
    /// or not ([`Outcome::NotShown`]), never support for a target. A
    /// counterexample reads not shown, and the test still asserts on it.
    pub fn exploration(mut self) -> Self {
        self.exploration = true;
        self
    }

    /// The quantity as one value, with no interval.
    pub fn value(mut self, value: f64) -> Self {
        self.value = Some(value);
        self
    }

    /// The quantity as one statistic per seed: the value is their mean and the
    /// interval the mean ± 2 standard errors of it (none on fewer than two).
    pub fn per_seed(mut self, values: &[f64]) -> Self {
        self.per_seed = values.to_vec();
        if let Some((mean, interval)) = mean_interval(values) {
            self.value = Some(mean);
            self.interval = interval;
        }
        self
    }

    pub fn note(mut self, note: &str) -> Self {
        self.note = note.to_string();
        self
    }

    /// One clause of the line, and whether it holds. Returns `holds`, so an
    /// exact clause can be asserted on after the reading is stored.
    pub fn check(&mut self, clause: impl Into<String>, holds: bool) -> bool {
        self.checks.push((clause.into(), holds, false));
        holds
    }

    /// A clause saying the case the rule reads arose at all (S10's path runs
    /// only where a founder reaches the floor). Recorded as `(precondition)
    /// <clause>`; if it fails the run checked no case, so the reading can't be
    /// supported, and it is undecided unless a counterexample refutes it. Never
    /// refutes by itself, under any rule. Returns `holds`.
    pub fn check_precondition(&mut self, clause: impl Into<String>, holds: bool) -> bool {
        self.checks
            .push((format!("(precondition) {}", clause.into()), holds, true));
        holds
    }

    /// An exact (`E`) clause inside a reading whose rule may be another, as S9
    /// reads its settlement half under E and its pooling half under D. Recorded
    /// as `(E) <clause>`; if it fails, it is a counterexample and the reading is
    /// refuted whatever its rule. Returns `holds`, to be asserted on after the
    /// reading is stored.
    pub fn check_exact(&mut self, clause: impl Into<String>, holds: bool) -> bool {
        self.counterexample |= !holds;
        self.check(format!("(E) {}", clause.into()), holds)
    }

    /// Rule R: read the panel interval against one of the domain's figures
    /// (`low`/`high`, either open), record it as a line and return its outcome.
    pub fn against(&mut self, figure: &str, low: Option<f64>, high: Option<f64>) -> Outcome {
        let outcome = range_outcome(self.interval, low, high);
        let interval = match self.interval {
            Some((lo, hi)) => format!("interval [{lo:.4}, {hi:.4}]"),
            None => "no interval".to_string(),
        };
        self.ranges
            .push((format!("{interval} against {figure}"), outcome));
        outcome
    }

    /// Rule D: read one signed quantity the hypothesis names, one value per
    /// seed in the order of the panel's seeds, against the sign it predicts.
    /// Records the per-seed values, how many take the sign, and the mean ± 2 SE
    /// as a line, and returns the quantity's outcome.
    pub fn direction(&mut self, quantity: &str, per_seed: &[f64], sign: Sign) -> Outcome {
        let outcome = directional_outcome(per_seed, sign);
        let symbol = sign.symbol();
        let agreeing = per_seed.iter().filter(|&&x| sign.agrees(x)).count();
        let values = per_seed
            .iter()
            .map(|v| format!("{v:.4}"))
            .collect::<Vec<_>>()
            .join(", ");
        let interval = match mean_interval(per_seed) {
            Some((mean, Some((lo, hi)))) => format!("mean {mean:.4} ± 2 SE [{lo:.4}, {hi:.4}]"),
            Some((mean, None)) => format!("mean {mean:.4}, no interval"),
            None => "no seeds".to_string(),
        };
        self.ranges.push((
            format!(
                "{quantity} {symbol} 0: {agreeing} of {} seeds {symbol} 0, per seed [{values}], {interval}",
                per_seed.len()
            ),
            outcome,
        ));
        outcome
    }

    pub fn reading(&self, commit: &str) -> Reading {
        let holds: Vec<bool> = self
            .checks
            .iter()
            .filter(|(_, _, precondition)| !precondition)
            .map(|(_, h, _)| *h)
            .collect();
        let exercised = self.checks.iter().all(|(_, h, p)| *h || !p);
        let outcome = match self.rule {
            _ if self.counterexample => Outcome::Refuted,
            Rule::Range => {
                let first = self.ranges.first().map(|(_, o)| *o);
                match first {
                    Some(o) if self.ranges.iter().all(|(_, x)| *x == o) => o,
                    _ => Outcome::Undecided,
                }
            }
            Rule::Directional => {
                let all_supported = !self.ranges.is_empty()
                    && self.ranges.iter().all(|(_, o)| *o == Outcome::Supported);
                if all_supported && holds.iter().all(|&h| h) {
                    Outcome::Supported
                } else {
                    Outcome::Undecided
                }
            }
            rule => rule.outcome(&holds),
        };
        let outcome = match outcome {
            Outcome::Supported if !exercised => Outcome::Undecided,
            o => o,
        };
        let shown = |o: Outcome| if self.exploration { o.explored() } else { o };
        let outcome = shown(outcome);
        Reading {
            hypothesis: self.hypothesis.clone(),
            test: self.test.clone(),
            rule: self.rule,
            seeds: self.seeds.clone(),
            horizon_years: self.horizon_years,
            quantity: self.quantity.clone(),
            value: self.value,
            interval: self.interval,
            per_seed: self.per_seed.clone(),
            lines: self
                .ranges
                .iter()
                .map(|(figure, o)| format!("{}: {figure}", shown(*o).as_str()))
                .chain(self.checks.iter().map(|(clause, h, _)| {
                    format!("{}: {clause}", if *h { "holds" } else { "fails" })
                }))
                .collect(),
            outcome,
            note: self.note.clone(),
            commit: commit.to_string(),
        }
    }

    /// Store the reading in [`readings_dir`], under the hypothesis's id, and
    /// return it. A reading that can't be stored is lost, so that panics.
    pub fn record(&self) -> Reading {
        self.record_in(&readings_dir())
    }

    /// Store the reading in `dir`, under the hypothesis's id.
    pub fn record_in(&self, dir: &Path) -> Reading {
        let reading = self.reading(&current_commit());
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("creating {}: {e}", dir.display()));
        let path = dir.join(format!("{}.json", reading.hypothesis));
        std::fs::write(&path, reading.to_json())
            .unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
        reading
    }
}

/// Where readings are stored: `$RINSANITY_READINGS_DIR`, or `readings/` at the
/// crate root (gitignored: readings change on every run).
pub fn readings_dir() -> PathBuf {
    match std::env::var_os("RINSANITY_READINGS_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).join("readings"),
    }
}

/// The commit a reading was taken on: `GITHUB_SHA` where CI sets it, else the
/// working tree's `HEAD` (marked `-dirty` if tracked files differ from it),
/// else `unknown`. Never fails a test.
pub fn current_commit() -> String {
    if let Ok(sha) = std::env::var("GITHUB_SHA")
        && !sha.is_empty()
    {
        return sha;
    }
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    match git(&["rev-parse", "HEAD"]) {
        Some(head) if !head.is_empty() => {
            match git(&["status", "--porcelain", "--untracked-files=no"]) {
                Some(status) if !status.is_empty() => format!("{head}-dirty"),
                _ => head,
            }
        }
        _ => "unknown".to_string(),
    }
}

// --- The file format -------------------------------------------------------

/// A flat JSON value: the only kinds a reading's file holds.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Str(String),
    /// A number, kept as its token so integers parse exactly.
    Num(String),
    Null,
    Array(Vec<Value>),
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A finite float as its shortest round-trip form; anything else is `null`.
fn json_number(x: Option<f64>) -> String {
    match x {
        Some(v) if v.is_finite() => format!("{v:?}"),
        _ => "null".to_string(),
    }
}

impl Reading {
    /// The file's bytes: keys sorted, one per line, ending in a newline.
    pub fn to_json(&self) -> String {
        let seeds = self
            .seeds
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let lines = self
            .lines
            .iter()
            .map(|l| json_string(l))
            .collect::<Vec<_>>()
            .join(", ");
        let per_seed = self
            .per_seed
            .iter()
            .map(|&v| json_number(Some(v)))
            .collect::<Vec<_>>()
            .join(", ");
        let fields: [(&str, String); 14] = [
            ("commit", json_string(&self.commit)),
            ("horizon_years", self.horizon_years.to_string()),
            ("hypothesis", json_string(&self.hypothesis)),
            ("interval_high", json_number(self.interval.map(|i| i.1))),
            ("interval_low", json_number(self.interval.map(|i| i.0))),
            ("lines", format!("[{lines}]")),
            ("note", json_string(&self.note)),
            ("outcome", json_string(self.outcome.as_str())),
            ("per_seed", format!("[{per_seed}]")),
            ("quantity", json_string(&self.quantity)),
            ("rule", json_string(self.rule.code())),
            ("seeds", format!("[{seeds}]")),
            ("test", json_string(&self.test)),
            ("value", json_number(self.value)),
        ];
        let body = fields
            .iter()
            .map(|(k, v)| format!("  {}: {v}", json_string(k)))
            .collect::<Vec<_>>()
            .join(",\n");
        format!("{{\n{body}\n}}\n")
    }

    /// Parse a stored reading. Strict: one flat object, exactly the keys
    /// [`Reading::to_json`] writes, each of its kind.
    pub fn from_json(text: &str) -> Result<Reading, String> {
        let mut fields = parse_object(text)?;
        let mut take = |key: &str| {
            fields
                .remove(key)
                .ok_or_else(|| format!("missing key '{key}'"))
        };
        let string = |key: &str, v: Value| match v {
            Value::Str(s) => Ok(s),
            other => Err(format!("'{key}' must be a string, got {other:?}")),
        };
        let number = |key: &str, v: Value| match v {
            Value::Num(t) => t
                .parse::<f64>()
                .map(Some)
                .map_err(|_| format!("'{key}' is not a number: {t}")),
            Value::Null => Ok(None),
            other => Err(format!("'{key}' must be a number or null, got {other:?}")),
        };
        let commit = string("commit", take("commit")?)?;
        let horizon_years = match take("horizon_years")? {
            Value::Num(t) => t
                .parse::<usize>()
                .map_err(|_| format!("'horizon_years' is not a whole number: {t}"))?,
            other => return Err(format!("'horizon_years' must be a number, got {other:?}")),
        };
        let hypothesis = string("hypothesis", take("hypothesis")?)?;
        let high = number("interval_high", take("interval_high")?)?;
        let low = number("interval_low", take("interval_low")?)?;
        let interval = match (low, high) {
            (Some(l), Some(h)) => Some((l, h)),
            (None, None) => None,
            _ => return Err("an interval needs both ends or neither".to_string()),
        };
        let lines = match take("lines")? {
            Value::Array(items) => items
                .into_iter()
                .map(|v| string("lines", v))
                .collect::<Result<Vec<_>, _>>()?,
            other => return Err(format!("'lines' must be an array, got {other:?}")),
        };
        let note = string("note", take("note")?)?;
        let outcome = Outcome::parse(&string("outcome", take("outcome")?)?)?;
        let per_seed = match take("per_seed")? {
            Value::Array(items) => items
                .into_iter()
                .map(|v| number("per_seed", v).map(|x| x.unwrap_or(f64::NAN)))
                .collect::<Result<Vec<_>, _>>()?,
            other => return Err(format!("'per_seed' must be an array, got {other:?}")),
        };
        let quantity = string("quantity", take("quantity")?)?;
        let rule = Rule::parse(&string("rule", take("rule")?)?)?;
        let seeds = match take("seeds")? {
            Value::Array(items) => items
                .into_iter()
                .map(|v| match v {
                    Value::Num(t) => t
                        .parse::<u64>()
                        .map_err(|_| format!("a seed is not a whole number: {t}")),
                    other => Err(format!("a seed must be a number, got {other:?}")),
                })
                .collect::<Result<Vec<_>, _>>()?,
            other => return Err(format!("'seeds' must be an array, got {other:?}")),
        };
        let test = string("test", take("test")?)?;
        let value = number("value", take("value")?)?;
        if let Some(extra) = fields.keys().next() {
            return Err(format!("unknown key '{extra}'"));
        }
        Ok(Reading {
            hypothesis,
            test,
            rule,
            seeds,
            horizon_years,
            quantity,
            value,
            interval,
            per_seed,
            lines,
            outcome,
            note,
            commit,
        })
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while self.at < self.bytes.len()
            && matches!(self.bytes[self.at], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn expect(&mut self, b: u8) -> Result<(), String> {
        self.skip_ws();
        if self.peek() == Some(b) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", b as char, self.at))
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = Vec::new();
        loop {
            let b = self.peek().ok_or("unterminated string")?;
            self.at += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let e = self.peek().ok_or("unterminated escape")?;
                    self.at += 1;
                    match e {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.at..self.at + 4)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .ok_or("short \\u escape")?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| format!("bad \\u escape '{hex}'"))?;
                            let c = char::from_u32(code)
                                .ok_or_else(|| format!("\\u{hex} is not a character"))?;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                            self.at += 4;
                        }
                        other => return Err(format!("bad escape '\\{}'", other as char)),
                    }
                }
                b if b < 0x20 => return Err("raw control character in a string".to_string()),
                b => out.push(b),
            }
        }
        String::from_utf8(out).map_err(|_| "a string is not UTF-8".to_string())
    }

    fn number(&mut self) -> Result<String, String> {
        let start = self.at;
        while matches!(
            self.peek(),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.at += 1;
        }
        let token = std::str::from_utf8(&self.bytes[start..self.at]).expect("ASCII");
        if token.parse::<f64>().is_err() {
            return Err(format!("bad number '{token}' at byte {start}"));
        }
        Ok(token.to_string())
    }

    fn scalar(&mut self) -> Result<Value, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => Ok(Value::Str(self.string()?)),
            Some(b'n') if self.bytes[self.at..].starts_with(b"null") => {
                self.at += 4;
                Ok(Value::Null)
            }
            Some(b'-' | b'0'..=b'9') => Ok(Value::Num(self.number()?)),
            _ => Err(format!("unexpected value at byte {}", self.at)),
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        self.skip_ws();
        if self.peek() != Some(b'[') {
            return self.scalar();
        }
        self.at += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Value::Array(items));
        }
        loop {
            // Arrays hold scalars only: the format is flat.
            items.push(self.scalar()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.at)),
            }
        }
    }
}

fn parse_object(text: &str) -> Result<BTreeMap<String, Value>, String> {
    let mut p = Parser {
        bytes: text.as_bytes(),
        at: 0,
    };
    p.expect(b'{')?;
    let mut fields = BTreeMap::new();
    p.skip_ws();
    if p.peek() == Some(b'}') {
        p.at += 1;
    } else {
        loop {
            p.skip_ws();
            let key = p.string()?;
            p.expect(b':')?;
            let value = p.value()?;
            if fields.insert(key.clone(), value).is_some() {
                return Err(format!("duplicate key '{key}'"));
            }
            p.skip_ws();
            match p.peek() {
                Some(b',') => p.at += 1,
                Some(b'}') => {
                    p.at += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", p.at)),
            }
        }
    }
    p.skip_ws();
    if p.at != p.bytes.len() {
        return Err(format!("trailing content at byte {}", p.at));
    }
    Ok(fields)
}

// --- The register ------------------------------------------------------------

/// A hypothesis the design states, and the part of the end state it hangs under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hypothesis {
    pub id: String,
    pub part: String,
    /// Retired in place (`**P2.** *Retired:* …`): the id stays, never reused,
    /// and nothing reads it.
    pub retired: bool,
    /// An exploration (`**P9.** *Exploration:* …`), or a finer hypothesis
    /// under one: it reads what the model does, with no real-world target,
    /// and its reading says shown or not shown, never supported.
    pub exploration: bool,
}

/// The hypotheses of an end-state document, in order: every bold id
/// (`**S1.**`, `**P1.**`, `**P1.1.**`), under the heading it sits beneath. An
/// id followed directly by `*Retired*` is retired; one followed directly by
/// `*Exploration*` is an exploration, and so is every finer id under it
/// (`P9.1` under `P9`).
pub fn hypotheses_in(design: &str) -> Vec<Hypothesis> {
    let mut part = String::new();
    let mut out: Vec<Hypothesis> = Vec::new();
    for line in design.lines() {
        if let Some(h) = line
            .strip_prefix("### ")
            .or_else(|| line.strip_prefix("## "))
        {
            part = h.trim().to_string();
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("**") {
            let after = &rest[start + 2..];
            let Some(end) = after.find("**") else { break };
            let token = &after[..end];
            rest = &after[end + 2..];
            if let Some(id) = token.strip_suffix('.').filter(|id| is_hypothesis_id(id))
                && !out.iter().any(|h| h.id == id)
            {
                let under_exploration = out.iter().any(|h| {
                    h.exploration
                        && id
                            .strip_prefix(h.id.as_str())
                            .is_some_and(|tail| tail.starts_with('.'))
                });
                out.push(Hypothesis {
                    id: id.to_string(),
                    part: part.clone(),
                    retired: rest.trim_start().starts_with("*Retired"),
                    exploration: under_exploration || rest.trim_start().starts_with("*Exploration"),
                });
            }
        }
    }
    out
}

/// A commit as the register prints it: the hash cut to 12 characters, with any
/// `-dirty` mark kept.
fn short_commit(commit: &str) -> String {
    let (hash, dirty) = match commit.strip_suffix("-dirty") {
        Some(hash) => (hash, "-dirty"),
        None => (commit, ""),
    };
    format!("{}{dirty}", hash.chars().take(12).collect::<String>())
}

/// `S`, `C` or `P`, then dot-separated whole numbers: `S1`, `P1`, `P14.1`.
fn is_hypothesis_id(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some('S' | 'C' | 'P'))
        && chars
            .as_str()
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The register: one row per hypothesis the design states, with its stored
/// reading or "no reading", then any reading whose hypothesis the design no
/// longer states. Read from the files alone, as a Markdown table.
pub fn register(design: &str, dir: &Path) -> Result<String, String> {
    let mut stored: BTreeMap<String, Reading> = BTreeMap::new();
    if dir.exists() {
        let entries =
            std::fs::read_dir(dir).map_err(|e| format!("reading {}: {e}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("reading {}: {e}", path.display()))?;
            let reading =
                Reading::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem != reading.hypothesis {
                return Err(format!(
                    "{} holds a reading of {}",
                    path.display(),
                    reading.hypothesis
                ));
            }
            stored.insert(reading.hypothesis.clone(), reading);
        }
    }

    let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
    let mut out = String::from(
        "| Part | Hypothesis | Outcome | Rule | Quantity | Lines | Note | Commit |\n|---|---|---|---|---|---|---|---|\n",
    );
    let mut row =
        |part: &str, id: &str, retired: bool, exploration: bool, reading: Option<&Reading>| {
            // An exploration's row says so, and never shows a target outcome: a
            // reading stored before the id became an exploration reads as none.
            let prefix = if exploration { "exploration: " } else { "" };
            let reading = reading.filter(|r| !exploration || r.outcome.is_exploration());
            match reading {
                _ if retired => {
                    let _ = writeln!(out, "| {} | {id} | retired |  |  |  |  |  |", cell(part));
                }
                None => {
                    let _ = writeln!(
                        out,
                        "| {} | {id} | {prefix}no reading |  |  |  |  |  |",
                        cell(part)
                    );
                }
                Some(r) => {
                    let mut quantity = r.quantity.clone();
                    if let Some(v) = r.value {
                        let _ = write!(quantity, " = {v:.4}");
                    }
                    if let Some((lo, hi)) = r.interval {
                        let _ = write!(quantity, " [{lo:.4}, {hi:.4}]");
                    }
                    let _ = write!(
                        quantity,
                        " ({} seed{}, {} years)",
                        r.seeds.len(),
                        if r.seeds.len() == 1 { "" } else { "s" },
                        r.horizon_years
                    );
                    let commit = short_commit(&r.commit);
                    let _ = writeln!(
                        out,
                        "| {} | {id} | {prefix}{} | {} | {} | {} | {} | {} |",
                        cell(part),
                        r.outcome.as_str(),
                        r.rule.code(),
                        cell(&quantity),
                        cell(&r.lines.join("; ")),
                        cell(&r.note),
                        cell(&commit)
                    );
                }
            }
        };
    let hypotheses = hypotheses_in(design);
    for h in &hypotheses {
        row(&h.part, &h.id, h.retired, h.exploration, stored.get(&h.id));
    }
    for (id, reading) in &stored {
        if !hypotheses.iter().any(|h| &h.id == id) {
            row("(not in the design)", id, false, false, Some(reading));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exact_rule_is_supported_when_every_check_holds_and_refuted_by_one_that_fails() {
        assert_eq!(Rule::Exact.outcome(&[true, true]), Outcome::Supported);
        assert_eq!(Rule::Exact.outcome(&[true, false]), Outcome::Refuted);
    }

    #[test]
    fn a_test_line_with_no_declared_refuted_line_never_infers_refuted() {
        assert_eq!(Rule::TestLine.outcome(&[true, true]), Outcome::Supported);
        assert_eq!(Rule::TestLine.outcome(&[false, true]), Outcome::Undecided);
    }

    #[test]
    fn a_necessary_condition_alone_is_undecided_at_best() {
        assert_eq!(Rule::Directional.outcome(&[true, true]), Outcome::Undecided);
        assert_eq!(Rule::Directional.outcome(&[false]), Outcome::Undecided);
    }

    #[test]
    fn a_direction_is_supported_when_most_seeds_agree_and_the_interval_excludes_zero() {
        // Most seeds positive, mean ± 2 SE wholly above zero.
        assert_eq!(
            directional_outcome(&[1.0, 1.2, 0.9, 1.1], Sign::Positive),
            Outcome::Supported
        );
        // The same, read for a fall.
        assert_eq!(
            directional_outcome(&[-1.0, -1.2, -0.9, -1.1], Sign::Negative),
            Outcome::Supported
        );
        // The wrong direction is not supported, and with no measured
        // sensitivity (#54) it is not refuted either.
        assert_eq!(
            directional_outcome(&[1.0, 1.2, 0.9, 1.1], Sign::Negative),
            Outcome::Undecided
        );
        // An interval that straddles zero.
        assert_eq!(
            directional_outcome(&[3.0, -2.0, 1.0, -1.5], Sign::Positive),
            Outcome::Undecided
        );
        // The mean's interval excludes zero but only half the seeds agree.
        assert_eq!(
            directional_outcome(&[10.0, 10.0, -0.1, -0.1], Sign::Positive),
            Outcome::Undecided
        );
        // One seed has no interval; a non-finite value reads nothing.
        assert_eq!(
            directional_outcome(&[1.0], Sign::Positive),
            Outcome::Undecided
        );
        assert_eq!(
            directional_outcome(&[1.0, f64::INFINITY, 1.1], Sign::Positive),
            Outcome::Undecided
        );
    }

    #[test]
    fn a_directional_reading_is_supported_only_when_every_direction_is() {
        let mut both = Reader::new("P1.3", "slow_t", Rule::Directional, &[1, 2, 3], 15, "q")
            .per_seed(&[1.0, 1.1, 0.9]);
        assert_eq!(
            both.direction("headroom, high less zero", &[1.0, 1.1, 0.9], Sign::Positive),
            Outcome::Supported
        );
        assert_eq!(
            both.direction("AvT, high less zero", &[-0.5, -0.4, -0.6], Sign::Negative),
            Outcome::Supported
        );
        let r = both.reading("abc");
        assert_eq!(r.rule.code(), "D");
        assert_eq!(r.outcome, Outcome::Supported);
        assert!(
            r.lines[0].starts_with("supported: headroom, high less zero > 0: 3 of 3 seeds > 0")
                && r.lines[0].contains("per seed [1.0000, 1.1000, 0.9000]")
                && r.lines[0].contains("mean 1.0000 ± 2 SE ["),
            "{:?}",
            r.lines
        );
        assert!(r.lines[1].starts_with("supported: AvT, high less zero < 0: 3 of 3 seeds < 0"));
        assert_eq!(Reading::from_json(&r.to_json()), Ok(r));

        let mut one_short = Reader::new("P1.4", "slow_t", Rule::Directional, &[1, 2], 50, "q");
        one_short.direction("a", &[1.0, 1.1], Sign::Positive);
        one_short.direction("b", &[1.0, -1.1], Sign::Positive);
        let r = one_short.reading("abc");
        assert_eq!(r.outcome, Outcome::Undecided);
        assert!(r.lines[1].starts_with("undecided: b > 0: 1 of 2 seeds > 0"));

        // A failing clause of the test's own line blocks supported.
        let mut blocked = Reader::new("P6.2", "slow_t", Rule::Directional, &[1, 2], 60, "q");
        blocked.direction("a", &[1.0, 1.1], Sign::Positive);
        blocked.check("substrate clause", false);
        assert_eq!(blocked.reading("abc").outcome, Outcome::Undecided);

        // No direction read: undecided.
        let unread = Reader::new("P8", "slow_t", Rule::Directional, &[1], 80, "q");
        assert_eq!(unread.reading("abc").outcome, Outcome::Undecided);
    }

    #[test]
    fn a_clause_checked_on_each_seed_holds_only_if_no_seed_has_a_counterexample() {
        let (line, holds) = on_each_seed("GUL ≤ SI", &[1, 2, 3], &[vec![], vec![], vec![]]);
        assert!(holds);
        assert_eq!(line, "GUL ≤ SI: holds on all 3 seeds");

        let (line, holds) = on_each_seed(
            "GUL ≤ SI",
            &[1, 2, 3],
            &[
                vec![],
                vec!["GUL 2 > SI 1".to_string(), "GUL 3 > SI 1".to_string()],
                vec!["GUL 5 > SI 4".to_string()],
            ],
        );
        assert!(!holds);
        assert_eq!(
            line,
            "GUL ≤ SI: fails on 2 of 3 seeds: seed 2 (2, first: GUL 2 > SI 1); seed 3 (1, first: GUL 5 > SI 4)"
        );
    }

    #[test]
    fn a_clause_counted_across_the_panel_holds_on_enough_seeds_and_names_those_that_missed() {
        // S10's entry preconditions: entry lifted solvent capacity on N of 12
        // seeds, read against a line of at least 9.
        let panel = [1, 2, 3, 4];
        let (line, holds) = on_enough_seeds("entry writes", &panel, &[1, 2, 4], 3);
        assert!(holds);
        assert_eq!(
            line,
            "entry writes: on 3 of 4 seeds (line: at least 3); missed on [3]"
        );

        let (line, holds) = on_enough_seeds("entry writes", &panel, &[2, 4], 3);
        assert!(!holds);
        assert_eq!(
            line,
            "entry writes: on 2 of 4 seeds (line: at least 3); missed on [1, 3]"
        );

        let (line, holds) = on_enough_seeds("entry writes", &panel, &panel, 3);
        assert!(holds);
        assert_eq!(
            line,
            "entry writes: on 4 of 4 seeds (line: at least 3); missed on none"
        );
    }

    #[test]
    #[should_panic(expected = "one list of counterexamples per seed")]
    fn a_clause_checked_on_each_seed_needs_one_list_per_seed() {
        on_each_seed("c", &[1, 2], &[vec![]]);
    }

    #[test]
    fn an_exact_clause_refutes_whatever_the_reading_s_rule() {
        // S9 reads its pooling half under D and its settlement half under E: a
        // settlement counterexample refutes it, as E does.
        let directional = |exact_holds: bool| {
            let mut r = Reader::new("S9", "slow_t", Rule::Directional, &[1, 2], 40, "q");
            r.direction("CV change", &[-1.0, -1.1], Sign::Negative);
            let returned = r.check_exact("capital never below zero", exact_holds);
            assert_eq!(returned, exact_holds);
            r.reading("abc")
        };
        assert_eq!(directional(true).outcome, Outcome::Supported);
        let refuted = directional(false);
        assert_eq!(refuted.outcome, Outcome::Refuted);
        assert_eq!(
            refuted.lines.last().map(String::as_str),
            Some("fails: (E) capital never below zero")
        );

        // A plain clause that fails beside a holding exact one stays undecided.
        let mut r = Reader::new("S9", "slow_t", Rule::Directional, &[1, 2], 40, "q");
        r.direction("CV change", &[-1.0, -1.1], Sign::Negative);
        r.check_exact("capital never below zero", true);
        r.check("cover binds", false);
        assert_eq!(r.reading("abc").outcome, Outcome::Undecided);

        // Under a test line too.
        let mut t = Reader::new("S9", "slow_t", Rule::TestLine, &[1], 40, "q");
        t.check("a", true);
        t.check_exact("b", false);
        assert_eq!(t.reading("abc").outcome, Outcome::Refuted);
    }

    #[test]
    fn a_case_that_never_arises_leaves_an_exact_reading_undecided_not_supported() {
        // S10's path is read only where a founder reaches the floor: a run where
        // none does checks no case, which supports nothing and refutes nothing.
        let exact = |arises: bool, invariant_holds: bool| {
            let mut r = Reader::new("S10", "slow_t", Rule::Exact, &[1, 2], 10, "q");
            let returned = r.check_precondition("a founder reaches the floor", arises);
            assert_eq!(returned, arises);
            r.check("the floor is absorbing", invariant_holds);
            r.reading("abc")
        };
        assert_eq!(exact(true, true).outcome, Outcome::Supported);
        let unexercised = exact(false, true);
        assert_eq!(unexercised.outcome, Outcome::Undecided);
        assert_eq!(
            unexercised.lines[0],
            "fails: (precondition) a founder reaches the floor"
        );
        // A counterexample still refutes.
        assert_eq!(exact(false, false).outcome, Outcome::Refuted);
        assert_eq!(exact(true, false).outcome, Outcome::Refuted);

        // Under another rule it only blocks supported, as a check does.
        let mut d = Reader::new("S9", "slow_t", Rule::Directional, &[1, 2], 40, "q");
        d.direction("a", &[-1.0, -1.1], Sign::Negative);
        d.check_precondition("the cat process fires", false);
        assert_eq!(d.reading("abc").outcome, Outcome::Undecided);
    }

    #[test]
    fn a_range_reads_the_panel_interval_against_the_domains_range() {
        let r = |lo, hi| Some((lo, hi));
        // Two-sided: inside, wholly outside on either side, straddling.
        assert_eq!(
            range_outcome(r(0.012, 0.018), Some(0.01), Some(0.02)),
            Outcome::Supported
        );
        assert_eq!(
            range_outcome(r(0.03, 0.04), Some(0.01), Some(0.02)),
            Outcome::Refuted
        );
        assert_eq!(
            range_outcome(r(0.001, 0.005), Some(0.01), Some(0.02)),
            Outcome::Refuted
        );
        assert_eq!(
            range_outcome(r(0.015, 0.025), Some(0.01), Some(0.02)),
            Outcome::Undecided
        );
        // One-sided (C2's "> 1"): refuted only wholly at or below the bound.
        assert_eq!(
            range_outcome(r(1.2, 3.0), Some(1.0), None),
            Outcome::Supported
        );
        assert_eq!(
            range_outcome(r(0.4, 1.0), Some(1.0), None),
            Outcome::Refuted
        );
        assert_eq!(
            range_outcome(r(0.8, 1.3), Some(1.0), None),
            Outcome::Undecided
        );
        // No interval (one seed) reads nothing.
        assert_eq!(
            range_outcome(None, Some(0.0), Some(1.0)),
            Outcome::Undecided
        );
    }

    #[test]
    fn a_range_reading_stores_its_per_seed_values_and_each_figure_it_was_read_against() {
        let mut one = Reader::new("C1", "slow_c", Rule::Range, &[1, 2, 3], 80, "q")
            .per_seed(&[0.012, 0.014, 0.016]);
        assert_eq!(
            one.against("1–2% (§6)", Some(0.01), Some(0.02)),
            Outcome::Supported
        );
        let r = one.reading("abc");
        assert_eq!(r.rule.code(), "R");
        assert_eq!(r.outcome, Outcome::Supported);
        assert_eq!(r.per_seed, vec![0.012, 0.014, 0.016]);
        assert!(
            r.lines[0].starts_with("supported: interval [")
                && r.lines[0].ends_with("] against 1–2% (§6)"),
            "{:?}",
            r.lines
        );
        assert_eq!(Reading::from_json(&r.to_json()), Ok(r));

        // Read against two figures whose choice is not declared: the outcome is
        // the one both give, else undecided; each figure keeps its own line.
        let mut both =
            Reader::new("C4", "slow_c", Rule::Range, &[1, 2], 80, "q").per_seed(&[0.25, 0.27]);
        both.against("20–30% (benign)", Some(0.20), Some(0.30));
        both.against("45–50% (richer base)", Some(0.45), Some(0.50));
        let r = both.reading("abc");
        assert_eq!(r.outcome, Outcome::Undecided);
        assert!(r.lines[0].starts_with("supported: "));
        assert!(r.lines[1].starts_with("refuted: "));

        let mut neither =
            Reader::new("C4", "slow_c", Rule::Range, &[1, 2], 80, "q").per_seed(&[0.05, 0.06]);
        neither.against("20–30% (benign)", Some(0.20), Some(0.30));
        neither.against("45–50% (richer base)", Some(0.45), Some(0.50));
        assert_eq!(neither.reading("abc").outcome, Outcome::Refuted);

        let unread = Reader::new("C8", "slow_c", Rule::Range, &[1], 80, "q");
        assert_eq!(unread.reading("abc").outcome, Outcome::Undecided);
    }

    fn panel_reader() -> Reader {
        let mut reader = Reader::new(
            "P1.1",
            "slow_example",
            Rule::TestLine,
            &[1, 2, 3, 4],
            80,
            "mean crossings per seed",
        )
        .per_seed(&[4.0, 6.0, 5.0, 5.0]);
        reader.check("median 5 >= 4", true);
        reader.check("every seed crosses \"at least\" once", false);
        reader
    }

    #[test]
    fn a_panel_reads_its_mean_with_two_standard_errors_over_seeds() {
        let r = panel_reader().reading("abc");
        assert_eq!(r.value, Some(5.0));
        // Sample sd of [4, 6, 5, 5] is sqrt(2/3); SE is that over 2; ±2 SE.
        let half = 2.0 * ((2.0f64 / 3.0) / 4.0).sqrt();
        let (lo, hi) = r.interval.expect("four seeds give an interval");
        assert!((lo - (5.0 - half)).abs() < 1e-12 && (hi - (5.0 + half)).abs() < 1e-12);

        let one = Reader::new("P1.2", "t", Rule::TestLine, &[2024], 80, "q").per_seed(&[3.0]);
        assert_eq!(
            one.reading("abc").interval,
            None,
            "one seed has no interval"
        );
    }

    #[test]
    fn a_reading_records_each_clause_and_the_outcome_its_rule_gives() {
        let r = panel_reader().reading("abc");
        assert_eq!(
            r.lines,
            vec![
                "holds: median 5 >= 4".to_string(),
                "fails: every seed crosses \"at least\" once".to_string()
            ]
        );
        assert_eq!(r.outcome, Outcome::Undecided, "T never infers refuted");
    }

    #[test]
    fn the_file_is_flat_sorted_and_ends_as_the_hooks_leave_it() {
        let r = Reader::new("P9.3", "slow_t", Rule::TestLine, &[7], 80, "ratio")
            .value(1.5)
            .note("one seed")
            .reading("deadbeef");
        let mut r = r;
        r.lines = vec!["holds: ratio 1.5 > 1.2".to_string()];
        r.outcome = Outcome::Supported;
        let expected = "{\n  \"commit\": \"deadbeef\",\n  \"horizon_years\": 80,\n  \"hypothesis\": \"P9.3\",\n  \"interval_high\": null,\n  \"interval_low\": null,\n  \"lines\": [\"holds: ratio 1.5 > 1.2\"],\n  \"note\": \"one seed\",\n  \"outcome\": \"supported\",\n  \"per_seed\": [],\n  \"quantity\": \"ratio\",\n  \"rule\": \"T\",\n  \"seeds\": [7],\n  \"test\": \"slow_t\",\n  \"value\": 1.5\n}\n";
        assert_eq!(r.to_json(), expected);
        assert!(
            r.to_json().lines().all(|l| l == l.trim_end()),
            "no trailing whitespace"
        );
    }

    #[test]
    fn a_stored_reading_parses_back_to_what_was_written() {
        let r = panel_reader()
            .note("tab\there, newline\nthere")
            .reading("abc-dirty");
        assert_eq!(Reading::from_json(&r.to_json()), Ok(r));
    }

    #[test]
    fn a_value_that_is_not_finite_is_stored_as_null() {
        let r = Reader::new("P1.4", "t", Rule::Directional, &[1], 50, "period")
            .value(f64::INFINITY)
            .reading("abc");
        let back = Reading::from_json(&r.to_json()).expect("parses");
        assert_eq!(back.value, None);
    }

    #[test]
    fn the_parser_is_strict() {
        let good = panel_reader().reading("abc").to_json();
        assert!(Reading::from_json(&good).is_ok());
        let cases = [
            good.replace("\"note\"", "\"nite\""), // unknown + missing key
            good.replace("\n}\n", ",\n  \"extra\": 1\n}\n"), // unknown key
            good.replace("\"rule\": \"T\"", "\"rule\": \"X\""), // unknown rule
            good.replace("\"outcome\": \"undecided\"", "\"outcome\": \"maybe\""),
            good.replace("\"horizon_years\": 80", "\"horizon_years\": 80.5"),
            good.replace("\"seeds\": [1, 2, 3, 4]", "\"seeds\": [[1]]"), // nested
            good.replace("\"seeds\": [1, 2, 3, 4]", "\"seeds\": {}"),
            good.replace("\"commit\": \"abc\"", "\"commit\": true"),
            format!("{good}x"), // trailing content
            good.replace("\"interval_low\": ", "\"interval_low\": null, \"x\": "),
            good.replacen(
                "\"commit\": \"abc\",",
                "\"commit\": \"abc\",\n  \"commit\": \"abc\",",
                1,
            ), // duplicate
        ];
        for (i, bad) in cases.iter().enumerate() {
            assert!(
                Reading::from_json(bad).is_err(),
                "case {i} parsed but should not: {bad}"
            );
        }
    }

    const DESIGN: &str = "\
# End state

## The substrate is physically correct

- **S1.** Ground-up loss never exceeds sum insured. *Rule* E.
- **S2.** No claim below attachment, unlike S1 (not bold).

## The phenomena

### P1: underwriting cycle

Coverage map **#1**. **P1.** The model reproduces the cycle.

- **P1.1.** The rate index oscillates.
- **P1.2.** One run shows a hard phase. *Test* the same as **P1.1.**

### P14: cat-model homogeneity

- **P14.1.** The belief effect survives.
";

    #[test]
    fn the_design_states_its_hypotheses_under_their_parts() {
        let hs = hypotheses_in(DESIGN);
        let got: Vec<(&str, &str)> = hs
            .iter()
            .map(|h| (h.id.as_str(), h.part.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("S1", "The substrate is physically correct"),
                ("S2", "The substrate is physically correct"),
                ("P1", "P1: underwriting cycle"),
                ("P1.1", "P1: underwriting cycle"),
                ("P1.2", "P1: underwriting cycle"),
                ("P14.1", "P14: cat-model homogeneity"),
            ]
        );
    }

    const RETIRING: &str = "\
## The phenomena

### P2: a mechanism with no basis

Coverage map **#2**. **P2.** *Retired:* no source shows it.

### P3: herding

Coverage map **#3**. **P3.** Quotes cluster behind the lead.
";

    #[test]
    fn a_retired_hypothesis_keeps_its_id_and_reads_as_retired_in_the_register() {
        let hs = hypotheses_in(RETIRING);
        let got: Vec<(&str, bool)> = hs.iter().map(|h| (h.id.as_str(), h.retired)).collect();
        assert_eq!(got, vec![("P2", true), ("P3", false)]);

        // A stale reading of a retired id is neither read nor an orphan: the row
        // says retired, whatever the directory holds.
        let dir = fixture_dir("retired");
        let mut stale = panel_reader().reading("abc");
        stale.hypothesis = "P2".to_string();
        std::fs::write(dir.join("P2.json"), stale.to_json()).unwrap();
        let table = register(RETIRING, &dir).expect("the register derives");
        let rows: Vec<&str> = table.lines().collect();
        assert_eq!(rows.len(), 2 + 2, "header and two hypotheses: {table}");
        assert!(
            rows[2].starts_with("| P2: a mechanism with no basis | P2 | retired |"),
            "{table}"
        );
        assert!(!table.contains("(not in the design)"), "{table}");
        assert!(rows[3].contains("| P3 | no reading |"), "{table}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    const EXPLORING: &str = "\
## The phenomena

### P9: a behaviour not shown at Lloyd's

Coverage map **#9**. **P9.** *Exploration:* the model shows self-selection.

- **P9.1.** In the reference market the gap is inside noise.

### P10: a target

Coverage map **#10**. **P10.** Rate on line falls with attachment.

- **P10.1.** Hardening is non-uniform.
";

    #[test]
    fn an_exploration_marks_its_part_and_every_finer_hypothesis_under_it() {
        let hs = hypotheses_in(EXPLORING);
        let got: Vec<(&str, bool, bool)> = hs
            .iter()
            .map(|h| (h.id.as_str(), h.exploration, h.retired))
            .collect();
        assert_eq!(
            got,
            vec![
                ("P9", true, false),
                ("P9.1", true, false),
                ("P10", false, false),
                ("P10.1", false, false),
            ]
        );
    }

    #[test]
    fn an_exploration_reading_says_what_the_model_shows_never_support() {
        // A line that holds: the model shows it.
        let mut shown = Reader::new("P9", "slow_t", Rule::TestLine, &[1, 2], 60, "gap")
            .per_seed(&[0.2, 0.3])
            .exploration();
        shown.check("the gap is positive on every seed", true);
        let r = shown.reading("abc");
        assert_eq!(r.outcome, Outcome::Shown);
        assert_eq!(r.outcome.as_str(), "shown");
        assert_eq!(Reading::from_json(&r.to_json()), Ok(r));

        // A line that fails: the model doesn't show it (not undecided, not refuted).
        let mut not = Reader::new("P9", "slow_t", Rule::TestLine, &[1, 2], 60, "gap").exploration();
        not.check("the gap is positive on every seed", false);
        let r = not.reading("abc");
        assert_eq!(r.outcome, Outcome::NotShown);
        assert_eq!(r.outcome.as_str(), "not shown");
        assert_eq!(Reading::from_json(&r.to_json()), Ok(r));

        // A directional exploration (P12.1, which way selection moves the
        // reserving bias): each direction's line reads shown or not shown, never
        // supported.
        let mut dir = Reader::new(
            "P12.1",
            "slow_t",
            Rule::Directional,
            &[1, 2, 3],
            205,
            "drift",
        )
        .exploration();
        dir.direction("reserving-bias drift", &[0.1, 0.2, 0.15], Sign::Positive);
        dir.direction("hurdle-rate drift", &[0.1, -0.2, 0.15], Sign::Positive);
        let r = dir.reading("abc");
        assert_eq!(r.outcome, Outcome::NotShown, "one direction isn't shown");
        assert!(
            r.lines[0].starts_with("shown: reserving-bias drift > 0"),
            "{:?}",
            r.lines
        );
        assert!(
            r.lines[1].starts_with("not shown: hurdle-rate drift > 0"),
            "{:?}",
            r.lines
        );
        assert!(
            !r.lines.iter().any(|l| l.starts_with("supported")),
            "{:?}",
            r.lines
        );

        // A counterexample is still a counterexample: the test asserts on it.
        let mut broken = Reader::new("P9", "slow_t", Rule::TestLine, &[1], 60, "gap").exploration();
        assert!(!broken.check_exact("capital never below zero", false));
        assert_eq!(broken.reading("abc").outcome, Outcome::NotShown);
    }

    #[test]
    fn the_register_shows_an_exploration_as_one_and_never_a_target_outcome_for_it() {
        let dir = fixture_dir("exploration");
        let mut p9 = Reader::new("P9", "slow_t", Rule::TestLine, &[1, 2], 60, "gap").exploration();
        p9.check("the gap is positive", true);
        p9.record_in(&dir);
        // A stale reading from before P9.1 was an exploration claims support:
        // the register doesn't show it as one.
        let mut stale = panel_reader().reading("abc");
        stale.hypothesis = "P9.1".to_string();
        stale.outcome = Outcome::Supported;
        std::fs::write(dir.join("P9.1.json"), stale.to_json()).unwrap();

        let table = register(EXPLORING, &dir).expect("the register derives");
        let row = |id: &str| {
            table
                .lines()
                .find(|r| r.contains(&format!("| {id} |")))
                .unwrap_or_else(|| panic!("no row for {id}: {table}"))
                .to_string()
        };
        assert!(
            row("P9").contains("| P9 | exploration: shown | T |"),
            "{table}"
        );
        assert!(
            row("P9.1").contains("| P9.1 | exploration: no reading |"),
            "{table}"
        );
        assert!(!table.contains("supported"), "{table}");
        assert!(row("P10").contains("| P10 | no reading |"), "{table}");
        assert!(!table.contains("(not in the design)"), "{table}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_real_end_state_states_its_hypotheses() {
        let design = include_str!("../docs/system-design/end-state.md");
        let hs = hypotheses_in(design);
        let ids: Vec<&str> = hs.iter().map(|h| h.id.as_str()).collect();
        for id in [
            "S1", "S9", "S10", "C1", "C8", "P1", "P1.4", "P6.2", "P6.3", "P9.3", "P14.1",
        ] {
            assert!(ids.contains(&id), "{id} missing from {ids:?}");
        }
        let retired: Vec<&str> = hs
            .iter()
            .filter(|h| h.retired)
            .map(|h| h.id.as_str())
            .collect();
        assert_eq!(
            retired,
            vec!["P2", "P7", "P9.2", "P11"],
            "the retired ids keep their place"
        );
        let explorations: Vec<&str> = hs
            .iter()
            .filter(|h| h.exploration)
            .map(|h| h.id.as_str())
            .collect();
        assert_eq!(
            explorations,
            vec!["P1.4", "P9", "P9.1", "P9.2", "P9.3", "P12", "P12.1"],
            "P1.4 is an exploration under a phenomenon that isn't one; P9 and P12 \
             are explorations, with every finer hypothesis under them"
        );
        for id in ["P1", "P1.1", "P1.2", "P1.3"] {
            let h = hs.iter().find(|h| h.id == id).unwrap();
            assert!(!h.exploration, "{id} stays a hypothesis");
        }
    }

    #[test]
    fn the_register_lists_p9_2_as_retired_under_its_exploration_as_it_does_p2_p7_and_p11() {
        // P9.2 is retired under P9, an exploration: its row says retired, not
        // "exploration: …", and a stale reading of it is neither read nor an orphan.
        let design = include_str!("../docs/system-design/end-state.md");
        let dir = fixture_dir("retired-p9-2");
        for id in ["P2", "P9.2"] {
            let mut stale = panel_reader().reading("abc");
            stale.hypothesis = id.to_string();
            std::fs::write(dir.join(format!("{id}.json")), stale.to_json()).unwrap();
        }
        let table = register(design, &dir).expect("the register derives");
        for id in ["P2", "P7", "P9.2", "P11"] {
            let row = table
                .lines()
                .find(|r| r.contains(&format!("| {id} |")))
                .unwrap_or_else(|| panic!("no row for {id}: {table}"));
            assert!(row.contains(&format!("| {id} | retired |")), "{row}");
        }
        assert!(!table.contains("(not in the design)"), "{table}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn fixture_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rinsanity-readings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_register_is_derived_from_the_files_alone() {
        let dir = fixture_dir("register");
        let reading = panel_reader().reading("0123456789abcdef");
        std::fs::write(dir.join("P1.1.json"), reading.to_json()).unwrap();
        let mut orphan = reading.clone();
        orphan.hypothesis = "P99".to_string();
        std::fs::write(dir.join("P99.json"), orphan.to_json()).unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();

        let table = register(DESIGN, &dir).expect("the register derives");
        let rows: Vec<&str> = table.lines().collect();
        assert!(rows[0].starts_with("| Part | Hypothesis | Outcome |"));
        let row = |id: &str| {
            rows.iter()
                .find(|r| r.contains(&format!("| {id} |")))
                .unwrap_or_else(|| panic!("no row for {id}: {table}"))
                .to_string()
        };
        assert!(row("S1").contains("| no reading |"));
        assert!(row("P1.2").contains("| no reading |"));
        let p11 = row("P1.1");
        assert!(p11.contains("| undecided | T |"), "{p11}");
        assert!(p11.contains("mean crossings per seed = 5.0000 ["), "{p11}");
        assert!(p11.contains("(4 seeds, 80 years)"), "{p11}");
        assert!(
            p11.contains("| 0123456789ab |"),
            "the commit, shortened: {p11}"
        );
        assert!(row("P99").starts_with("| (not in the design) |"));
        assert_eq!(rows.len(), 2 + 6 + 1, "header, six hypotheses, one orphan");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_phenomenon_outside_its_line_is_stored_as_such_rather_than_raised() {
        let dir = fixture_dir("outside");
        // A test line that fails: recording neither panics nor infers refuted.
        let reading = panel_reader().record_in(&dir);
        assert_eq!(reading.outcome, Outcome::Undecided);
        let stored =
            Reading::from_json(&std::fs::read_to_string(dir.join("P1.1.json")).unwrap()).unwrap();
        assert_eq!(stored.outcome, Outcome::Undecided);
        assert!(stored.lines.iter().any(|l| l.starts_with("fails: ")));
        assert!(!stored.commit.is_empty(), "the commit is always written");

        // An exact rule's counterexample is stored as refuted; the test then
        // asserts on the check, which is what fails it.
        let mut exact = Reader::new("P6.1", "t", Rule::Exact, &[2024], 60, "q");
        let holds = exact.check("nothing trades inside the lag", false);
        assert_eq!(exact.record_in(&dir).outcome, Outcome::Refuted);
        assert!(!holds);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_register_shortens_a_commit_but_keeps_its_dirty_mark() {
        assert_eq!(short_commit("0123456789abcdef"), "0123456789ab");
        assert_eq!(short_commit("0123456789abcdef-dirty"), "0123456789ab-dirty");
        assert_eq!(short_commit("unknown"), "unknown");
    }

    #[test]
    fn the_register_refuses_a_malformed_or_misfiled_reading() {
        let dir = fixture_dir("malformed");
        std::fs::write(dir.join("P1.1.json"), "{\"hypothesis\": \"P1.1\"}\n").unwrap();
        assert!(
            register(DESIGN, &dir).is_err(),
            "a malformed file is an error"
        );

        let dir = fixture_dir("misfiled");
        std::fs::write(dir.join("P1.2.json"), panel_reader().reading("a").to_json()).unwrap();
        assert!(
            register(DESIGN, &dir).is_err(),
            "a file under another id is an error"
        );
    }

    #[test]
    fn with_no_readings_every_hypothesis_shows_no_reading() {
        let missing = std::env::temp_dir().join("rinsanity-readings-none-at-all");
        let table = register(DESIGN, &missing).expect("an absent directory is no readings");
        assert_eq!(table.matches("| no reading |").count(), 6);
    }
}
