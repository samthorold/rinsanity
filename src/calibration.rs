//! The calibration statistics: what C1–C4 and C8 (`docs/system-design/end-state.md`,
//! *The reference market is calibrated*) read off one run's `cycle` emission.
//! Each function is one statistic per seed, computed from that seed's years
//! alone; the slow test reads them over the panel under rule R.

use crate::YearReport;

/// The columns of one year's emission the calibration hypotheses read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationYear {
    pub year: usize,
    pub cat_events: usize,
    pub tiv: f64,
    pub written_premium: f64,
    pub cat_losses: f64,
    pub attritional_loss_ratio: f64,
    pub renewal_retention: f64,
}

impl From<&YearReport> for CalibrationYear {
    fn from(r: &YearReport) -> Self {
        CalibrationYear {
            year: r.year,
            cat_events: r.cat_events,
            tiv: r.tiv,
            written_premium: r.written_premium,
            cat_losses: r.cat_losses,
            attritional_loss_ratio: r.attritional_loss_ratio,
            renewal_retention: r.renewal_retention,
        }
    }
}

/// Which years a statistic is taken over: every year, the *cat years* (at
/// least one catastrophe event, `cat_events > 0`) or the *benign years* (none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Years {
    All,
    Cat,
    Benign,
}

impl Years {
    fn admits(self, y: &CalibrationYear) -> bool {
        match self {
            Years::All => true,
            Years::Cat => y.cat_events > 0,
            Years::Benign => y.cat_events == 0,
        }
    }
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
    let xs: Vec<f64> = years
        .iter()
        .filter(|y| which.admits(y))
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
        years
            .iter()
            .filter(|y| which.admits(y))
            .map(|y| y.attritional_loss_ratio),
    )
}

