# rinsanity — End state

**Draft.** The owner is still designing this end state: its hypotheses, reading rules and lines are rewritten with the design, and no reading binds them. There is no Due review while it is a draft, and the register derived from the slow lane's stored readings ([*Two test lanes*](README.md#two-test-lanes--the-same-split-in-the-test-suite)) binds nothing. (The terms are the Commons' *End states and hypotheses*; the stage is set only by the owner, and an agent never marks it declared.)

The end state is a tree. Its top is the **Purpose** in the [system design](README.md#purpose): the market's macro behaviours emerge from first-principles agent behaviour, not from hardcoded response functions. Under it hang three kinds of part, and each part's hypotheses hang under the part:

- **[The substrate is physically correct](#the-substrate-is-physically-correct)** (`S`): the diagnostic invariants. It gates every phenomenon: no phenomenon hypothesis is read as a finding on a substrate whose hypotheses don't hold ([*Two tiers of behaviour*](README.md#two-tiers-of-behaviour-diagnostic-invariants-vs-phenomena)).
- **[The reference market is calibrated](#the-reference-market-is-calibrated)** (`C`): one hypothesis per row of the domain's [§6 *Validation-target metrics*](../lloyds/README.md#validation-target-metrics-with-empirical-ranges), and two from §6 *By major-cat year*.
- **[The phenomena](#the-phenomena)** (`P1`–`P14`): one part per row of the [phenomenon coverage map](README.md#phenomenon-coverage-map), each the hypothesis that the model reproduces §5 #k from its mechanism without hardcoding it. Finer hypotheses (`Pk.n`) hang under their phenomenon. P2 and P7 are retired: the sources show neither the crisis (§5 #2) nor a post-catastrophe concentration rise (§5, *Not a phenomenon here*) at Lloyd's.

Ids are stable: a hypothesis keeps its id while its words, rule or test change, and a retired id is not reused. A retired hypothesis keeps its place, marked *Retired* with its reason, and nothing reads it (the register shows it as retired).

## How the rules read

Every rule below is one of four kinds. The panel, horizon and lines are stated beside each hypothesis.

- **Range (R).** Where §5 or §6 gives an empirical range. *Supported* if the panel's interval lies inside the domain's range, *refuted* if it lies wholly outside, *undecided* if it straddles. The rule points at the domain's number and doesn't restate it.
- **Directional (D).** Where the literature gives only a direction. *Supported* if most seeds agree on the sign and the panel mean's interval excludes zero; *refuted* if the interval lies below the panel's sensitivity. No panel's sensitivity is measured yet (#54), so until it is a D rule has no refuted bound and a reading that doesn't support stops *undecided*.
- **Exact (E).** An invariant of the substrate. *Supported* if it holds in every case its test checks, *refuted* by any one counterexample.
- **Test line (T).** Where a hypothesis has a test, the test's current assertions are its supported line. Where the hypothesis is directional and its test asserts less than D's supported clause (the panel mean's sign alone, or one seed), D's clause is the line and the test's assertions are a necessary condition: failing them refutes nothing by itself, but blocks *supported*.

**The instrument's error.** The seed is the independent unit: observations within one run (years of a trajectory, quotes in a year) are correlated and are never counted as independent. A panel's interval is its mean over seeds ± 2 standard errors of that mean. A hypothesis read on one seed has no interval, only its test line.

Thresholds taken from a test's assertions are the test's own: none states its derivation yet, so each is **provisional**. "Refuted: not yet declared" means no refuted line follows from the domain or from D; one is declared before the end state is.

Review intervals and the mechanisms that make each hypothesis Due are declared with the end state; a draft has neither.

## The substrate is physically correct

The diagnostic invariants of [*Diagnostic invariants*](README.md#diagnostic-invariants--the-instruments-that-gate-the-findings), coverage-map row **#0** for risk pooling. The settlement invariants are exact; risk pooling is a direction in pool size. All run in the fast lane.

- **S1.** Ground-up loss never exceeds sum insured, per asset, for attritional and catastrophe losses alike. *Rule* E. *Tests* `ground_up_loss_never_exceeds_sum_insured`, `catastrophe_loss_never_exceeds_total_sum_insured`.
- **S2.** No claim arises below attachment. *Rule* E. *Test* `no_claim_arises_below_attachment`.
- **S3.** No layer pays above its limit, and a tower never pays more in aggregate than the ground-up loss. *Rule* E. *Tests* `layer_never_pays_above_its_limit`, `a_tower_never_pays_more_in_aggregate_than_the_ground_up_loss`.
- **S4.** A layer's settled amounts sum across its panel to the layer's insured loss (up to rounding). *Rule* E. *Tests* `settlement_pro_rates_a_layer_loss_across_the_panel_by_share`, `the_full_cascade_settles_a_multi_layer_tower_on_multi_member_panels`.
- **S5.** Expired layers generate no claims. *Rule* E. *Test* `the_cascade_settles_in_force_layers_and_expired_layers_generate_no_claims`.
- **S6.** A syndicate's payments never take it below zero; the excess is a recorded shortfall, and liability is several, so an insolvent member's shortfall never falls on its co-subscribers; the Central Fund pays it up to its balance, and only what a dry fund cannot pay stays with the insured ([§6 *Insolvency and capital calls*](../lloyds/README.md#insolvency-and-capital-calls)). *Rule* E. *Tests* `capital_payments_never_take_a_syndicate_below_zero`, `catastrophe_losses_settle_against_capital_within_the_zero_floor`, `several_liability_leaves_an_insolvent_members_shortfall_to_the_central_fund`, `the_central_fund_pays_up_to_its_balance_and_reports_the_unpaid_remainder`, `the_central_fund_pays_a_failed_syndicates_claims_in_the_running_market`, `lagged_development_still_respects_the_hard_zero_floor`.
- **S7.** An insurer's aggregate attritional loss pools: its coefficient of variation falls as ~1/√N (§5 #0), on a pool of identical assets and on a heterogeneous one. *Rule* D in N. *Tests* `aggregate_attritional_cv_falls_as_one_over_sqrt_n`, `aggregate_attritional_cv_falls_as_one_over_sqrt_n_on_a_heterogeneous_pool`. *Supported* (T) the CV falls at every step, every quadrupling of N gives a CV ratio in [0.40, 0.60] around §5 #0's 1/√4, and the end-to-end compression is near √(the N ratio) (6.5–9.5 over 64×; 3.2–4.8 over 16× on the heterogeneous pool). *Refuted* D.
- **S8.** The catastrophe component does not compress with pool size, because a cat is one shared occurrence per zone (§5 #0); spreading the same exposure across uncorrelated zones does diversify it. *Rule* D. *Test* `catastrophe_cv_is_flat_in_pool_size_but_falls_when_spread_across_territories`. *Supported* (T) within one zone every CV ratio as N grows is in [0.9, 1.1]; across zones the CV falls at every step, each 4× spread giving a ratio in [0.40, 0.62]. *Refuted* D.
- **S9.** The engine's own run holds the substrate: over decades every settlement passes S1–S6 and capital stays at or above zero, and the engine's perils keep S7 and S8. *Rule* E for the settlement half, D for the pooling half. *Tests* `a_multi_decade_run_stays_physical_and_holds_the_loss_settlement_invariants` (40 years, one seed), `the_engines_loss_architecture_preserves_the_risk_pooling_invariant` (*supported* (T): attritional CV at 4× the pool below 0.65 of the smaller pool's; cat CV at 4× above 0.85 of it). *Refuted* any settlement counterexample (E); D for the pooling half.
- **S10.** The path from insolvency through runoff to entry still runs: a syndicate driven to the floor goes into runoff, settles its in-force layers, writes no new business and never leaves the floor, and capacity re-enters through entry. The reference market puts no syndicate on the floor, so the path is read in a stressed variant: the small test market at a quarter of its capital, with a shared optimistic cat belief (spread 0.02, bias −0.6) and entry wired, seed 1, 10 years. *Rule* E. *Tests* `an_insolvent_syndicate_in_runoff_writes_no_new_business`, `an_insolvent_syndicate_declines_every_risk`, `a_syndicate_in_runoff_settles_in_force_layers_until_they_expire`, `an_entrant_starts_with_fresh_capital_and_no_broker_relationships` (each step), and `a_syndicate_driven_to_the_floor_runs_off_and_capacity_re_enters_through_entry` (end to end: some founders reach the floor and the year counts each, some capacity survives; every syndicate on the floor stays at zero capital and writes nothing in every later year; entrants come online after the shock, lift the solvent count above what it left, and write). *Refuted* any counterexample.

## The reference market is calibrated

One hypothesis per row of [§6 *Validation-target metrics*](../lloyds/README.md#validation-target-metrics-with-empirical-ranges) (C1–C8), and two for what [§6 *By major-cat year*](../lloyds/README.md#insolvency-and-capital-calls) shows of Lloyd's after a catastrophe (C9, C10). Each is read in the **reference market** over `CYCLE_SEEDS` (twelve seeds fixed in advance) for `CYCLE_YEARS` (80 years), one statistic per seed, under rule R against the row's range. A *benign year* is a year with no catastrophe event and a *cat year* one with at least one (`cat_events`); that split is provisional. There is no insolvency-frequency row: the sources read give no syndicate insolvency rate that maps onto a model syndicate-year, since at Lloyd's the insolvent party is a member, not a syndicate ([§6 *Insolvency and capital calls*](../lloyds/README.md#insolvency-and-capital-calls) says what they leave open).

- **C1.** Annual expected catastrophe loss / TIV lies in §6's range, from a study of Florida commercial property's hurricane loss cost (§6 *Expected catastrophe loss per unit of insured value*). *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C2.** The year's catastrophe loss, std/mean over every year, lies in §6's range. Every year counts, cat-free years included, because Lloyd's reports its major claims for every year (§6 *Catastrophe-loss variability*). *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C3.** Premium / TIV (effective ROL) lies in §6's range for direct property (unsourced: no study found gives it). *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C4.** The attritional loss ratio, over every year, lies in §6's range gross of reinsurance, the reference market's basis: bounds on Lloyd's ratio gross, since Lloyd's states it net only. Lloyd's ratio excludes major claims in every year, so it is the same quantity in a cat year and a cat-free year (§6 *Attritional loss ratio*). *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C5.** The long-run average combined ratio lies in §6's range gross of reinsurance, Lloyd's ten-year means (§6 *Gross of reinsurance*). *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C6.** The benign-year combined ratio lies in §6's range gross of reinsurance. §6 takes it over Lloyd's years that are not major-cat years (a major claims ratio at or below its ten-year average); the model's benign year is the provisional split above. *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C7.** The cat-year combined ratio lies in §6's range gross of reinsurance. §6 takes it over Lloyd's major-cat years; the model's cat year is the provisional split above. *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C8.** The renewal retention rate lies in §6's range, from two US commercial insurers' own retention; no figure for Lloyd's was found (§6 *Renewal retention*). *Rule* R. *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.
- **C9.** Insolvencies don't cluster in catastrophe years: each seed's insolvencies per year over a cat year and the two years after it, less its insolvencies per year over the other years, is not above zero (§6 *By major-cat year*: of Lloyd's ten major-cat years from 2005 to 2022, the Central Fund's use did not rise in or after six, and rose by little, set against the cluster of 2002–05, in or after 2008, 2010–11 and 2016, to members the reports give no cause for). *Rule* R (a one-sided range: refuted if the interval lies wholly above zero). Ten years with three small rises are not a frequency, so the line is the sign alone; the model's insolvency stands against Lloyd's member failures met by the Central Fund, the unit §6 leaves open. §6 defines a major-cat year at Lloyd's (a major claims ratio above its ten-year average); the model's counterpart is not yet declared (the split above counts every cat year). *Test* none.
- **C10.** Capacity doesn't fall after a catastrophe: each seed's mean change in market capacity from a cat year to the next is not below zero (§6 *By major-cat year*: after each of Lloyd's ten major-cat years from 2005 to 2022, gross written premium rose for the next year, and capital and reserves rose in all but 2016 to 2017, a fall made by 2017's own catastrophes). *Rule* R (a one-sided range: refuted if the interval lies wholly below zero). The capacity measure (solvent capital, or limit offered) is not yet declared; §6 gives both written premium and capital for each year. §6 defines a major-cat year at Lloyd's; the model's counterpart is not yet declared. *Test* none.

## The phenomena

Each part is one row of the [phenomenon coverage map](README.md#phenomenon-coverage-map) and one §5 phenomenon of the [domain material](../lloyds/README.md#5-target-emergent-phenomena). Each says which market it is read in: the **reference market**, or a **controlled variant** that changes one thing with everything else the same (*the substrate is a part of the end state*: requiring every phenomenon to appear in one reference market is the wrong test).

### P1: underwriting cycle

Coverage map **#1**. **P1.** The model reproduces the underwriting cycle (§5 #1) from local AvT rules colliding with the true loss process, with no cycle-phase variable. *Read in* the reference market, `CYCLE_SEEDS`, 80 years. *Rule* R: each seed's cycle period (twice the mean gap between crossings of the run's own mean rate index) against §5 #1's peak-to-peak range. *Test* none.

- **P1.1.** The rate index oscillates on a multi-year cycle, typically and in almost every run. *Read in* the reference market, `CYCLE_SEEDS`, 80 years. *Test* `slow_a_multi_decade_run_oscillates_in_rate_and_is_combined_ratio_bimodal`. *Supported* (T) the median run crosses its own mean at least 4 times and the panel mean is at least 4; at least 9 of 12 seeds cross at least 3 times; every seed crosses at least once. *Refuted* not yet declared.
- **P1.2.** One run shows a hard phase and a soft phase, its mean AvT swings across the floor, and its combined ratio is bimodal. *Read in* the reference market, seed 2024, 80 years. *Test* the same as P1.1. *Supported* (T) the rate index peaks above 1.04 and falls below 0.97; mean AvT spans above 1.0 and below 0.85; the combined ratio's maximum is above 1.5, and between 4 and 24 years run above 1.0. *Refuted* not yet declared.
- **P1.3.** A high-yield regime reaches the ask only through each syndicate's balance sheet: it leaves syndicates with more headroom and a softer AvT than a zero-yield one (§4.7). *Read in* a controlled variant: the small market with a constant 9% yield against none, `CYCLE_SEEDS`, 15 years. *Test* `slow_a_high_yield_regime_leaves_syndicates_softer_than_a_zero_yield_one`. *Supported* D, for each of more headroom and lower mean AvT, read per seed as the high-yield run less the zero-yield one. *Refuted* D.
- **P1.4.** A high-yield regime runs the cycle softer, longer and with a smaller swing than a low-yield one (§4.7). *Read in* a controlled variant: the reference market at a 3% against a 0% long-run yield, `CYCLE_SEEDS`, 50 years. *Test* `slow_a_high_yield_regime_lengthens_and_damps_the_cycle_against_a_low_yield_one`. *Supported* D, for each of lower mean AvT, longer period and smaller amplitude, read per seed as the 3% run less the 0% one. *Refuted* D.

### P2: catastrophe-amplified capital crisis

Coverage map **#2**. **P2.** *Retired:* the crisis is not shown at Lloyd's (§5 #2; C9 reads the reference market against §6 *By major-cat year*), and the insolvency path it exercised is S10.

### P3: broker–syndicate herding

Coverage map **#3**. **P3.** The model reproduces broker–syndicate herding (§5 #3) from followers anchoring their price on a reputable lead with a derived weight: quotes cluster behind the lead as herding susceptibility rises. *Read in* a controlled variant sweeping herding susceptibility at fixed belief. *Rule* D. *Test* none at market level.

- **P3.1.** At fixed belief, price herding moves the market's outcomes, and it never reproduces the belief effect (P14): a correctly calibrated market never reaches the floor however hard its followers herd. *Read in* a controlled variant: a homogeneous, biased belief (spread 0.02, bias −0.6), herding 0 against 0.95, `HERDING_SEEDS` (1–5), 25 years; the calibrated half at bias 0, herding 0.95, seeds 1–2, capital scale 0.65. *Test* `slow_varying_price_herding_at_fixed_belief_moves_outcomes_without_reproducing_the_belief_effect`. *Supported* (T) the median relative move in final capital exceeds 0.05 and at least 4 of 5 seeds exceed it; the panel's insolvency totals differ between the arms; the herded, calibrated market has no insolvency on any seed. *Refuted* D for the moving half; not yet declared for the other.

### P4: specialist vs generalist divergence

Coverage map **#4**. **P4.** The model reproduces specialist–generalist divergence (§5 #4) from Bühlmann-Straub credibility on information content. §5 #4 joins an outcome and an exposure, so it is two hypotheses. *Read in* the reference market, `CYCLE_SEEDS`. *Test* none; the specialism measure is not yet declared.

- **P4.1.** Specialists outperform generalists in stable periods. *Rule* D.
- **P4.2.** Specialists lose more than generalists when their line takes a correlated shock. *Rule* D.

### P5: relationship stickiness

Coverage map **#5**. **P5.** The model reproduces relationship-driven placement stickiness (§5 #5) from slow, experience-driven relationship scores: share adjusts slowly. *Read in* the reference market, `CYCLE_SEEDS`, 80 years. *Rule* R on renewal retention against §6's range (the quantity C8 reads). *Test* `slow_the_reference_market_reads_against_the_calibration_targets`.

### P6: counter-cyclical capacity supply

Coverage map **#6**. **P6.** The model reproduces counter-cyclical capacity supply (§5 #6) from endogenous entry on a rising supply curve, the formation lag and the relational ramp. *Read in* the reference market. *Rule* D. *Tests* as below.

- **P6.1.** Capacity arrives only through lagged entry: the roster is the founders plus every entrant, solvent capacity rises only in a year an entrant comes online, and nothing trades inside the formation lag. *Read in* the reference market, seed 2024, 60 years. *Test* `slow_a_multi_decade_run_grows_capacity_only_through_lagged_entry_and_re_softens`. *Rule* E. *Supported* (T) the assertions above, and some entry occurs. *Refuted* any counterexample.
- **P6.2.** As entrants arrive the market re-softens: the last 20 years carry more headroom and a lower mean AvT than the first 20. *Read in* P6.1's run (the reference market, 60 years) over `CYCLE_SEEDS`. *Test* the same as P6.1. *Supported* D, for each of more headroom and lower mean AvT, read per seed as the last 20 years less the first 20. *Refuted* D.

### P7: post-catastrophe concentration surge

Coverage map **#7**. **P7.** *Retired:* the sources don't show concentration rising after a catastrophe at Lloyd's (§5, *Not a phenomenon here*), and the runoff-to-entry path it exercised is S10.

### P8: geographic accumulation

Coverage map **#8**. **P8.** The model reproduces geographic and peril accumulation (§5 #8) from a portfolio tail measure with explicit zone correlation: binding cat aggregates push books to spread across zones, not a hardcoded goal. *Read in* the reference market, `CYCLE_SEEDS`. *Rule* D; the signed quantity is not yet declared. *Test* none.

### P9: experience rating and insured quality

Coverage map **#9**. **P9.** The model reproduces experience rating's self-selection (§5 #9) from a broker-presented loss record meeting the willingness-to-pay exit: a rated market takes on a pool burning less than the unrated market takes on from the same population (the *selection gap*, positive). *Read in* a controlled variant, the diagnostic arm: no catastrophe process (truth and belief scaled together) and mean risk aversion 1.1, rated against its unrated control, `SELECTION_SEEDS` (eight), 60 years. It is a phenomenon of attritional-dominated classes (see P9.1). *Test* `slow_where_the_loss_cost_is_rateable_and_price_meets_the_budget_the_pool_self_selects_and_declines_never_see_it`. *Supported* (T) the mean gap exceeds 0.10, the gap is positive on every seed, the rated pool burns below 0.95 of the population on every seed, and declines stay below 0.5 a year in both arms (the effect is band-shedding). *Refuted* D.

- **P9.1.** In the reference market the selection gap is inside noise, for the two structural reasons the emission reads: the loss cost is cat-dominated and the offered tower sits below willingness-to-pay. *Read in* the reference arm, `SELECTION_SEEDS`, 60 years. *Test* `slow_the_reference_market_does_not_self_select_and_the_two_structural_reasons_are_readable`. *Supported* (T) the mean gap's magnitude is below 0.05, the mean attritional share below 0.25 and the mean offered price below 1.0 of willingness-to-pay. *Refuted* not yet declared.
- **P9.2.** Neither structural cause released alone produces self-selection: they interact rather than add. *Read in* two controlled variants, attritional-only and a budget tight against price (mean risk aversion 1.1), `SELECTION_SEEDS`, 40 years. *Test* `slow_releasing_either_structural_cause_alone_still_produces_no_self_selection`. *Supported* (T) each arm releases its cause on every seed (attritional share above 0.99; offered price above willingness-to-pay), and each arm's mean gap has magnitude below 0.06. *Refuted* not yet declared.
- **P9.3.** The loss record is the observable trace of an asset's hazard. *Read in* the reference market, seed 7, 80 years. *Test* `slow_the_broker_presented_loss_record_accumulates_with_the_risk_across_the_years`. *Supported* (T) every risk carries a full record of exposure-years, and the most loss-prone third's mean relativity exceeds 1.2 × the most benign third's. *Refuted* not yet declared.

### P10: layer-position premium gradient

Coverage map **#10**. **P10.** The model reproduces the layer-position premium gradient (§5 #10) from the cost of capital derived from each layer's marginal tail capital: rate-on-line falls with attachment. *Read in* the reference market, `CYCLE_SEEDS`. *Rule* R per layer position against the layered ROL figures §6 lists under *Not sourced* (no source read gives a rate on line by layer for Lloyd's business, §5 #10). *Test* none.

- **P10.1.** Post-catastrophe hardening is non-uniform: primary-layer rates rise more than upper-layer rates on the same risk. *Rule* D. *Test* none.

### P11: reinsurance contagion

Coverage map **#11**. **P11.** The model reproduces reinsurance contagion (§5 #11) from finite-capital reinsurers sharing treaties: one reinsurer's failure strips recoveries from several primaries at once and impairs primaries whose gross book was controlled. *Read in* a controlled variant: the same market with its reinsurers thinly against deeply capitalised, seeds 1, 5, 9, 25 years. *Test* `slow_a_shared_reinsurers_failure_topples_primaries_whose_gross_book_was_controlled`. *Supported* (T) on every seed: the thin reinsurers all fail; more than one cedent is short in some year and the recoveries never received are positive; the thin arm's primaries end with below 0.9 of the deep arm's capital although the deep arm carried more gross loss; no deep-arm primary fails; every failed thin-arm primary was denied at least 0.9 of its founding capital; and more than one cedent ends stripped. *Refuted* not yet declared.

### P12: pricing-rule evolution under selection

Coverage map **#12**. **P12.** The model reproduces pricing-rule evolution under selection (§5 #12) from insolvency culling and success-weighted inheritance with mutation: the genome distribution settles on an attractor rather than diffusing, materially tighter than the same market fed from the fixed prior. *Read in* the reference market against its prior-fed control, seed 7, 205 years, over six traits (hurdle rate, reserving bias, herding susceptibility, target line, payout fraction, solvency fraction). *Test* `slow_over_two_centuries_the_genome_distribution_settles_on_an_attractor_rather_than_diffusing`. *Supported* (T) for every trait the mean over years 155–205 is within 0.15 of that window's spread of the mean over years 105–155, and the later spread is below 1.3 × the earlier; at least five of six traits end tighter than the control; and **materially tighter** means the mean over traits of the evolved spread ÷ the control's spread is below 0.75. *Refuted* not yet declared.

§5 #12 describes convergence to an equilibrium, not a direction for any trait, so the design states no hypothesis about which way selection pushes one ([*Selection over the parameter genome*](README.md#selection-over-the-parameter-genome)).

### P13: reserve development

Coverage map **#13**. **P13.** The model reproduces reserve development (§5 #13) from biased estimation meeting realised ultimates: optimistic reserving flatters the loss year's combined ratio and steps it up the year after, with no new catastrophe. *Read in* a controlled variant: reserving bias −0.4 against 0, seeds 0–19, 8 years, around each run's worst catastrophe year among the first six (counted when it carries at least 2 events). *Test* `slow_optimistic_reserving_masks_the_bad_year_then_steps_the_combined_ratio_up`. *Supported* (T) at least 12 seeds count; the optimist's combined ratio is lower in the loss year on at least three quarters of them and higher the year after on more than half. *Refuted* D.

### P14: cat-model homogeneity as systemic risk

Coverage map **#14**. **P14.** The model reproduces cat-model homogeneity as systemic risk (§5 #14) from shared error against the true cat process: a homogeneous, biased market fails where a homogeneous or scattered calibrated one doesn't. *Read in* a controlled variant: belief alone differs (biased: spread 0.02, bias −0.6; calibrated: spread 0.02 and 0.45, bias 0), capital scale 0.65, `FAILURE_SEEDS` (1–12), 25 years. *Test* `slow_a_homogeneous_and_biased_market_fails_where_a_correctly_calibrated_one_never_does`. *Supported* (T) the biased market reaches the floor on at least 4 of 12 seeds, and neither calibrated market on any. *Refuted* not yet declared.

- **P14.1.** The belief effect doesn't run through price herding: it holds with herding switched off. *Read in* the same variant with herding susceptibility 0. *Test* `slow_the_belief_effect_survives_with_the_price_herding_channel_switched_off`. *Supported* (T) the biased market reaches the floor on at least 4 of 12 seeds and the homogeneous calibrated one on none. *Refuted* not yet declared.
