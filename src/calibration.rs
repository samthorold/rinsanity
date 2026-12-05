//! The calibration statistics: what C1–C12 (`docs/system-design/end-state.md`,
//! *The reference market is calibrated*), and P5's line-level retention, read
//! off one run's `cycle` emission.
//! Each function is one statistic per seed, computed from that seed's years
//! alone; the slow test reads them over the panel under rule R.

use crate::YearReport;

/// The columns of one year's emission the calibration hypotheses read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationYear {
    pub year: usize,
    pub tiv: f64,
    pub written_premium: f64,
    pub net_earned_premium: f64,
    pub cat_losses: f64,
    pub attritional_loss_ratio: f64,
    pub combined_ratio: f64,
    pub renewal_retention: f64,
    pub band_renewal: f64,
    pub insolvencies: usize,
    pub solvent_count: usize,
    pub solvent_capital: f64,
    pub solvent_tail_loss: f64,
    pub solvent_requirement: f64,
    pub solvent_opening_capital: f64,
    pub solvent_opening_requirement: f64,
    pub entrant_capital: f64,
    pub premium_net_of_expenses: f64,
    pub incurred_losses: f64,
    pub central_fund_levy: f64,
    pub investment_income: f64,
    pub distributions: f64,
    pub releases: f64,
    pub mean_release_level: f64,
}

impl From<&YearReport> for CalibrationYear {
    fn from(r: &YearReport) -> Self {
        CalibrationYear {
            year: r.year,
            tiv: r.tiv,
            written_premium: r.written_premium,
            net_earned_premium: r.net_earned_premium,
            cat_losses: r.cat_losses,
            attritional_loss_ratio: r.attritional_loss_ratio,
            combined_ratio: r.combined_ratio,
            renewal_retention: r.renewal_retention,
            band_renewal: r.band_renewal,
            insolvencies: r.insolvencies,
            solvent_count: r.solvent_count,
            solvent_capital: r.solvent_capital,
            solvent_tail_loss: r.solvent_tail_loss,
            solvent_requirement: r.solvent_requirement,
            solvent_opening_capital: r.solvent_opening_capital,
            solvent_opening_requirement: r.solvent_opening_requirement,
            entrant_capital: r.entrant_capital,
            premium_net_of_expenses: r.premium_net_of_expenses,
            incurred_losses: r.incurred_losses,
            central_fund_levy: r.central_fund_levy,
            investment_income: r.investment_income,
            distributions: r.distributions,
            releases: r.releases,
            mean_release_level: r.mean_release_level,
        }
    }
}

/// The years at the start of each run that are warm-up: they fill the first
/// trailing mean and are neither major-cat nor benign years.
pub const WARM_UP_YEARS: usize = 10;

/// A year's kind on the end state's major-cat split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YearKind {
    /// One of the first [`WARM_UP_YEARS`] of the run.
    WarmUp,
    /// A year that earned nothing, whose catastrophe ratio is undefined.
    Unread,
    /// The year's catastrophe loss over net earned premium is above its mean
    /// over the ten years before.
    MajorCat,
    /// At or below that mean.
    Benign,
}

/// The year's catastrophe loss over its net earned premium: the model's
/// counterpart of Lloyd's major claims ratio. `None` in a year that earned
/// nothing.
fn cat_ratio(y: &CalibrationYear) -> Option<f64> {
    (y.net_earned_premium > 0.0).then(|| y.cat_losses / y.net_earned_premium)
}

/// Each year's kind, the line §6 draws with Lloyd's major claims ratio: a
/// *major-cat year* is one whose catastrophe ratio is above its trailing
/// ten-year mean (the ten years before it, those that earned something), a
/// *benign year* one at or below it. The first [`WARM_UP_YEARS`] are warm-up.
pub fn major_cat_split(years: &[CalibrationYear]) -> Vec<YearKind> {
    let ratios: Vec<Option<f64>> = years.iter().map(cat_ratio).collect();
    (0..years.len())
        .map(|t| {
            if t < WARM_UP_YEARS {
                return YearKind::WarmUp;
            }
            let Some(ratio) = ratios[t] else {
                return YearKind::Unread;
            };
            let trailing = mean(ratios[t - WARM_UP_YEARS..t].iter().flatten().copied());
            if trailing.is_nan() {
                YearKind::Unread
            } else if ratio > trailing {
                YearKind::MajorCat
            } else {
                YearKind::Benign
            }
        })
        .collect()
}

/// Which years a statistic is taken over: every year (the warm-up included),
/// the *major-cat years* or the *benign years* of [`major_cat_split`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Years {
    All,
    MajorCat,
    Benign,
}

/// The years of `years` that `which` admits, in order.
fn select(years: &[CalibrationYear], which: Years) -> Vec<&CalibrationYear> {
    let kind = match which {
        Years::All => return years.iter().collect(),
        Years::MajorCat => YearKind::MajorCat,
        Years::Benign => YearKind::Benign,
    };
    years
        .iter()
        .zip(major_cat_split(years))
        .filter(|(_, k)| *k == kind)
        .map(|(y, _)| y)
        .collect()
}

fn mean(xs: impl IntoIterator<Item = f64>) -> f64 {
    let (sum, n) = xs
        .into_iter()
        .fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    if n == 0 { f64::NAN } else { sum / n as f64 }
}

/// C1: the mean over years of `cat_losses / tiv`.
pub fn cat_loss_to_tiv(years: &[CalibrationYear]) -> f64 {
    mean(
        years
            .iter()
            .filter(|y| y.tiv > 0.0)
            .map(|y| y.cat_losses / y.tiv),
    )
}

/// C2: the sample standard deviation of the year's `cat_losses` over its
/// mean, taken over `which` years. NaN with fewer than two years or no loss.
pub fn cat_loss_cv(years: &[CalibrationYear], which: Years) -> f64 {
    let xs: Vec<f64> = select(years, which)
        .into_iter()
        .map(|y| y.cat_losses)
        .collect();
    let m = mean(xs.iter().copied());
    if xs.len() < 2 || m.is_nan() || m <= 0.0 {
        return f64::NAN;
    }
    let var = xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (xs.len() - 1) as f64;
    var.sqrt() / m
}

/// C3: the mean over years of `written_premium / tiv`, the effective rate on
/// line the insureds paid.
pub fn premium_to_tiv(years: &[CalibrationYear]) -> f64 {
    mean(
        years
            .iter()
            .filter(|y| y.tiv > 0.0)
            .map(|y| y.written_premium / y.tiv),
    )
}