/// C8: the mean `renewal_retention`, skipping year 0, which has nothing
/// expiring and reads 0.
pub fn renewal_retention(years: &[CalibrationYear]) -> f64 {
    mean(
        years
            .iter()
            .filter(|y| y.year > 0)
            .map(|y| y.renewal_retention),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demonstration_market;
    use crate::readings::{Reader, Rule};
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

    /// Reads C1, C2, C3, C4 and C8 (`docs/system-design/end-state.md`).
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

        // C1: annual expected cat loss / TIV, 1–2%.
        let mut c1 = range_reader(
            "C1",
            "mean over years of cat_losses / tiv (TIV the whole insured cohort; the loss owed in the year it occurred, gross of reinsurance), per seed",
            &per_seed(&cat_loss_to_tiv),
        );
        c1.against("§6's 1–2%", Some(0.01), Some(0.02));
        c1.record();

        // C2: cat-loss-year std/mean, > 1. The wording leaves the base of years
        // open; the reading is on cat years (`cat_events > 0`), and the note
        // carries the same statistic over every year.
        let all_years = per_seed(&|ys| cat_loss_cv(ys, Years::All));
        let all_outcome = range_reader("_", "_", &all_years)
            .against("> 1", Some(1.0), None)
            .as_str();
        let mut c2 = range_reader(
            "C2",
            "sample std / mean of cat_losses over the cat years (cat_events > 0), per seed",
            &per_seed(&|ys| cat_loss_cv(ys, Years::Cat)),
        )
        .note(&format!(
            "Base of years not declared: read on cat years. Over every year instead: {}; {all_outcome} against > 1.",
            summary(&all_years)
        ));
        c2.against("§6's > 1 (one-sided)", Some(1.0), None);
        c2.record();

        // C3: premium / TIV (effective ROL), 2–6% for direct property.
        let mut c3 = range_reader(
            "C3",
            "mean over years of written_premium / tiv (what the insureds paid, before expenses, over the whole cohort's TIV), per seed",
            &per_seed(&premium_to_tiv),
        );
        c3.against("§6's 2–6% (direct property)", Some(0.02), Some(0.06));
        c3.record();

        // C4: attritional loss ratio, 20–30% (benign) or ~47% (richer base).
        // Which figure is the reference market's is not declared, so the
        // reading is taken against both; the outcome is the one both give, else
        // undecided. ~47% is read as §6's own range for the class, 45–50% of NEP.
        let all_years = per_seed(&|ys| attritional_loss_ratio(ys, Years::All));
        let mut c4 = range_reader(
            "C4",
            "mean of attritional_loss_ratio (attritional loss owed in the year over net earned premium, the emission's base) over the benign years (cat_events == 0), per seed",
            &per_seed(&|ys| attritional_loss_ratio(ys, Years::Benign)),
        )
        .note(&format!(
            "Base: net earned premium (gross_premium), as the emission computes it; not changed here (#65). Read against both of §6's figures, since which is declared is open. Over every year instead: {}.",
            summary(&all_years)
        ));
        c4.against("§6's 20–30% (benign)", Some(0.20), Some(0.30));
        c4.against(
            "§6's ~47% (richer base), read as 45–50% of NEP",
            Some(0.45),
            Some(0.50),
        );
        c4.record();

        // C8: renewal retention, ~90–95%.
        let mut c8 = range_reader(
            "C8",
            "mean renewal_retention over years 1.. (of last year's lines, the share the same syndicate writes again on the same band), per seed",
            &per_seed(&renewal_retention),
        );
        c8.against("§6's ~90–95%", Some(0.90), Some(0.95));
        c8.record();
    }

    fn year(year: usize, cat_events: usize) -> CalibrationYear {
        CalibrationYear {
            year,
            cat_events,
            tiv: 100.0,
            written_premium: 0.0,
            cat_losses: 0.0,
            attritional_loss_ratio: 0.0,
            renewal_retention: 0.0,
        }
    }

    #[test]
    fn c1_is_the_mean_over_years_of_cat_loss_per_unit_of_tiv() {
        let mut ys = [year(0, 0), year(1, 1), year(2, 0), year(3, 2)];
        ys[1].cat_losses = 4.0;
        ys[3].cat_losses = 2.0;
        ys[3].tiv = 200.0;
        // (0 + 0.04 + 0 + 0.01) / 4
        assert!((cat_loss_to_tiv(&ys) - 0.0125).abs() < 1e-12);
    }

    #[test]
    fn c2_is_the_spread_of_the_years_cat_loss_over_its_mean_on_either_base() {
        let mut ys = [year(0, 0), year(1, 1), year(2, 0), year(3, 1)];
        ys[1].cat_losses = 1.0;
        ys[3].cat_losses = 3.0;
        // Cat years only: [1, 3], mean 2, sample sd sqrt(2).
        let cat = cat_loss_cv(&ys, Years::Cat);
        assert!((cat - 2f64.sqrt() / 2.0).abs() < 1e-12, "{cat}");
        // Every year: [0, 1, 0, 3], mean 1, sample sd sqrt(2).
        let all = cat_loss_cv(&ys, Years::All);
        assert!((all - 2f64.sqrt()).abs() < 1e-12, "{all}");
        // Fewer than two years, or no loss at all, has no spread to read.
        assert!(cat_loss_cv(&ys[..2], Years::Cat).is_nan());
        assert!(cat_loss_cv(&[year(0, 0), year(1, 0)], Years::All).is_nan());
    }

    #[test]
    fn c3_is_the_mean_over_years_of_written_premium_per_unit_of_tiv() {
        let mut ys = [year(0, 0), year(1, 0)];
        ys[0].written_premium = 3.0;
        ys[1].written_premium = 5.0;
        assert!((premium_to_tiv(&ys) - 0.04).abs() < 1e-12);
    }

    #[test]
    fn c4_is_the_mean_attritional_loss_ratio_over_the_years_it_is_read_in() {
        let mut ys = [year(0, 0), year(1, 1), year(2, 0)];
        ys[0].attritional_loss_ratio = 0.2;
        ys[1].attritional_loss_ratio = 0.9;
        ys[2].attritional_loss_ratio = 0.3;
        assert!((attritional_loss_ratio(&ys, Years::Benign) - 0.25).abs() < 1e-12);
        assert!((attritional_loss_ratio(&ys, Years::All) - 1.4 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn c8_is_the_mean_renewal_retention_skipping_the_first_year_which_has_nothing_to_renew() {
        let mut ys = [year(0, 0), year(1, 0), year(2, 0)];
        ys[1].renewal_retention = 0.5;
        ys[2].renewal_retention = 0.7;
        assert!((renewal_retention(&ys) - 0.6).abs() < 1e-12);
    }
}
