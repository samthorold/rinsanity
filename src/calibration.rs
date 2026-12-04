//! The calibration statistics: what C1–C8 (`docs/system-design/end-state.md`,
//! *The reference market is calibrated*), and P5 through C8's quantity, read
//! off one run's `cycle` emission.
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
    pub combined_ratio: f64,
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
            combined_ratio: r.combined_ratio,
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

/// C5 (every year), C6 (benign years) and C7 (cat years): the mean of the
/// emission's `combined_ratio` over `which` years, on §6's definition (loss
/// ratio plus expense ratio, over net earned premium).
pub fn combined_ratio(years: &[CalibrationYear], which: Years) -> f64 {
    mean(
        years
            .iter()
            .filter(|y| which.admits(y))
            .map(|y| y.combined_ratio),
    )
}

/// C8 (and P5): the mean `renewal_retention`, skipping year 0, which has nothing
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

    /// Reads C1–C8 and P5 (`docs/system-design/end-state.md`).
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

        // C1: annual expected cat loss / TIV, 0.16–0.69%: Florida commercial
        // property's hurricane loss cost, statewide to the most exposed county
        // (§6, FDEM 2009).
        let mut c1 = range_reader(
            "C1",
            "mean over years of cat_losses / tiv (TIV the whole insured cohort; the loss owed in the year it occurred, gross of reinsurance), per seed",
            &per_seed(&cat_loss_to_tiv),
        );
        c1.against(
            "§6's 0.16–0.69% (Florida commercial property, FDEM 2009)",
            Some(0.0016),
            Some(0.0069),
        );
        c1.record();

        // C2: the year's cat loss, std/mean over every year, 0.63–1.26: Lloyd's
        // reports its major claims for every year, so every year counts. The
        // note carries the same statistic over the cat years alone.
        let cat_years = per_seed(&|ys| cat_loss_cv(ys, Years::Cat));
        let mut c2 = range_reader(
            "C2",
            "sample std / mean of cat_losses over every year, per seed",
            &per_seed(&|ys| cat_loss_cv(ys, Years::All)),
        )
        .note(&format!(
            "Every year counts, as Lloyd's major claims are reported for every year. Over the cat years (cat_events > 0) alone: {}.",
            summary(&cat_years)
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

        // C4: attritional loss ratio over every year, 35.2–58.9% of gross earned
        // premium: bounds on Lloyd's ratio gross of reinsurance, the reference
        // market's basis. Lloyd's ratio excludes major claims in every year.
        // The note carries the benign years alone.
        let benign_years = per_seed(&|ys| attritional_loss_ratio(ys, Years::Benign));
        let mut c4 = range_reader(
            "C4",
            "mean of attritional_loss_ratio (attritional loss owed in the year over net earned premium, which with no outward reinsurance is gross earned premium) over every year, per seed",
            &per_seed(&|ys| attritional_loss_ratio(ys, Years::All)),
        )
        .note(&format!(
            "Base: net earned premium, the combined ratio's (gross_premium with the expenses added back); the reference market cedes nothing, so it is gross earned premium, the basis of §6's gross bounds. Over the benign years (cat_events == 0) alone: {}.",
            summary(&benign_years)
        ));
        c4.against(
            "§6's 35.2–58.9% of gross earned premium (bounds, gross of reinsurance)",
            Some(0.352),
            Some(0.589),
        );
        c4.record();

        // C5–C7: combined ratio gross of reinsurance, the reference market's
        // basis: long-run 82.1–94.8% (ten-year means), benign 73.1–97.9%, cat
        // 85.2–135.3%. Read on §6's definition, the emission's combined_ratio.
        let cr_base = "Base: the emission's combined_ratio on §6's definition, loss ratio + expense ratio over net earned premium (gross written premium plus reinstatements, less outward reinsurance ceded). The loss ratio is calendar-year incurred loss net of reinsurance, with development on earlier years and IBNR estimates in it; the expense ratio is the model's single expense ratio on what the insureds paid (15% of NEP in a year with no reinstatement or cession).";
        for (id, which, years, figure, low, high) in [
            (
                "C5",
                Years::All,
                "every year",
                "§6's 82.1–94.8% (gross of reinsurance)",
                0.821,
                0.948,
            ),
            (
                "C6",
                Years::Benign,
                "the benign years (cat_events == 0)",
                "§6's 73.1–97.9% (gross of reinsurance)",
                0.731,
                0.979,
            ),
            (
                "C7",
                Years::Cat,
                "the cat years (cat_events > 0)",
                "§6's 85.2–135.3% (gross of reinsurance)",
                0.852,
                1.353,
            ),
        ] {
            let mut r = range_reader(
                id,
                &format!("mean of combined_ratio (loss ratio + expense ratio over net earned premium, §6's definition) over {years}, per seed"),
                &per_seed(&|ys| combined_ratio(ys, which)),
            )
            .note(cr_base);
            r.against(figure, Some(low), Some(high));
            r.record();
        }

        // C8: renewal retention, 82–89%: two US commercial insurers' own
        // retention, 2023–2025 (§6). P5 is read under R on the same quantity
        // against the same range.
        let retention = per_seed(&renewal_retention);
        let retention_quantity = "mean renewal_retention over years 1.. (of last year's lines, the share the same syndicate writes again on the same band), per seed";
        let retention_figure = "§6's 82–89% (US commercial insurers, Travelers and CNA)";
        let mut c8 = range_reader("C8", retention_quantity, &retention);
        c8.against(retention_figure, Some(0.82), Some(0.89));
        c8.record();
        let mut p5 = range_reader("P5", retention_quantity, &retention)
            .note("The quantity C8 reads, as the end state declares.");
        p5.against(retention_figure, Some(0.82), Some(0.89));
        p5.record();
    }

    fn year(year: usize, cat_events: usize) -> CalibrationYear {
        CalibrationYear {
            year,
            cat_events,
            tiv: 100.0,
            written_premium: 0.0,
            cat_losses: 0.0,
            attritional_loss_ratio: 0.0,
            combined_ratio: 0.0,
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
    fn c5_to_c7_are_the_mean_combined_ratio_over_every_benign_or_cat_year() {
        let mut ys = [year(0, 0), year(1, 1), year(2, 0), year(3, 2)];
        ys[0].combined_ratio = 0.4;
        ys[1].combined_ratio = 1.5;
        ys[2].combined_ratio = 0.6;
        ys[3].combined_ratio = 1.1;
        assert!((combined_ratio(&ys, Years::All) - 0.9).abs() < 1e-12);
        assert!((combined_ratio(&ys, Years::Benign) - 0.5).abs() < 1e-12);
        assert!((combined_ratio(&ys, Years::Cat) - 1.3).abs() < 1e-12);
        // No year of the kind has no ratio to read.
        assert!(combined_ratio(&ys[..1], Years::Cat).is_nan());
    }

    #[test]
    fn c8_is_the_mean_renewal_retention_skipping_the_first_year_which_has_nothing_to_renew() {
        let mut ys = [year(0, 0), year(1, 0), year(2, 0)];
        ys[1].renewal_retention = 0.5;
        ys[2].renewal_retention = 0.7;
        assert!((renewal_retention(&ys) - 0.6).abs() < 1e-12);
    }
}