/// C4: the mean of the emission's `attritional_loss_ratio` (on net earned
/// premium) over `which` years.
pub fn attritional_loss_ratio(years: &[CalibrationYear], which: Years) -> f64 {
    mean(
        select(years, which)
            .into_iter()
            .map(|y| y.attritional_loss_ratio),
    )
}

/// C5 (every year), C6 (benign years) and C7 (major-cat years): the mean of the
/// emission's `combined_ratio` over `which` years, on §6's definition (loss
/// ratio plus expense ratio, over net earned premium).
pub fn combined_ratio(years: &[CalibrationYear], which: Years) -> f64 {
    mean(select(years, which).into_iter().map(|y| y.combined_ratio))
}

/// The human read of P1.2's ordering: the mean combined ratio over the run's
/// major-cat years and over its benign years, on [`major_cat_split`], with how
/// many years of each kind it is taken over.
pub fn combined_ratio_read(years: &[CalibrationYear]) -> String {
    let count = |which| select(years, which).len();
    format!(
        "mean combined ratio {:.2} over {} major-cat years, {:.2} over {} benign years",
        combined_ratio(years, Years::MajorCat),
        count(Years::MajorCat),
        combined_ratio(years, Years::Benign),
        count(Years::Benign),
    )
}

/// C9: insolvencies per syndicate-year over `which` years, the year's
/// insolvencies summed over the syndicates at risk in it summed. A syndicate
/// is at risk in a year it opened solvent: the solvent count at the close
/// plus those that reached the floor in it. NaN with none at risk.
pub fn insolvency_frequency(years: &[CalibrationYear], which: Years) -> f64 {
    let (failed, at_risk) = select(years, which)
        .into_iter()
        .fold((0usize, 0usize), |(f, n), y| {
            (f + y.insolvencies, n + y.solvent_count + y.insolvencies)
        });
    if at_risk == 0 {
        f64::NAN
    } else {
        failed as f64 / at_risk as f64
    }
}

/// The mean of `f` over years 1.., skipping year 0, which has nothing expiring
/// and reads 0.
fn mean_after_first_year(years: &[CalibrationYear], f: impl Fn(&CalibrationYear) -> f64) -> f64 {
    mean(years.iter().filter(|y| y.year > 0).map(f))
}

/// C8: the mean `band_renewal`, whether an insured's band was bound again at
/// all: the whole-account retention §6's figure counts.
pub fn band_renewal(years: &[CalibrationYear]) -> f64 {
    mean_after_first_year(years, |y| y.band_renewal)
}

/// C10: the mean proportional change in market capacity from each of `which`
/// years to the next, capacity read as `written_premium` (the model's gross
/// written premium, §6 *By major-cat year*'s first column). A year with no next
/// year in the run, or that wrote nothing, is skipped. NaN with none to read.
pub fn capacity_change(years: &[CalibrationYear], which: Years) -> f64 {
    let kind = match which {
        Years::All => None,
        Years::MajorCat => Some(YearKind::MajorCat),
        Years::Benign => Some(YearKind::Benign),
    };
    let split = major_cat_split(years);
    mean(
        years
            .iter()
            .zip(years.iter().skip(1))
            .zip(split)
            .filter(|((y, _), k)| kind.is_none_or(|kind| *k == kind) && y.written_premium > 0.0)
            .map(|((y, next), _)| next.written_premium / y.written_premium - 1.0),
    )
}

/// C10: how much more premium grew after a catastrophe than after a benign
/// year: [`capacity_change`] after the major-cat years less the same after the
/// benign years. A market growing at a steady rate whatever its catastrophes
/// reads zero. NaN where either side has nothing to read.
pub fn relative_premium_change(years: &[CalibrationYear]) -> f64 {
    capacity_change(years, Years::MajorCat) - capacity_change(years, Years::Benign)
}

/// The years after the first [`WARM_UP_YEARS`] of the run.
fn after_warm_up(years: &[CalibrationYear]) -> impl Iterator<Item = &CalibrationYear> {
    years.iter().skip(WARM_UP_YEARS)
}

/// C11: capital over the premium-risk requirement before Lloyd's 1.35 and the
/// buffer, the mean over the years after warm-up of the solvent syndicates'
/// capital over their 1-in-200 net underwriting loss, each summed across them. A
/// year whose solvent syndicates carry no tail loss has no ratio and is skipped.
/// NaN with no year to read.
pub fn solvency_ratio(years: &[CalibrationYear]) -> f64 {
    mean(
        after_warm_up(years)
            .filter(|y| y.solvent_tail_loss > 0.0)
            .map(|y| y.solvent_capital / y.solvent_tail_loss),
    )
}

/// C12: the long-run catastrophe loss ratio, the mean over the years after
/// warm-up of the year's catastrophe ratio (`cat_losses` over net earned
/// premium). A year that earned nothing is skipped. NaN with no year to read.
pub fn cat_loss_ratio(years: &[CalibrationYear]) -> f64 {
    mean(after_warm_up(years).filter_map(cat_ratio))
}

/// The solvent population's mean release level (#185), averaged over the years
/// after warm-up: how much capital, as a multiple of what its book needs, the
/// market keeps. NaN with no year to read.
pub fn mean_release_level(years: &[CalibrationYear]) -> f64 {
    mean(after_warm_up(years).map(|y| y.mean_release_level))
}

/// Requirement use (#172): the mean over the years after warm-up of the solvent
/// syndicates' capital requirement on their year-end books over their capital,
/// each summed across them, so each syndicate's ratio counts by its capital. At
/// 1 the requirement binds; the further below, the more capital sits idle. A
/// year with no solvent capital is skipped. NaN with no year to read.
pub fn requirement_use(years: &[CalibrationYear]) -> f64 {
    mean(
        after_warm_up(years)
            .filter(|y| y.solvent_capital > 0.0)
            .map(|y| y.solvent_requirement / y.solvent_capital),
    )
}

/// How capital over requirement splits (#172), each factor the geometric mean
/// over the years after warm-up of the solvent syndicates' sums. Per year,
/// capital / requirement is exactly the product of the three, so the logs of
/// the factors split the log of the whole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RequirementGap {
    /// Capital over the capital the syndicates opened with: what retained
    /// results have added since each formed.
    pub growth: f64,
    /// Opening capital over the requirement on the opening book: what the
    /// opening rule's per-risk line term adds above the requirement.
    pub opening_rule: f64,
    /// The requirement on the opening book over the requirement on the book
    /// written: how much thinner the books are than the ones capital was
    /// sized for.
    pub thin_books: f64,
}

impl RequirementGap {
    /// Capital over requirement, the three factors multiplied.
    pub fn whole(&self) -> f64 {
        self.growth * self.opening_rule * self.thin_books
    }

    /// Each factor's share of the gap, in logs: (growth, opening rule, thin
    /// books), summing to 1.
    pub fn shares(&self) -> (f64, f64, f64) {
        let whole = self.whole().ln();
        (
            self.growth.ln() / whole,
            self.opening_rule.ln() / whole,
            self.thin_books.ln() / whole,
        )
    }
}

/// The [`RequirementGap`] over the years after warm-up whose four sums are all
/// positive. NaN factors with no year to read.
pub fn requirement_gap(years: &[CalibrationYear]) -> RequirementGap {
    let read: Vec<&CalibrationYear> = after_warm_up(years)
        .filter(|y| {
            y.solvent_capital > 0.0
                && y.solvent_opening_capital > 0.0
                && y.solvent_opening_requirement > 0.0
                && y.solvent_requirement > 0.0
        })
        .collect();
    let geometric =
        |f: &dyn Fn(&CalibrationYear) -> f64| mean(read.iter().map(|y| f(y).ln())).exp();
    RequirementGap {
        growth: geometric(&|y| y.solvent_capital / y.solvent_opening_capital),
        opening_rule: geometric(&|y| y.solvent_opening_capital / y.solvent_opening_requirement),
        thin_books: geometric(&|y| y.solvent_opening_requirement / y.solvent_requirement),
    }
}

/// Where the solvent syndicates' capital growth came from (#172), from the
/// close of the warm-up's last year to the run's close, the flows summed over
/// the years between. With no insolvency and no reinsurance, `growth` is
/// exactly `entry + retained()`; the gap is what failures and recoveries moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CapitalGrowth {
    /// The change in solvent capital.
    pub growth: f64,
    /// The capital entrants opened with.
    pub entry: f64,
    /// Premium net of expenses less incurred losses (development and booking
    /// in it) less the Central Fund levy.
    pub underwriting: f64,
    /// Investment income on capital and float.
    pub investment: f64,
    /// What was paid out to capital providers from the result.
    pub distributions: f64,
    /// Idle capital released to capital providers.
    pub releases: f64,
}

impl CapitalGrowth {
    /// The result the market kept: underwriting and investment income less
    /// distributions and releases.
    pub fn retained(&self) -> f64 {
        self.underwriting + self.investment - self.distributions - self.releases
    }

    /// Distributions over the result they were paid from (underwriting plus
    /// investment income).
    pub fn payout(&self) -> f64 {
        self.distributions / (self.underwriting + self.investment)
    }
}

/// The [`CapitalGrowth`] after warm-up. NaN growth with no year after it.
pub fn capital_growth(years: &[CalibrationYear]) -> CapitalGrowth {
    let sum = |f: &dyn Fn(&CalibrationYear) -> f64| after_warm_up(years).map(f).sum::<f64>();
    let growth = match (years.len().checked_sub(1), WARM_UP_YEARS.checked_sub(1)) {
        (Some(last), Some(start)) if last > start => {
            years[last].solvent_capital - years[start].solvent_capital
        }
        _ => f64::NAN,
    };
    CapitalGrowth {
        growth,
        entry: sum(&|y| y.entrant_capital),
        underwriting: sum(&|y| y.premium_net_of_expenses - y.incurred_losses - y.central_fund_levy),
        investment: sum(&|y| y.investment_income),
        distributions: sum(&|y| y.distributions),
        releases: sum(&|y| y.releases),
    }
}

/// P5: the mean `renewal_retention`, whether the same syndicate wrote its line
/// again: relationship stickiness, counted per line.
pub fn renewal_retention(years: &[CalibrationYear]) -> f64 {
    mean_after_first_year(years, |y| y.renewal_retention)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demonstration_market;
    use crate::readings::{Reader, Rule, Sign};
    use crate::tests::{CYCLE_SEEDS, CYCLE_YEARS};

    const CALIBRATION_TEST: &str =
        "slow_the_reference_market_reads_against_the_calibration_targets";

    fn range_reader(hypothesis: &str, quantity: &str, per_seed: &[f64]) -> Reader {
        Reader::new(
            hypothesis,
            CALIBRATION_TEST,
            Rule::Range,
            &CYCLE_SEEDS,
            CYCLE_YEARS,
            quantity,
        )
        .per_seed(per_seed)
    }

    /// The per-seed values and the panel interval, as a note carries them.
    fn summary(per_seed: &[f64]) -> String {
        let r = range_reader("_", "_", per_seed).reading("_");
        let values: Vec<String> = per_seed.iter().map(|v| format!("{v:.4}")).collect();
        match r.interval {
            Some((lo, hi)) => format!(
                "mean {:.4}, interval [{lo:.4}, {hi:.4}], per seed [{}]",
                r.value.unwrap_or(f64::NAN),
                values.join(", ")
            ),
            None => format!("per seed [{}]", values.join(", ")),
        }
    }

    /// Why capital sits so far above the requirement (#172), as C11's note
    /// carries it: how much of its capital the books require, how capital over
    /// requirement splits between growth since formation, the opening rule and
    /// thin books, and where the growth after warm-up came from.
    fn accumulation_note(panel: &[Vec<CalibrationYear>]) -> String {
        let per_seed = |f: &dyn Fn(&[CalibrationYear]) -> f64| -> Vec<f64> {
            panel.iter().map(|ys| f(ys)).collect()
        };
        let gap = |f: &dyn Fn(RequirementGap) -> f64| per_seed(&|ys| f(requirement_gap(ys)));
        let growth = |f: &dyn Fn(CapitalGrowth) -> f64| per_seed(&|ys| f(capital_growth(ys)));
        format!(
            "Why capital sits above the requirement (#172), over the years after warm-up. Requirement use, the solvent syndicates' requirement on their year-end books (1.35 × buffer × 1-in-200) over their capital, each summed: {}. Capital over requirement, as the geometric mean of the yearly ratio: {}; it is exactly growth since formation (capital over opening capital) {} × the opening rule (opening capital over the requirement on the opening book) {} × thin books (that requirement over the requirement on the book written) {}. Their shares of the gap in logs: growth {}; opening rule {}; thin books {}. Capital growth from the warm-up's close to the run's: entry's share {}; the retained result's share {} (underwriting less the levy {} and investment income {}, of growth; distributions paid {} of the result they were paid from, and releases {} of it). The release (#185) returns what sits above a syndicate's release level × what its book needs; the solvent population's mean release level after warm-up: {}.",
            summary(&per_seed(&requirement_use)),
            summary(&gap(&|g| g.whole())),
            summary(&gap(&|g| g.growth)),
            summary(&gap(&|g| g.opening_rule)),
            summary(&gap(&|g| g.thin_books)),
            summary(&gap(&|g| g.shares().0)),
            summary(&gap(&|g| g.shares().1)),
            summary(&gap(&|g| g.shares().2)),
            summary(&growth(&|g| g.entry / g.growth)),
            summary(&growth(&|g| g.retained() / g.growth)),
            summary(&growth(&|g| g.underwriting / g.growth)),
            summary(&growth(&|g| g.investment / g.growth)),
            summary(&growth(&|g| g.payout())),
            summary(&growth(&|g| g.releases / (g.underwriting + g.investment))),
            summary(&per_seed(&mean_release_level)),
        )
    }

    /// The end state's major-cat split, as a note states it.
    const MAJOR_CAT: &str = "a major-cat year is one whose cat_losses over net earned premium is above its mean over the ten years before, a benign year one at or below it; the first ten years are warm-up and neither";

    /// Reads C1–C12 and P5 (`docs/system-design/end-state.md`). C5–C7 read
    /// against Lloyd's property class; C8 reads band_renewal, P5
    /// renewal_retention; C10 reads under rule D, the rest under R.
    #[test]
    fn slow_the_reference_market_reads_against_the_calibration_targets() {
        // The reference market over the cycle panel: one statistic per seed for
        // each calibration hypothesis, from the `cycle` emission's columns, read
        // under rule R against §6's *Validation-target metrics*
        // (`docs/lloyds/README.md`). It reports: a reading outside its range is
        // stored as refuted and the test stays green.
        let panel: Vec<Vec<CalibrationYear>> = CYCLE_SEEDS
            .iter()
            .map(|&seed| {
                demonstration_market(seed)
                    .run(CYCLE_YEARS)
                    .iter()
                    .map(CalibrationYear::from)
                    .collect()
            })
            .collect();
        let per_seed = |f: &dyn Fn(&[CalibrationYear]) -> f64| -> Vec<f64> {
            panel.iter().map(|ys| f(ys)).collect()
        };

        // C1: annual expected cat loss / TIV, 0.1–1.0%: an order-of-magnitude
        // line set permissively around §6's 0.16–0.69% (Florida commercial
        // property, FDEM 2009) and 0.27–0.57% (coastal Texas, TWIA).
        let mut c1 = range_reader(
            "C1",
            "mean over years of cat_losses / tiv (TIV the whole insured cohort; the loss owed in the year it occurred, gross of reinsurance), per seed",
            &per_seed(&cat_loss_to_tiv),
        )
        .note("Thin line: an order-of-magnitude allowance, not a figure a source gives, set around §6's 0.16–0.69% (Florida commercial property, FDEM 2009) and 0.27–0.57% (coastal Texas, TWIA, four vendor models); two US states, model outputs, no Lloyd's figure. It catches an error in the hazard's order of magnitude.");
        c1.against(
            "0.1–1.0%, an order-of-magnitude allowance around §6's 0.16–0.69% (Florida, FDEM 2009) and 0.27–0.57% (Texas, TWIA)",
            Some(0.001),
            Some(0.01),
        );
        c1.record();

        // C2: the year's cat loss, std/mean over every year, 0.63–1.26: Lloyd's
        // reports its major claims for every year, so every year counts. The
        // note carries the same statistic over the major-cat years alone.
        let major_cat_years = per_seed(&|ys| cat_loss_cv(ys, Years::MajorCat));
        let mut c2 = range_reader(
            "C2",
            "sample std / mean of cat_losses over every year, per seed",
            &per_seed(&|ys| cat_loss_cv(ys, Years::All)),
        )
        .note(&format!(
            "Every year counts, as Lloyd's major claims are reported for every year. Over the major-cat years ({MAJOR_CAT}) alone: {}.",
            summary(&major_cat_years)
        ));
        c2.against("§6's 0.63–1.26", Some(0.63), Some(1.26));
        c2.record();

        // C3: premium / TIV (effective ROL), 2–6% for direct property
        // (unsourced in §6).
        let mut c3 = range_reader(
            "C3",
            "mean over years of written_premium / tiv (what the insureds paid, before expenses, over the whole cohort's TIV), per seed",
            &per_seed(&premium_to_tiv),
        );
        c3.against(
            "§6's 2–6% (direct property, unsourced)",
            Some(0.02),
            Some(0.06),
        );
        c3.record();

        // C4: attritional loss ratio over every year, 13.9–44.5% of gross earned
        // premium: bounds, gross of reinsurance (the reference market's basis),
        // on Lloyd's Property D&F attrition ratio, 2016–2025, which states no
        // basis and excludes catastrophe losses in every year (§6).
        // The note carries the benign years alone.
        let benign_years = per_seed(&|ys| attritional_loss_ratio(ys, Years::Benign));
        let mut c4 = range_reader(
            "C4",
            "mean of attritional_loss_ratio (attritional loss owed in the year over net earned premium, which with no outward reinsurance is gross earned premium) over every year, per seed",
            &per_seed(&|ys| attritional_loss_ratio(ys, Years::All)),
        )
        .note(&format!(
            "Base: net earned premium, the combined ratio's (premium_net_of_expenses with the expenses added back); the reference market cedes nothing, so it is gross earned premium, the basis of §6's gross bounds. Over the benign years ({MAJOR_CAT}) alone: {}.",
            summary(&benign_years)
        ));
        c4.against(
            "§6's 13.9–44.5% of gross earned premium (bounds, gross of reinsurance, on Lloyd's Property D&F attrition ratio, 2016–2025)",
            Some(0.139),
            Some(0.445),
        );
        c4.record();

        // C5–C7: combined ratio gross of reinsurance, the reference market's
        // basis, of Lloyd's direct property class ("Fire and other damage to
        // property", the Aggregate Accounts' segmental note, 2005–2025):
        // long-run 78.9–92.1% (ten-year means), benign 63.6–87.9%, cat
        // 79.8–137.1%. Read on §6's definition, the emission's combined_ratio.
        // C6 and C7 split the years as §6 splits Lloyd's.
        let kinds = |kind: YearKind| -> Vec<String> {
            panel
                .iter()
                .map(|ys| {
                    major_cat_split(ys)
                        .iter()
                        .filter(|k| **k == kind)
                        .count()
                        .to_string()
                })
                .collect()
        };
        let split_note = format!(
            "The split: {MAJOR_CAT}. Major-cat years per seed [{}]; benign years per seed [{}].",
            kinds(YearKind::MajorCat).join(", "),
            kinds(YearKind::Benign).join(", ")
        );
        let cr_base = format!(
            "Base: the emission's combined_ratio on §6's definition, loss ratio + expense ratio over net earned premium (gross written premium plus reinstatements, less outward reinsurance ceded). The loss ratio is calendar-year incurred loss net of reinsurance, with development on earlier years and IBNR estimates in it; the expense ratio is the model's single expense ratio on what the insureds paid ({:.0}% of NEP in a year with no reinstatement or cession).",
            100.0 * crate::REFERENCE_EXPENSE_RATIO
        );
        for (id, which, years, figure, low, high) in [
            (
                "C5",
                Years::All,
                "every year",
                "§6's 78.9–92.1% (Lloyd's property class, gross of reinsurance, ten-year means)",
                0.789,
                0.921,
            ),
            (
                "C6",
                Years::Benign,
                "the benign years",
                "§6's 63.6–87.9% (Lloyd's property class, gross of reinsurance)",
                0.636,
                0.879,
            ),
            (
                "C7",
                Years::MajorCat,
                "the major-cat years",
                "§6's 79.8–137.1% (Lloyd's property class, gross of reinsurance)",
                0.798,
                1.371,
            ),
        ] {
            let mut r = range_reader(
                id,
                &format!("mean of combined_ratio (loss ratio + expense ratio over net earned premium, §6's definition) over {years}, per seed"),
                &per_seed(&|ys| combined_ratio(ys, which)),
            )
            .note(&match which {
                Years::All => cr_base.to_string(),
                _ => format!("{cr_base} {split_note}"),
            });
            r.against(figure, Some(low), Some(high));
            r.record();
        }

        // C9: insolvencies per syndicate-year, 0.2–1%: the exact 95% Poisson
        // interval on the 7 corporate members Lloyd's first supported from the
        // Central Fund over about 1,500 syndicate-years, 2006–2023 (§6
        // *Insolvent corporate members by year first named*). A model syndicate
        // stands for a syndicate and its dedicated member. The note
        // carries the same frequency over the major-cat and benign years.
        let mut c9 = range_reader(
            "C9",
            "insolvencies over syndicate-years at risk (solvent_count + insolvencies, the syndicates that opened the year solvent), summed over every year, per seed",
            &per_seed(&|ys| insolvency_frequency(ys, Years::All)),
        )
        .note(&format!(
            "Over the major-cat years alone: {}. Over the benign years alone: {}. {split_note}",
            summary(&per_seed(&|ys| insolvency_frequency(ys, Years::MajorCat))),
            summary(&per_seed(&|ys| insolvency_frequency(ys, Years::Benign)))
        ));
        c9.against(
            "§6's 0.2–1% per syndicate-year (Central Fund support to members first named, 2006–2023)",
            Some(0.002),
            Some(0.01),
        );
        c9.record();

        // C10: premium grows more after a catastrophe than after a benign year,
        // rule D, positive. Per seed, the mean proportional change in
        // written_premium (the model's gross written premium) from a major-cat
        // year to the next, less the same from a benign year. At Lloyd's, about
        // 10.4% against 3.9% (§6 *By major-cat year*, derived). Relative, so a
        // trend that rises after every year reads zero.
        let relative = per_seed(&relative_premium_change);
        let quantity = "mean over major-cat years t (with a year t+1 in the run) of written_premium(t+1) / written_premium(t) - 1, less the same over benign years, per seed";
        let mut c10 = Reader::new(
            "C10",
            CALIBRATION_TEST,
            Rule::Directional,
            &CYCLE_SEEDS,
            CYCLE_YEARS,
            quantity,
        )
        .per_seed(&relative)
        .note(&format!(
            "Thin line: Lloyd's 10.4% after its ten major-cat years against 3.9% after its ten benign years (§6 By major-cat year, derived from its gross written premium, 2005–2025) is ten years against ten, nominal and unadjusted for exchange rates, whole-market not property class, and price times volume. Capacity measure: written_premium (what the insureds paid for the cover bound, before expenses), the model's counterpart of §6's gross written premium. Each side alone: after the major-cat years {}; after the benign years {}. {split_note}",
            summary(&per_seed(&|ys| capacity_change(ys, Years::MajorCat))),
            summary(&per_seed(&|ys| capacity_change(ys, Years::Benign)))
        ));
        c10.direction(
            "change after major-cat years less change after benign years",
            &relative,
            Sign::Positive,
        );
        c10.record();

        // C11: capital over the premium-risk requirement, 175–470%. Per seed, the
        // mean over the years after warm-up of the solvent syndicates' capital
        // over their 1-in-200 net underwriting loss (before the 1.35 and the
        // buffer), each summed across them.
        let mut c11 = range_reader(
            "C11",
            "mean over the years after warm-up of solvent_capital / solvent_tail_loss (the solvent syndicates' year-end capital over their own believed one-year 1-in-200 net underwriting loss: catastrophe and attritional losses together, net of the treaty, less the net premium their books carry; before Lloyd's 1.35 and the buffer; each summed across them), per seed",
            &per_seed(&solvency_ratio),
        )
        .note(&format!(
            "The line is Lloyd's members' holding put on the model's basis: members hold about 97–108% of an ECA of 1.35 × their ultimate SCR (a proxy, §6 Capital held against the requirement), and per syndicate premium risk is about 47% of the ultimate SCR, 31–74% from the 10th to the 90th percentile (§2 What the SCR covers), so capital over the premium-risk part runs from 1.35 × 0.97 ÷ 0.74 ≈ 175% to 1.35 × 1.08 ÷ 0.31 ≈ 470%. The model's requirement carries premium risk only, so the market-wide solvency ratio (144–207%, over every risk) is not compared directly. {}",
            accumulation_note(&panel)
        ));
        c11.against(
            "175–470%: Lloyd's members' holding against their ECA (§6), over premium risk's share of the SCR (§2)",
            Some(1.75),
            Some(4.7),
        );
        c11.record();

        // C12: the long-run catastrophe loss ratio, 21.7–38% of gross earned
        // premium (§6, Lloyd's Property D&F). Per seed, the mean over the years
        // after warm-up of cat_losses over net earned premium.
        let mut c12 = range_reader(
            "C12",
            "mean over the years after warm-up of cat_losses / net_earned_premium (the catastrophe ratio the major-cat split reads; with no outward reinsurance NEP is gross earned premium), per seed",
            &per_seed(&cat_loss_ratio),
        )
        .note("Thin line: one Lloyd's slide, one decade (Property D&F's expected cat ratio 21.7%, realised mean 24.6% over 2016–2025, values read off the chart), no basis stated, so bounded gross as C4 is; the 38% ceiling is looser still (§6 Validation-target metrics). The mean is over years, as §6's realised 24.6% is.");
        c12.against(
            "§6's 21.7–38% of gross earned premium (Lloyd's Property D&F, 2016–2025)",
            Some(0.217),
            Some(0.38),
        );
        c12.record();

        // C8: renewal retention, 82–89%: two US commercial insurers' own
        // retention of whole accounts, 2023–2025 (§6), read on band_renewal.
        let retention = per_seed(&renewal_retention);
        let mut c8 = range_reader(
            "C8",
            "mean band_renewal over years 1.. (of last year's lines, the share whose band is bound again by any syndicate: whole-account retention), per seed",
            &per_seed(&band_renewal),
        )
        .note(&format!(
            "§6's figure counts whole accounts retained, so C8 reads whether a band renews at all; line-level retention (P5's quantity) is {}.",
            summary(&retention)
        ));
        c8.against(
            "§6's 82–89% (US commercial insurers, Travelers and CNA; whole accounts)",
            Some(0.82),
            Some(0.89),
        );
        c8.record();
        // P5: line-level retention, the same syndicate writing its line again.
        // No source gives it for Lloyd's, so its line is unsourced: §6's
        // whole-account range, carried until a Lloyd's measure turns up.
        let mut p5 = range_reader(
            "P5",
            "mean renewal_retention over years 1.. (of last year's lines, the share the same syndicate writes again on the same band), per seed",
            &retention,
        )
        .note("Unsourced line: no source gives line-level retention for Lloyd's; §6's 82–89% counts whole accounts (C8's quantity), carried as P5's line until a Lloyd's measure turns up.");
        p5.against(
            "82–89%, unsourced for line-level retention (§6's whole-account range)",
            Some(0.82),
            Some(0.89),
        );
        p5.record();
    }

    fn year(year: usize) -> CalibrationYear {
        CalibrationYear {
            year,
            tiv: 100.0,
            written_premium: 0.0,
            net_earned_premium: 100.0,
            cat_losses: 0.0,
            attritional_loss_ratio: 0.0,
            combined_ratio: 0.0,
            renewal_retention: 0.0,
            band_renewal: 0.0,
            insolvencies: 0,
            solvent_count: 10,
            solvent_capital: 0.0,
            solvent_tail_loss: 0.0,
            solvent_requirement: 0.0,
            solvent_opening_capital: 0.0,
            solvent_opening_requirement: 0.0,
            entrant_capital: 0.0,
            premium_net_of_expenses: 0.0,
            incurred_losses: 0.0,
            central_fund_levy: 0.0,
            investment_income: 0.0,
            distributions: 0.0,
            releases: 0.0,
            mean_release_level: 0.0,
        }
    }

    /// A run whose year `i` has a catastrophe loss of `cat_ratios[i]` of its
    /// net earned premium (100).
    fn run(cat_ratios: &[f64]) -> Vec<CalibrationYear> {
        cat_ratios
            .iter()
            .enumerate()
            .map(|(i, r)| CalibrationYear {
                cat_losses: r * 100.0,
                ..year(i)
            })
            .collect()
    }

    /// Ten warm-up years at a cat ratio of 0.1, then four read years: year 10
    /// (0.2) above its trailing mean 0.1, year 11 (0.0) below, year 12 (0.3)
    /// above its trailing mean of years 2–11, 0.1, and year 13 (0.0) below.
    fn split_run() -> Vec<CalibrationYear> {
        let mut ratios = vec![0.1; WARM_UP_YEARS];
        ratios.extend([0.2, 0.0, 0.3, 0.0]);
        run(&ratios)
    }

    #[test]
    fn a_major_cat_year_has_a_cat_ratio_above_its_trailing_ten_year_mean_after_a_ten_year_warm_up()
    {
        // Year 10 (0.25) is exactly at years 0–9's mean, 0.25: not above it,
        // so benign, as §6 counts a Lloyd's year at its average. Year 11 (0.5)
        // is above years 1–10's mean, 0.25. Year 12 (0.27) is above the
        // warm-up's mean but below years 2–11's, 0.275: the window trails.
        let mut ratios = vec![0.25; WARM_UP_YEARS];
        ratios.extend([0.25, 0.5, 0.27]);
        let ys = run(&ratios);
        let split = major_cat_split(&ys);
        assert_eq!(split.len(), ys.len());
        assert!(
            split[..WARM_UP_YEARS]
                .iter()
                .all(|k| *k == YearKind::WarmUp)
        );
        assert_eq!(
            split[WARM_UP_YEARS..],
            [YearKind::Benign, YearKind::MajorCat, YearKind::Benign]
        );
        // A run no longer than its warm-up has no year to split.
        assert!(
            major_cat_split(&ys[..WARM_UP_YEARS])
                .iter()
                .all(|k| *k == YearKind::WarmUp)
        );
    }

    #[test]
    fn a_year_that_earned_nothing_has_no_cat_ratio_and_is_neither_kind() {
        // With no net earned premium the ratio is undefined: the year is not
        // read, and it drops out of the later years' trailing means.
        let mut ratios = vec![0.1; WARM_UP_YEARS];
        ratios.extend([0.2, 0.15]);
        let mut ys = run(&ratios);
        ys[WARM_UP_YEARS].net_earned_premium = 0.0;
        let split = major_cat_split(&ys);
        assert_eq!(split[WARM_UP_YEARS], YearKind::Unread);
        // Year 11's trailing mean is years 1–9 alone (0.1), so 0.15 is above it.
        assert_eq!(split[WARM_UP_YEARS + 1], YearKind::MajorCat);
    }

    #[test]
    fn c1_is_the_mean_over_years_of_cat_loss_per_unit_of_tiv() {
        let mut ys = [year(0), year(1), year(2), year(3)];
        ys[1].cat_losses = 4.0;
        ys[3].cat_losses = 2.0;
        ys[3].tiv = 200.0;
        // (0 + 0.04 + 0 + 0.01) / 4
        assert!((cat_loss_to_tiv(&ys) - 0.0125).abs() < 1e-12);
    }

    #[test]
    fn c2_is_the_spread_of_the_years_cat_loss_over_its_mean_on_either_base() {
        let ys = split_run();
        // Major-cat years only: [20, 30], mean 25, sample sd sqrt(50).
        let major = cat_loss_cv(&ys, Years::MajorCat);
        assert!((major - 50f64.sqrt() / 25.0).abs() < 1e-12, "{major}");
        // Every year: [0, 1, 0, 3], mean 1, sample sd sqrt(2).
        let mut every = [year(0), year(1), year(2), year(3)];
        every[1].cat_losses = 1.0;
        every[3].cat_losses = 3.0;
        let all = cat_loss_cv(&every, Years::All);
        assert!((all - 2f64.sqrt()).abs() < 1e-12, "{all}");
        // Fewer than two years, or no loss at all, has no spread to read.
        assert!(cat_loss_cv(&ys[..WARM_UP_YEARS + 2], Years::MajorCat).is_nan());
        assert!(cat_loss_cv(&[year(0), year(1)], Years::All).is_nan());
    }

    #[test]
    fn c3_is_the_mean_over_years_of_written_premium_per_unit_of_tiv() {
        let mut ys = [year(0), year(1)];
        ys[0].written_premium = 3.0;
        ys[1].written_premium = 5.0;
        assert!((premium_to_tiv(&ys) - 0.04).abs() < 1e-12);
    }

    #[test]
    fn c4_is_the_mean_attritional_loss_ratio_over_the_years_it_is_read_in() {
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.attritional_loss_ratio = 0.5;
        }
        ys[11].attritional_loss_ratio = 0.2;
        ys[13].attritional_loss_ratio = 0.3;
        assert!((attritional_loss_ratio(&ys, Years::Benign) - 0.25).abs() < 1e-12);
        assert!((attritional_loss_ratio(&ys, Years::All) - 6.5 / 14.0).abs() < 1e-12);
    }

    #[test]
    fn c5_to_c7_are_the_mean_combined_ratio_over_every_benign_or_major_cat_year() {
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.combined_ratio = 0.9;
        }
        ys[10].combined_ratio = 1.5;
        ys[11].combined_ratio = 0.4;
        ys[12].combined_ratio = 1.1;
        ys[13].combined_ratio = 0.6;
        // Every year counts the warm-up: (9.0 + 1.5 + 0.4 + 1.1 + 0.6) / 14.
        assert!((combined_ratio(&ys, Years::All) - 0.9).abs() < 1e-12);
        assert!((combined_ratio(&ys, Years::Benign) - 0.5).abs() < 1e-12);
        assert!((combined_ratio(&ys, Years::MajorCat) - 1.3).abs() < 1e-12);
        // No year of the kind has no ratio to read: the warm-up is neither.
        assert!(combined_ratio(&ys[..WARM_UP_YEARS], Years::MajorCat).is_nan());
        assert!(combined_ratio(&ys[..WARM_UP_YEARS], Years::Benign).is_nan());
    }

    #[test]
    fn the_combined_ratio_read_gives_the_mean_over_the_major_cat_and_the_benign_years() {
        // The same run as C5–C7: major-cat years 10 and 12 (1.5, 1.1), benign
        // years 11 and 13 (0.4, 0.6). The read says what P1.2 asks.
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.combined_ratio = 0.9;
        }
        ys[10].combined_ratio = 1.5;
        ys[11].combined_ratio = 0.4;
        ys[12].combined_ratio = 1.1;
        ys[13].combined_ratio = 0.6;
        assert_eq!(
            combined_ratio_read(&ys),
            "mean combined ratio 1.30 over 2 major-cat years, 0.50 over 2 benign years"
        );
    }

    #[test]
    fn c8_is_the_mean_band_renewal_skipping_the_first_year_which_has_nothing_to_renew() {
        // Whether an insured's band was bound again at all, by anyone: the
        // whole-account retention §6's figure counts. Line-level retention
        // doesn't enter it.
        let mut ys = [year(0), year(1), year(2)];
        ys[1].band_renewal = 0.8;
        ys[2].band_renewal = 0.9;
        ys[1].renewal_retention = 0.1;
        assert!((band_renewal(&ys) - 0.85).abs() < 1e-12);
    }

    #[test]
    fn p5_is_the_mean_renewal_retention_skipping_the_first_year_which_has_nothing_to_renew() {
        let mut ys = [year(0), year(1), year(2)];
        ys[1].renewal_retention = 0.5;
        ys[2].renewal_retention = 0.7;
        ys[1].band_renewal = 1.0;
        assert!((renewal_retention(&ys) - 0.6).abs() < 1e-12);
    }

    #[test]
    fn c9_is_insolvencies_over_the_syndicate_years_at_risk() {
        // A syndicate is at risk in a year it opened solvent: the solvent
        // count at the close plus those that failed in it.
        let mut ys = split_run();
        ys[3].insolvencies = 1;
        ys[3].solvent_count = 9;
        ys[10].insolvencies = 2;
        ys[10].solvent_count = 8;
        // 3 failures against 14 years of 10 syndicates at risk.
        assert!((insolvency_frequency(&ys, Years::All) - 3.0 / 140.0).abs() < 1e-12);
        // The major-cat years 10 and 12: 2 against 20; the benign 11 and 13:
        // none against 20.
        assert!((insolvency_frequency(&ys, Years::MajorCat) - 0.1).abs() < 1e-12);
        assert_eq!(insolvency_frequency(&ys, Years::Benign), 0.0);
        // No syndicate at risk has no frequency to read.
        let mut empty = [year(0)];
        empty[0].solvent_count = 0;
        assert!(insolvency_frequency(&empty, Years::All).is_nan());
    }

    #[test]
    fn c10_is_the_mean_proportional_change_in_written_premium_from_a_year_to_the_next() {
        // The major-cat years 10 and 12, the benign 11 and 13.
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.written_premium = 100.0;
        }
        ys[11].written_premium = 120.0; // year 10 -> 11: +20%
        ys[12].written_premium = 60.0; // year 11 -> 12: -50%
        ys[13].written_premium = 30.0; // year 12 -> 13: -50%
        // After the major-cat years: (0.2 + -0.5) / 2.
        assert!((capacity_change(&ys, Years::MajorCat) - -0.15).abs() < 1e-12);
        // After the benign years: year 11 -> 12 alone; year 13 is the run's
        // last and has no next year to change into.
        assert!((capacity_change(&ys, Years::Benign) - -0.5).abs() < 1e-12);
        // A year that wrote nothing has no proportional change to read.
        ys[10].written_premium = 0.0;
        assert!((capacity_change(&ys, Years::MajorCat) - -0.5).abs() < 1e-12);
        // No year of the kind with a next year has nothing to read.
        assert!(capacity_change(&ys[..WARM_UP_YEARS], Years::MajorCat).is_nan());
    }

    #[test]
    fn c10_is_the_change_after_the_major_cat_years_less_the_change_after_the_benign_years() {
        // The same series as above: -0.15 after the major-cat years, -0.5 after
        // the benign, so premium grew 0.35 more after a catastrophe.
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.written_premium = 100.0;
        }
        ys[11].written_premium = 120.0;
        ys[12].written_premium = 60.0;
        ys[13].written_premium = 30.0;
        assert!((relative_premium_change(&ys) - 0.35).abs() < 1e-12);
        // A market whose premium rose 5% every year, whatever the year's
        // catastrophes, grew no more after one: the trend reads zero.
        let mut trending = split_run();
        for (i, y) in trending.iter_mut().enumerate() {
            y.written_premium = 100.0 * 1.05f64.powi(i as i32);
        }
        assert!(relative_premium_change(&trending).abs() < 1e-12);
        // With no benign year to set against, there is nothing to read.
        assert!(relative_premium_change(&ys[..WARM_UP_YEARS + 1]).is_nan());
    }

    #[test]
    fn c11_is_the_mean_after_warm_up_of_the_solvent_capital_over_its_one_in_two_hundred_net_loss() {
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.solvent_capital = 1_000.0;
            y.solvent_tail_loss = 1_000.0; // warm-up years read 100%: not counted
        }
        ys[10].solvent_capital = 300.0;
        ys[10].solvent_tail_loss = 200.0; // 150%
        ys[11].solvent_capital = 500.0;
        ys[11].solvent_tail_loss = 200.0; // 250%
        ys[12].solvent_tail_loss = 0.0; // nothing at risk: no ratio to read
        ys[13].solvent_capital = 400.0;
        ys[13].solvent_tail_loss = 200.0; // 200%
        assert!((solvency_ratio(&ys) - 2.0).abs() < 1e-12);
        // A run no longer than its warm-up has no year to read.
        assert!(solvency_ratio(&ys[..WARM_UP_YEARS]).is_nan());
    }

    #[test]
    fn requirement_use_is_the_mean_after_warm_up_of_the_books_requirement_over_capital() {
        // Summed over the solvent syndicates, so each one's ratio counts by
        // its capital, as C11 sums.
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.solvent_capital = 1_000.0;
            y.solvent_requirement = 1_000.0; // warm-up years: not counted
        }
        ys[10].solvent_requirement = 100.0;
        ys[11].solvent_requirement = 300.0;
        ys[12].solvent_capital = 0.0; // no solvent capital: no ratio to read
        ys[13].solvent_requirement = 200.0;
        assert!((requirement_use(&ys) - 0.2).abs() < 1e-12);
        assert!(requirement_use(&ys[..WARM_UP_YEARS]).is_nan());
    }

    #[test]
    fn capital_over_requirement_splits_into_growth_the_opening_rule_and_thin_books() {
        // Per year, capital / requirement is exactly (capital / opening capital)
        // × (opening capital / opening-book requirement) × (opening-book
        // requirement / book requirement). Each factor is read as its
        // geometric mean over the years after warm-up, so the three multiply
        // to the geometric mean of the whole ratio and their logs split it.
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.solvent_capital = 200.0;
            y.solvent_opening_capital = 200.0;
            y.solvent_opening_requirement = 100.0;
            y.solvent_requirement = 100.0;
        }
        ys[0].solvent_capital = 1e6; // warm-up: not counted
        for t in [10, 12] {
            ys[t].solvent_capital = 800.0;
            ys[t].solvent_requirement = 50.0;
        }
        ys[13].solvent_requirement = 0.0; // no book: no ratio to read
        let split = requirement_gap(&ys);
        // Years 10 and 12: growth 4, rule 2, thin books 2; year 11: 1, 2, 1.
        let gm = |a: f64, b: f64, c: f64| (a * b * c).cbrt();
        assert!((split.growth - gm(4.0, 1.0, 4.0)).abs() < 1e-12);
        assert!((split.opening_rule - 2.0).abs() < 1e-12);
        assert!((split.thin_books - gm(2.0, 1.0, 2.0)).abs() < 1e-12);
        assert!((split.whole() - gm(16.0, 2.0, 16.0)).abs() < 1e-9);
        let shares = split.growth.ln() + split.opening_rule.ln() + split.thin_books.ln();
        assert!((shares - split.whole().ln()).abs() < 1e-12);
        assert!(requirement_gap(&ys[..WARM_UP_YEARS]).growth.is_nan());
    }

    #[test]
    fn capital_growth_after_warm_up_splits_into_entry_and_the_retained_result() {
        // Growth runs from the close of the warm-up's last year to the run's
        // close; the flows are summed over the years after warm-up.
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.solvent_capital = 1_000.0;
            y.entrant_capital = 999.0; // warm-up years: not counted
        }
        for y in ys.iter_mut().skip(WARM_UP_YEARS) {
            y.entrant_capital = 0.0;
            y.premium_net_of_expenses = 50.0;
            y.incurred_losses = 30.0;
            y.central_fund_levy = 1.0;
            y.investment_income = 40.0;
            y.distributions = 25.0;
            y.releases = 5.0;
        }
        ys[11].entrant_capital = 100.0;
        ys[13].solvent_capital = 1_000.0 + 100.0 + 4.0 * (50.0 - 30.0 - 1.0 + 40.0 - 25.0 - 5.0);
        let g = capital_growth(&ys);
        assert!((g.growth - 216.0).abs() < 1e-9);
        assert!((g.entry - 100.0).abs() < 1e-12);
        assert!((g.underwriting - 76.0).abs() < 1e-12);
        assert!((g.investment - 160.0).abs() < 1e-12);
        assert!((g.distributions - 100.0).abs() < 1e-12);
        // Releases leave apart from distributions, and the result kept is net
        // of both.
        assert!((g.releases - 20.0).abs() < 1e-12);
        assert!((g.retained() - 116.0).abs() < 1e-12);
        // Distributions as a share of the result they were paid from.
        assert!((g.payout() - 100.0 / 236.0).abs() < 1e-12);
        assert!(capital_growth(&ys[..WARM_UP_YEARS]).growth.is_nan());
    }

    #[test]
    fn the_mean_release_level_is_read_over_the_years_after_warm_up() {
        let mut ys = split_run();
        for y in ys.iter_mut() {
            y.mean_release_level = 9.0; // warm-up years: not counted
        }
        for (i, y) in ys.iter_mut().skip(WARM_UP_YEARS).enumerate() {
            y.mean_release_level = 1.0 + 0.1 * i as f64;
        }
        assert!((mean_release_level(&ys) - 1.15).abs() < 1e-12);
        assert!(mean_release_level(&ys[..WARM_UP_YEARS]).is_nan());
    }

    #[test]
    fn c12_is_the_mean_after_warm_up_of_the_catastrophe_loss_over_net_earned_premium() {
        // The split run's read years carry cat ratios 0.2, 0.0, 0.3 and 0.0;
        // the warm-up's 0.1 doesn't count.
        let mut ys = split_run();
        assert!((cat_loss_ratio(&ys) - 0.125).abs() < 1e-12);
        // A year that earned nothing has no ratio and drops out.
        ys[11].net_earned_premium = 0.0;
        assert!((cat_loss_ratio(&ys) - 0.5 / 3.0).abs() < 1e-12);
        assert!(cat_loss_ratio(&ys[..WARM_UP_YEARS]).is_nan());
    }
}
