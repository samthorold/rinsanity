//! rinsanity substrate — the loss architecture and placement/settlement cascade.
//!
//! Perils generate ground-up loss; a coverage request is satisfied by a tower of
//! layers, each placed on a subscription panel; the settlement cascade pro-rates
//! each penetrated layer's insured loss across its panel against the zero floor.
//!
//! See `docs/system-design/README.md` (*Loss architecture*, *Layers and towers*,
//! *Panels and the settlement cascade*, *Capital, insolvency, and runoff*,
//! *Diagnostic invariants*) and `CONTEXT.md` for the vocabulary used here.

pub mod calibration;
pub mod readings;

/// The ground-up loss of an occurrence on an asset: the physical damage,
/// independent of any insurance. `GUL = damage_fraction × sum_insured`, and
/// the damage fraction lives in `[0, 1]` so `GUL ≤ sum_insured` (the physical
/// cap, per asset).
pub fn ground_up_loss(damage_fraction: f64, sum_insured: f64) -> f64 {
    let capped_fraction = damage_fraction.clamp(0.0, 1.0);
    capped_fraction * sum_insured
}

/// A layer `[attachment, attachment + limit]`: the band of ground-up loss a
/// contract covers. The unit of placement. A full-value policy is the
/// degenerate tower of one layer with `attachment = 0` and `limit = sum_insured`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub attachment: f64,
    pub limit: f64,
}

impl Layer {
    /// A full-value layer over an asset: attachment 0, limit equal to the
    /// asset's sum insured.
    pub fn full_value(sum_insured: f64) -> Self {
        Layer {
            attachment: 0.0,
            limit: sum_insured,
        }
    }

    /// The insured loss this layer bears for a given ground-up loss:
    /// `gross = min(GUL, limit)`, `net = gross − attachment` (zero if
    /// `GUL ≤ attachment`). No claim arises below attachment; no layer pays
    /// above its limit.
    pub fn insured_loss(&self, ground_up_loss: f64) -> f64 {
        let gross = ground_up_loss.min(self.attachment + self.limit);
        (gross - self.attachment).max(0.0)
    }
}

/// A tower: a vertical stack of consecutive layers `[0, a₁], [a₁, a₂], …`, each
/// an independent contract over the same underlying ground-up loss. The unit a
/// coverage request is satisfied by. A single occurrence's GUL flows up the
/// tower deterministically — each layer bears `clamp(GUL − attachment, 0, limit)`
/// — so the tower's aggregate payout is `min(GUL, top of tower)` and never
/// exceeds the ground-up loss.
#[derive(Debug, Clone, PartialEq)]
pub struct Tower {
    pub layers: Vec<Layer>,
}

impl Tower {
    /// A tower from a stack of layers, bottom (lowest attachment) first.
    pub fn new(layers: Vec<Layer>) -> Self {
        Tower { layers }
    }

    /// The insured loss each layer bears for a given ground-up loss, in tower
    /// order. Each layer is independent: GUL flows up via [`Layer::insured_loss`].
    pub fn insured_losses(&self, ground_up_loss: f64) -> Vec<f64> {
        self.layers
            .iter()
            .map(|layer| layer.insured_loss(ground_up_loss))
            .collect()
    }

    /// The tower's total insured loss across all its layers for a given
    /// ground-up loss. For a stack of consecutive layers this is
    /// `min(GUL, top of tower)`, so it never exceeds the ground-up loss.
    pub fn aggregate_insured_loss(&self, ground_up_loss: f64) -> f64 {
        self.insured_losses(ground_up_loss).iter().sum()
    }
}

/// One draw from a Pareto-style severity law, `x_m · U^(−1/α)` with `U` uniform
/// on `(0, 1]`, clamped into `[0, 1]`. The shared kernel of the true cat
/// process's severity and any cat-model belief's severity: a heavy body with
/// bounded support (`GUL ≤ sum_insured` survives). Consumes one uniform draw.
fn pareto_damage_fraction(min_damage_fraction: f64, tail_alpha: f64, rng: &mut Rng) -> f64 {
    // 1 − uniform() lands in (0, 1], avoiding a divide-by-zero blow-up.
    let u = 1.0 - rng.uniform();
    (min_damage_fraction * u.powf(-1.0 / tail_alpha)).clamp(0.0, 1.0)
}

/// A Poisson count with the given `mean`, drawn by Knuth's algorithm from the
/// in-crate uniform stream. The shared kernel of the true cat process's and a
/// cat-model belief's annual event count.
fn poisson_count(mean: f64, rng: &mut Rng) -> usize {
    let threshold = (-mean).exp();
    let mut count = 0usize;
    let mut product = 1.0;
    loop {
        product *= rng.uniform();
        if product <= threshold {
            return count;
        }
        count += 1;
    }
}

/// A geographic / peril zone. The market spans multiple territories; each
/// carries its own peril processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Territory(pub u32);

/// A unit of economic value owned by an insured: a `sum_insured` (replacement
/// value, the ceiling on any single-occurrence loss) sitting in a `territory`,
/// carrying its own **loss-proneness** — a multiplier on the market attritional
/// peril's occurrence probability, so `1.0` is exactly the population average.
///
/// Loss-proneness is **substrate truth**, the same truth/belief line the cat
/// process and a syndicate's cat model already sit either side of: it is drawn
/// at market construction, fixed for the asset's life, and read by nothing but
/// the peril that strikes it. No agent — underwriter, broker or insured — sees
/// it; it can only be inferred from realised losses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Asset {
    pub sum_insured: f64,
    pub territory: Territory,
    pub loss_proneness: f64,
}

impl Asset {
    /// An asset of exactly average loss-proneness: the market attritional peril
    /// applies to it unmodified. The homogeneous case, and what every fixture in
    /// the risk-pooling diagnostic is built from.
    pub fn new(sum_insured: f64, territory: Territory) -> Self {
        Asset {
            sum_insured,
            territory,
            loss_proneness: 1.0,
        }
    }
}

/// The attritional peril: many small, statistically independent occurrences.
/// Attritional occurrences are drawn **independently per asset**, so their
/// aggregate pools (the heart of the risk-pooling diagnostic invariant).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttritionalPeril {
    /// Probability that an attritional occurrence strikes a given asset in a period.
    pub occurrence_probability: f64,
    /// Mean damage fraction of an occurrence, given one happens. Severity is
    /// drawn uniformly on `[0, 2 × mean]` (clamped into `[0, 1]`), giving a
    /// finite-variance body.
    pub mean_damage_fraction: f64,
}

impl AttritionalPeril {
    /// Draw this period's ground-up loss for a single asset from an independent
    /// occurrence. Returns 0 when no occurrence strikes the asset. Consumes two
    /// draws (occurrence, then severity) so successive assets get independent
    /// occurrences.
    pub fn strike(&self, asset: &Asset, rng: &mut Rng) -> f64 {
        // The asset's own loss-proneness scales how often an occurrence strikes
        // it: expected burning cost is linear in proneness, and a proneness of 1
        // leaves the market peril untouched. Both draws are taken whatever the
        // proneness, so the stream stays aligned across assets.
        let occurrence_probability =
            (self.occurrence_probability * asset.loss_proneness).clamp(0.0, 1.0);
        let occurs = rng.uniform() < occurrence_probability;
        let severity = rng.uniform(); // drawn regardless, to keep the stream aligned
        if occurs {
            let damage_fraction = severity * 2.0 * self.mean_damage_fraction;
            ground_up_loss(damage_fraction, asset.sum_insured)
        } else {
            0.0
        }
    }
}

/// The catastrophe peril: a territory's true **cat process** (the ground-truth
/// generator of occurrences — frequency, heavy-tailed severity). A catastrophe
/// is a rare, large event that strikes *all* exposed assets in a territory as a
/// single shared occurrence, so its losses are correlated by construction.
///
/// This is the substrate's truth, not any syndicate's belief (a *cat model*);
/// no agent observes it directly.
#[derive(Debug, Clone, Copy)]
pub struct CatastrophePeril {
    /// Expected number of catastrophe events per year in the territory (the mean
    /// of a Poisson arrival count, so multiple events in one year are possible).
    pub annual_frequency: f64,
    /// The Pareto scale `x_m`: the minimum (and most probable) damage fraction.
    pub min_damage_fraction: f64,
    /// Pareto tail index `α`. Smaller is heavier: the empirical US-hurricane
    /// damage tail sits near `α ≈ 1.25–1.52` (near-infinite variance), the
    /// regime that drives cat-year capital volatility.
    pub tail_alpha: f64,
}

impl CatastrophePeril {
    /// Draw one event's uniform damage fraction from a Pareto-style law,
    /// `x_m · U^(−1/α)` with `U` uniform on `(0, 1]`, clamped into `[0, 1]`. The
    /// result has a heavy body but bounded support, so `GUL ≤ sum_insured`
    /// holds while the tail stays empirically fat.
    pub fn draw_damage_fraction(&self, rng: &mut Rng) -> f64 {
        pareto_damage_fraction(self.min_damage_fraction, self.tail_alpha, rng)
    }

    /// The number of catastrophe events arriving in one year, a Poisson count
    /// with mean [`annual_frequency`](Self::annual_frequency).
    fn annual_event_count(&self, rng: &mut Rng) -> usize {
        poisson_count(self.annual_frequency, rng)
    }

    /// Draw this year's catastrophe events for the territory: a Poisson number
    /// of single shared occurrences, each placed at a uniform within-year time
    /// and carrying its own heavy-tailed damage fraction. Returned in
    /// chronological order.
    pub fn annual_events(&self, rng: &mut Rng) -> Vec<CatastropheEvent> {
        let count = self.annual_event_count(rng);
        let mut events: Vec<CatastropheEvent> = (0..count)
            .map(|_| CatastropheEvent {
                time: rng.uniform(),
                damage_fraction: self.draw_damage_fraction(rng),
            })
            .collect();
        events.sort_by(|a, b| a.time.partial_cmp(&b.time).expect("times are finite"));
        events
    }
}

/// A single catastrophe occurrence in a territory: a point on the within-year
/// time axis carrying the **uniform damage fraction** the event inflicts on
/// every exposed asset in the struck territory at once. The "shared occurrence"
/// of the risk-pooling diagnostic — contrast with attritional, drawn
/// independently per asset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CatastropheEvent {
    /// When in the year the event falls, as a fraction of the year in `[0, 1)`.
    pub time: f64,
    /// The damage fraction applied uniformly to every exposed asset, in `[0, 1]`
    /// so `GUL ≤ sum_insured` per asset.
    pub damage_fraction: f64,
}

/// The insurer's aggregate catastrophe ground-up loss over a pool of assets in
/// one territory across a year's catastrophe events. Each event is a single
/// shared occurrence: its uniform damage fraction strikes every asset, whose
/// ground-up loss flows through a full-value layer. Because the draw is shared,
/// the aggregate is `Σ_events damage_fraction × Σ_assets sum_insured` — the
/// total exposure scales the loss but does not diversify the event severity,
/// which is why the catastrophe-component CV is flat in pool size.
pub fn territory_catastrophe_loss(assets: &[Asset], events: &[CatastropheEvent]) -> f64 {
    events
        .iter()
        .map(|event| {
            assets
                .iter()
                .map(|asset| {
                    let gul = ground_up_loss(event.damage_fraction, asset.sum_insured);
                    Layer::full_value(asset.sum_insured).insured_loss(gul)
                })
                .sum::<f64>()
        })
        .sum()
}

/// Sample the insurer's aggregate catastrophe loss over `trials` independent
/// years for a market of `territories` uncorrelated territories, each holding a
/// fresh pool of `pool_size_per_territory` identical assets and running its own
/// independent cat process. Returns one aggregate-loss figure per year.
///
/// The instrument the catastrophe risk-pooling diagnostic reads: holding
/// `territories = 1` and growing the pool shows the cat CV is flat in pool size
/// (shared draw); holding total exposure fixed and growing `territories` shows
/// it falls ~1/√T (diversification across uncorrelated zones).
pub fn catastrophe_aggregate_samples(
    territories: usize,
    pool_size_per_territory: usize,
    sum_insured: f64,
    peril: &CatastrophePeril,
    trials: usize,
    rng: &mut Rng,
) -> Vec<f64> {
    let zones: Vec<Vec<Asset>> = (0..territories)
        .map(|z| {
            (0..pool_size_per_territory)
                .map(|_| Asset::new(sum_insured, Territory(z as u32)))
                .collect()
        })
        .collect();
    (0..trials)
        .map(|_| {
            zones
                .iter()
                .map(|assets| {
                    // Each territory draws its own independent catastrophe events.
                    let events = peril.annual_events(rng);
                    territory_catastrophe_loss(assets, &events)
                })
                .sum()
        })
        .collect()
}

/// The insurer's aggregate attritional ground-up loss over a pool of assets in
/// one period: each asset is struck by an independent attritional occurrence,
/// whose ground-up loss flows through a full-value layer (attachment 0,
/// limit = sum insured) — a degenerate tower of one on a panel of one. Because
/// the layer is full-value and `GUL ≤ sum_insured`, each asset's insured loss
/// equals its ground-up loss, and the aggregate is their sum.
pub fn aggregate_attritional_loss(
    assets: &[Asset],
    peril: &AttritionalPeril,
    rng: &mut Rng,
) -> f64 {
    assets
        .iter()
        .map(|asset| {
            let gul = peril.strike(asset, rng);
            Layer::full_value(asset.sum_insured).insured_loss(gul)
        })
        .sum()
}

/// Run a syndicate's persistent capital through a multi-year horizon of
/// attritional losses on a fixed pool. Each year's aggregate insured loss is
/// settled against capital, which carries over between years with no annual
/// re-endowment. Returns the capital balance at the end of each year.
pub fn run_attritional_horizon(
    syndicate: &mut Syndicate,
    assets: &[Asset],
    peril: &AttritionalPeril,
    years: u32,
    rng: &mut Rng,
) -> Vec<f64> {
    (0..years)
        .map(|_| {
            let annual_loss = aggregate_attritional_loss(assets, peril, rng);
            syndicate.settle(annual_loss);
            syndicate.capital()
        })
        .collect()
}

/// The coefficient of variation of a sample: `stddev / mean` (population
/// standard deviation). The dimensionless dispersion measure the risk-pooling
/// diagnostic is read on. Returns 0 for an empty or zero-mean sample.
pub fn coefficient_of_variation(samples: &[f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let n = samples.len() as f64;
    let mean = samples.iter().sum::<f64>() / n;
    if mean == 0.0 {
        return 0.0;
    }
    let variance = samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
    variance.sqrt() / mean
}

/// Sample the insurer's aggregate attritional loss over `trials` independent
/// years for a fresh pool of `pool_size` identical assets, returning one
/// aggregate-loss figure per year. The instrument the risk-pooling diagnostic
/// reads: feeding these samples to [`coefficient_of_variation`] gives the
/// aggregate CV at that pool size.
pub fn attritional_aggregate_samples(
    pool_size: usize,
    sum_insured: f64,
    peril: &AttritionalPeril,
    trials: usize,
    rng: &mut Rng,
) -> Vec<f64> {
    let assets: Vec<Asset> = (0..pool_size)
        .map(|_| Asset::new(sum_insured, Territory(0)))
        .collect();
    (0..trials)
        .map(|_| aggregate_attritional_loss(&assets, peril, rng))
        .collect()
}

/// A small, deterministic, seedable PRNG (SplitMix64). Hand-rolled in-crate so
/// the substrate's stochastic draws are reproducible from a seed and the model
/// carries no external dependencies.
#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Seed the generator.
    pub fn seeded(seed: u64) -> Self {
        Rng { state: seed }
    }

    /// Next raw 64-bit value (SplitMix64).
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A generator off this one's current state, salted, that leaves this one's
    /// stream untouched: draws taken from the fork consume nothing here.
    pub fn fork(&self, salt: u64) -> Rng {
        Rng::seeded(self.state ^ salt)
    }

    /// A uniform draw in `[0, 1)`.
    pub fn uniform(&mut self) -> f64 {
        // Use the top 53 bits for a double in [0, 1).
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A standard normal draw (Box-Muller). Always consumes exactly two uniform
    /// draws, so a stream's consumption does not depend on the values drawn.
    pub fn standard_normal(&mut self) -> f64 {
        // Box-Muller needs u1 > 0 for the logarithm; the smallest representable
        // draw is nudged off zero rather than resampled, keeping consumption fixed.
        let u1 = self.uniform().max(f64::MIN_POSITIVE);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

/// A syndicate's loss-absorbing capital: a persistent balance. Claim shares
/// debit it and the balance carries over between years with no annual
/// re-endowment. Capital has a hard floor at zero — a settlement pays
/// `min(share, remaining capital)` and any remainder is an unrecovered
/// shortfall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Syndicate {
    capital: f64,
}

/// The outcome of debiting a syndicate's capital for a claim share.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settlement {
    /// The amount actually paid (debited from capital).
    pub settled: f64,
    /// The portion of the claim the syndicate could not cover (zero while solvent).
    pub shortfall: f64,
}

impl Syndicate {
    /// A syndicate endowed with an initial capital balance.
    pub fn with_capital(capital: f64) -> Self {
        Syndicate { capital }
    }

    /// Current capital balance.
    pub fn capital(&self) -> f64 {
        self.capital
    }

    /// Whether the syndicate still has loss-absorbing capital.
    pub fn is_solvent(&self) -> bool {
        self.capital > 0.0
    }

    /// Settle a claim share against capital. Debits `min(share, capital)` so
    /// capital never goes below zero; the uncovered remainder is the shortfall.
    pub fn settle(&mut self, claim_share: f64) -> Settlement {
        let settled = claim_share.min(self.capital).max(0.0);
        self.capital -= settled;
        Settlement {
            settled,
            shortfall: claim_share - settled,
        }
    }

    /// Credit income to capital, the mirror of [`settle`](Self::settle): premium,
    /// reinstatement income, recoveries, investment income and favourable
    /// reserve movements all arrive here. The balance has no ceiling, but the
    /// zero floor is **absorbing**: a syndicate on it is in runoff for good and
    /// keeps nothing. Returns what was credited; the rest is the syndicate's
    /// release, which the engine sends to the [`CentralFund`].
    pub fn credit(&mut self, amount: f64) -> f64 {
        if !self.is_solvent() {
            return 0.0;
        }
        let credited = amount.max(0.0);
        self.capital += credited;
        credited
    }
}

/// A syndicate's identity within the market's roster — an index into the slice
/// of syndicates a placement is settled against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SyndicateId(pub usize);

/// A single subscription on a panel: a syndicate and the fraction of the layer
/// it has taken. Shares across a panel sum to the placed portion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelEntry {
    pub syndicate: SyndicateId,
    pub share: f64,
}

/// A subscription panel: an ordered set of `(syndicate, share)` entries whose
/// shares sum to the placed portion, with the first entry designated **lead**
/// and the rest **followers**. Single-syndicate placement is a panel of one, not
/// a separate mode. The substrate owns the panel representation and the pro-rata
/// settlement; how a panel is formed or priced is agent logic in higher layers.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub entries: Vec<PanelEntry>,
}

impl Panel {
    /// The trivial deterministic placement rule used until pricing exists: split
    /// the `placed_portion` into equal shares over the shortlisted syndicates in
    /// order, designating the first as lead and the rest as followers. The
    /// shortlist order is preserved.
    pub fn subscribe(syndicates: &[SyndicateId], placed_portion: f64) -> Self {
        let n = syndicates.len();
        let share = if n == 0 {
            0.0
        } else {
            placed_portion / n as f64
        };
        let entries = syndicates
            .iter()
            .map(|&syndicate| PanelEntry { syndicate, share })
            .collect();
        Panel { entries }
    }

    /// The lead — the first entry on the panel.
    pub fn lead(&self) -> &PanelEntry {
        &self.entries[0]
    }

    /// The followers — every entry after the lead.
    pub fn followers(&self) -> &[PanelEntry] {
        &self.entries[1..]
    }

    /// The placed portion of the layer: the sum of the panel's shares.
    pub fn placed_portion(&self) -> f64 {
        self.entries.iter().map(|e| e.share).sum()
    }

    /// Pro-rate a layer's net insured loss across the panel by share, debiting
    /// each subscriber's capital its share (`share × insured_loss`) against the
    /// zero floor. Returns one settlement per entry, in panel order.
    ///
    /// Liability is **several, not joint**: each member settles its own share
    /// independently, so an insolvent member's shortfall is never redistributed
    /// to co-subscribers; the market's [`CentralFund`] meets it. On a fully
    /// placed panel the settled amounts and shortfalls sum to the insured loss
    /// (up to rounding).
    pub fn settle(&self, insured_loss: f64, syndicates: &mut [Syndicate]) -> Vec<Settlement> {
        self.entries
            .iter()
            .map(|entry| syndicates[entry.syndicate.0].settle(entry.share * insured_loss))
            .collect()
    }

    /// Credit an amount across the panel by share — the mirror of [`settle`](Self::settle).
    /// Each subscriber's capital is credited `share × amount`; returns what each
    /// entry was actually credited, in panel order (zero for a member on the
    /// floor, which keeps nothing). Reinstatement income is pro-rated by the same
    /// shares as the loss that triggered it, so the panel's capital is credited in
    /// the same year as the loss, consistent with the settlement cascade.
    pub fn credit(&self, amount: f64, syndicates: &mut [Syndicate]) -> Vec<f64> {
        self.entries
            .iter()
            .map(|entry| syndicates[entry.syndicate.0].credit(entry.share * amount))
            .collect()
    }
}

/// The syndicates available to write new business: the solvent members of the
/// roster, in roster order. An insolvent syndicate is in **runoff** — it writes
/// no new business — so it is excluded here, while [`settle_placed_tower`] still
/// settles its in-force layers until they expire.
pub fn available_for_new_business(syndicates: &[Syndicate]) -> Vec<SyndicateId> {
    syndicates
        .iter()
        .enumerate()
        .filter(|(_, s)| s.is_solvent())
        .map(|(i, _)| SyndicateId(i))
        .collect()
}

/// The **Central Fund contribution rate**: the yearly levy on each syndicate's
/// gross written premium. §6 *Expense structure* gives Lloyd's Central Fund
/// income of £212m against gross written premium of £55,546m in 2024, about
/// 0.38% [AR 2024, note 10].
pub const CENTRAL_FUND_RATE: f64 = 0.0038;

/// Lloyd's **Central Fund**: the mutual fund that meets the claims an insolvent
/// member cannot (§6 *Insolvency and capital calls*). A model syndicate stands
/// for a syndicate and its dedicated corporate member, so a syndicate on the
/// zero floor is that member failing its cash call, and the fund pays the
/// shortfall on its in-force layers. It is financed by a levy on every
/// syndicate's gross written premium and pays out up to its balance: what it
/// cannot meet is reported as unpaid, never borrowed. It keeps the year's
/// payments and unpaid claims: what it receives after running dry meets those
/// claims when the year closes ([`CentralFund::close_year`]), before it refills
/// the balance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CentralFund {
    balance: f64,
    paid: f64,
    unpaid: f64,
}

/// What the Central Fund paid against a shortfall, and what it could not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FundPayment {
    pub paid: f64,
    pub unpaid: f64,
}

impl CentralFund {
    /// A fund holding `balance`.
    pub fn with_balance(balance: f64) -> Self {
        CentralFund {
            balance,
            paid: 0.0,
            unpaid: 0.0,
        }
    }

    /// The fund's current balance.
    pub fn balance(&self) -> f64 {
        self.balance
    }

    /// What the fund has paid on members' claims this year.
    pub fn paid(&self) -> f64 {
        self.paid
    }

    /// The members' claims the fund has left unpaid this year.
    pub fn unpaid(&self) -> f64 {
        self.unpaid
    }

    /// Open a year: its payments and unpaid claims start from zero. A claim
    /// left unpaid in an earlier year stays a reading of that year.
    pub fn open_year(&mut self) {
        self.paid = 0.0;
        self.unpaid = 0.0;
    }

    /// Credit the levy on `gross_written_premium` at `rate`, returning it.
    pub fn levy(&mut self, gross_written_premium: f64, rate: f64) -> f64 {
        let contribution = (gross_written_premium * rate).max(0.0);
        self.balance += contribution;
        contribution
    }

    /// Receive a syndicate's **release**: what a syndicate on the zero floor
    /// would have been credited, which it cannot keep. Returns it.
    pub fn receive(&mut self, release: f64) -> f64 {
        let received = release.max(0.0);
        self.balance += received;
        received
    }

    /// Meet an insolvent member's `shortfall` up to the balance.
    pub fn meet(&mut self, shortfall: f64) -> FundPayment {
        let paid = shortfall.min(self.balance).max(0.0);
        self.balance -= paid;
        let unpaid = shortfall.max(0.0) - paid;
        self.paid += paid;
        self.unpaid += unpaid;
        FundPayment { paid, unpaid }
    }

    /// A member rescued net of its recovery (see [`recover_net`]) returns the
    /// `advanced` the fund paid on its claims this year, which comes off the
    /// year's payments, and has met its own `unpaid_met` claims, which come off
    /// the year's unpaid. The pro-rata split of a payment between subscribers
    /// can leave rounding residue: neither goes below zero.
    pub fn repay(&mut self, advanced: f64, unpaid_met: f64) {
        let advanced = advanced.max(0.0);
        self.balance += advanced;
        self.paid = (self.paid - advanced).max(0.0);
        self.unpaid = (self.unpaid - unpaid_met.max(0.0)).max(0.0);
    }

    /// Close the year: meet the claims left unpaid this year out of what the
    /// fund received after it ran dry (a rescued member's repayment, a
    /// release), so a year never closes with a balance beside unpaid claims.
    /// Returns what it met.
    pub fn close_year(&mut self) -> FundPayment {
        let owed = self.unpaid;
        self.unpaid = 0.0;
        self.meet(owed)
    }
}

/// The per-syndicate **distribution rule** (part of the genome): how a syndicate
/// releases profit to its capital providers at year-end. `payout_fraction` is the
/// share of the year's underwriting profit it pays out, and `release_level` the
/// multiple of what its book needs it keeps before releasing the rest. The floor
/// below which it neither distributes nor releases is not a trait: it is what
/// the syndicate's book needs (see [`ExposurePolicy::what_the_book_needs_from`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DistributionParams {
    /// Fraction of a profitable year's result released to capital providers.
    pub payout_fraction: f64,
    /// The **release level** (≥ 1): the multiple of what its book needs above
    /// which a syndicate releases capital at year-end (see [`release`]).
    pub release_level: f64,
}

/// The **year-end distribution**: the amount of capital a syndicate releases to its
/// providers. Profit is paid out only when the year was profitable and capital
/// sits at or above the `floor`, what the syndicate's book needs (see
/// [`ExposurePolicy::what_the_book_needs_from`]); the payout is the
/// [`payout_fraction`](DistributionParams::payout_fraction) of the year's
/// `year_result`, **capped so it never drives capital below the floor**: 100% of
/// it, as at Lloyd's coming-into-line test (§6).
///
/// Distributions are **suppressed in loss years and while impaired** — an impaired
/// syndicate rebuilds before it pays out. This is the only check on unbounded
/// capital accumulation: releasing recovered capital is exactly what competes AvT
/// back down and lets a hard market re-soften, closing the loop from hard to soft.
pub fn distribution(
    capital: f64,
    year_result: f64,
    floor: f64,
    params: &DistributionParams,
) -> f64 {
    if year_result <= 0.0 || capital < floor {
        return 0.0;
    }
    let desired = params.payout_fraction * year_result;
    let above_floor = (capital - floor).max(0.0);
    desired.min(above_floor)
}

/// The **year-end release**: the capital a syndicate returns to its providers
/// because it holds more than its [`release_level`](DistributionParams::release_level)
/// × `needs`, what its book needs. It returns exactly the excess, whatever its
/// origin (retained yield included), and nothing at or below the level.
pub fn release(capital: f64, needs: f64, params: &DistributionParams) -> f64 {
    (capital - params.release_level * needs).max(0.0)
}

/// What a syndicate pays its providers at year-end, by kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YearEndPayout {
    /// Profit paid out of the underwriting years that closed (see [`distribution`]).
    pub distributed: f64,
    /// Idle capital returned after the distribution (see [`release`]).
    pub released: f64,
}

/// The year-end payout of a syndicate holding `capital`, whose underwriting
/// years closing this year made `closed` results, against `needs`, what its book
/// needs: first each closed year's [`distribution`], then the [`release`] of
/// what is left above the release level. Neither takes capital below `needs`.
///
/// A book that needs nothing (the syndicate wrote nothing this year) pays
/// nothing out: a floor of nothing would put it on the zero floor, which is
/// runoff, and exit is not a payout rule's to make (*Capital lifecycle*).
pub fn year_end_payout(
    capital: f64,
    closed: &[f64],
    needs: f64,
    params: &DistributionParams,
) -> YearEndPayout {
    if needs <= 0.0 {
        return YearEndPayout {
            distributed: 0.0,
            released: 0.0,
        };
    }
    let mut left = capital;
    let mut distributed = 0.0;
    for &result in closed {
        let payout = distribution(left, result, needs, params);
        left -= payout;
        distributed += payout;
    }
    YearEndPayout {
        distributed,
        released: release(left, needs, params),
    }
}

/// A placed layer: a layer bound to a subscription panel for an annual term with
/// explicit per-policy inception and expiry dates. A tower is a stack of these.
/// The substrate honours whatever dates a policy carries; it never decides them.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLayer {
    pub layer: Layer,
    pub panel: Panel,
    /// When cover incepts, as a within-year fraction.
    pub inception: f64,
    /// When cover expires (exclusive), as a within-year fraction.
    pub expiry: f64,
}

impl PlacedLayer {
    /// Whether the layer is on risk at `date`: `inception ≤ date < expiry`.
    /// Outside this window the layer generates no claims.
    pub fn is_in_force(&self, date: f64) -> bool {
        self.inception <= date && date < self.expiry
    }
}

/// The settlement cascade for a placed tower: flow a ground-up loss up the tower
/// at a `date`, settling each **in-force** layer's net insured loss on its panel
/// against the roster of `syndicates`. Expired (or not-yet-incepted) layers
/// generate no claims and are skipped. Returns the settlements of every panel
/// entry that was debited, in tower-then-panel order.
pub fn settle_placed_tower(
    tower: &[PlacedLayer],
    ground_up_loss: f64,
    date: f64,
    syndicates: &mut [Syndicate],
) -> Vec<Settlement> {
    let mut settlements = Vec::new();
    for placed in tower {
        if !placed.is_in_force(date) {
            continue;
        }
        let insured_loss = placed.layer.insured_loss(ground_up_loss);
        settlements.extend(placed.panel.settle(insured_loss, syndicates));
    }
    settlements
}

/// **Reinstatement terms** on a catastrophe excess-of-loss layer: how many times
/// the eroded limit can be restored within the term (`count`) and the premium
/// `factor` charged per full reinstatement (≈1.0 = 100% of the original layer
/// premium), pro-rated to the fraction of limit reinstated.
///
/// A layer's aggregate cover over its term is therefore `(1 + count) × limit`: the
/// original ("free") limit plus `count` reinstatements. Loss paid above the
/// original limit consumes reinstatements and is charged pro-rata; once the
/// aggregate is exhausted the layer stays eroded. [`none`](Self::none) is a layer
/// with no reinstatement cover — a single limit for the term, no charge ever.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReinstatementTerms {
    pub count: u32,
    pub factor: f64,
}

impl ReinstatementTerms {
    /// A layer with no reinstatement: one limit for the term, no reinstatement
    /// premium ever charged.
    pub fn none() -> Self {
        ReinstatementTerms {
            count: 0,
            factor: 0.0,
        }
    }

    /// The expected reinstatement premium per unit of original premium, given the
    /// expected fraction of the original limit reinstated over a year. The
    /// dimensionless loading the quoted price folds in: `factor × reinstated_fraction`.
    pub fn premium_loading(&self, expected_reinstated_fraction: f64) -> f64 {
        self.factor * expected_reinstated_fraction
    }
}

/// The outcome of a cat XoL layer absorbing one event within its term: the claim
/// settlements across its panel; the `reinstatement_premium` the event triggered
/// (zero while the original limit still covers it); the per-entry capital credits
/// that reinstatement income paid the panel (pro-rata by share, in the same year);
/// and any `uncovered` loss left once the layer's aggregate cover is exhausted.
#[derive(Debug, Clone, PartialEq)]
pub struct EventSettlement {
    pub claim: Vec<Settlement>,
    pub reinstatement_premium: f64,
    pub reinstatement_credits: Vec<f64>,
    pub uncovered: f64,
}

impl EventSettlement {
    /// What the panel **owed** on the event: every member's share of the claim,
    /// paid or left as a shortfall. The insured loss the layer took, whether or
    /// not its subscribers could meet it.
    pub fn owed(&self) -> f64 {
        self.claim.iter().map(|s| s.settled + s.shortfall).sum()
    }
}

/// A placed catastrophe excess-of-loss layer with **reinstatement cover**, tracking
/// its within-year erosion state. The band sits on a `panel` for a term bounded by
/// `inception`/`expiry`; `terms` carry the reinstatement count and factor; and
/// `premium` is the original layer premium the reinstatement premium is a fraction
/// of. The live `consumed` state is the cumulative layer loss paid this term.
///
/// The aggregate cover is `(1 + count) × limit`. The original limit is free; loss
/// paid above it consumes reinstatements, each charged `factor × premium ×
/// (reinstated / limit)`, **crediting the panel's capital in the same year as the
/// loss** (see [`Panel::credit`]). Once `(1 + count) × limit` is exhausted the
/// layer stays eroded — a later event finds reduced or zero limit. That finite,
/// event-ordered erosion is the source of within-year hardening: a clustered
/// second event triggers a further reinstatement (or finds the layer spent).
#[derive(Debug, Clone, PartialEq)]
pub struct ReinstatementLayer {
    pub layer: Layer,
    pub panel: Panel,
    pub terms: ReinstatementTerms,
    pub premium: f64,
    pub inception: f64,
    pub expiry: f64,
    consumed: f64,
}

impl ReinstatementLayer {
    /// A freshly placed cat XoL layer: full aggregate cover, nothing consumed.
    pub fn new(
        layer: Layer,
        panel: Panel,
        terms: ReinstatementTerms,
        premium: f64,
        inception: f64,
        expiry: f64,
    ) -> Self {
        ReinstatementLayer {
            layer,
            panel,
            terms,
            premium,
            inception,
            expiry,
            consumed: 0.0,
        }
    }

    /// Whether the layer is on risk at `date`: `inception ≤ date < expiry`.
    pub fn is_in_force(&self, date: f64) -> bool {
        self.inception <= date && date < self.expiry
    }

    /// The layer's aggregate cover over its term: `(1 + count) × limit`.
    pub fn aggregate_limit(&self) -> f64 {
        (1.0 + self.terms.count as f64) * self.layer.limit
    }

    /// The cover still available this term: `aggregate_limit − consumed`.
    pub fn remaining_limit(&self) -> f64 {
        (self.aggregate_limit() - self.consumed).max(0.0)
    }

    /// Absorb one catastrophe event (its ground-up loss) at `date`, settling the
    /// layer's claim on the panel and crediting any reinstatement premium back to
    /// the panel's capital in the same year. Loss paid above the original limit
    /// consumes reinstatements (charged pro-rata) until the aggregate cover is
    /// exhausted, after which the excess is uncovered. An out-of-force layer
    /// generates nothing.
    pub fn absorb_event(
        &mut self,
        ground_up_loss: f64,
        date: f64,
        syndicates: &mut [Syndicate],
    ) -> EventSettlement {
        if !self.is_in_force(date) {
            return EventSettlement {
                claim: Vec::new(),
                reinstatement_premium: 0.0,
                reinstatement_credits: Vec::new(),
                uncovered: 0.0,
            };
        }
        let demand = self.layer.insured_loss(ground_up_loss);
        let payable = demand.min(self.remaining_limit());

        // The portion of this event's payable loss that falls above the original
        // (free) limit consumes reinstatement and is charged pro-rata to the
        // fraction of limit reinstated.
        let limit = self.layer.limit;
        let before = self.consumed;
        let after = self.consumed + payable;
        let reinstated = (after - limit).max(0.0) - (before - limit).max(0.0);
        let reinstatement_premium = if limit > 0.0 {
            self.terms.factor * self.premium * (reinstated / limit)
        } else {
            0.0
        };
        self.consumed = after;

        let claim = self.panel.settle(payable, syndicates);
        let reinstatement_credits = self.panel.credit(reinstatement_premium, syndicates);
        EventSettlement {
            claim,
            reinstatement_premium,
            reinstatement_credits,
            uncovered: demand - payable,
        }
    }

    /// Absorb a year's catastrophe `events` over a net `exposure`, **in the
    /// chronological order they arrive** (the order [`CatastrophePeril::annual_events`]
    /// returns). Each event's shared occurrence strikes the whole exposure
    /// (`gul = damage_fraction × exposure`) and flows through [`absorb_event`](Self::absorb_event),
    /// so a second event within the year triggers a further reinstatement — or
    /// finds the layer already eroded. Returns one [`EventSettlement`] per event.
    pub fn absorb_year(
        &mut self,
        events: &[CatastropheEvent],
        exposure: f64,
        syndicates: &mut [Syndicate],
    ) -> Vec<EventSettlement> {
        events
            .iter()
            .map(|event| {
                self.absorb_event(event.damage_fraction * exposure, event.time, syndicates)
            })
            .collect()
    }
}

/// A syndicate's **cat model**: its *belief* about the true cat process, used to
/// estimate its catastrophe ELF and its portfolio tail measure. Structurally it
/// mirrors the substrate's [`CatastrophePeril`] (frequency, heavy-tailed
/// severity), but it is a **distinct type** precisely so the truth/belief
/// separation is enforced at compile time: the portfolio tail measure consumes a
/// `CatModel`, never a `CatastrophePeril`, so no agent can read the true process.
/// A cat model is an estimate and may be systematically wrong.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CatModel {
    /// The syndicate's believed expected number of catastrophe events per year
    /// in a zone (mean of a Poisson arrival count).
    pub annual_frequency: f64,
    /// The believed Pareto scale `x_m`: the minimum (most probable) damage fraction.
    pub min_damage_fraction: f64,
    /// The believed Pareto tail index `α`. Smaller is heavier.
    pub tail_alpha: f64,
}

impl CatModel {
    /// Draw one event's believed damage fraction from the model's Pareto law,
    /// `x_m · U^(−1/α)` with `U` uniform on `(0, 1]`, clamped into `[0, 1]`.
    pub fn draw_damage_fraction(&self, rng: &mut Rng) -> f64 {
        pareto_damage_fraction(self.min_damage_fraction, self.tail_alpha, rng)
    }

    /// The **believed annual cat load**: the expected catastrophe damage fraction
    /// per exposed asset per year under this model, `frequency · E[damage]` with
    /// the Pareto mean `x_m · α / (α − 1)` (a tail index at or below 1 has no
    /// finite mean, so the belief is capped at total loss). One scalar summarising
    /// how expensive this model thinks catastrophe is — the figure a biased
    /// population understates in unison.
    pub fn believed_annual_load(&self) -> f64 {
        self.annual_frequency * self.believed_mean_damage()
    }

    /// The believed **mean damage fraction** of one event: the Pareto mean
    /// `x_m · α / (α − 1)`. A tail index at or below one has no finite mean, so the
    /// belief is capped at a total loss.
    pub fn believed_mean_damage(&self) -> f64 {
        if self.tail_alpha > 1.0 {
            (self.min_damage_fraction * self.tail_alpha / (self.tail_alpha - 1.0)).min(1.0)
        } else {
            1.0
        }
    }

    /// The believed number of catastrophe events in one year for a zone: a
    /// Poisson count with mean [`annual_frequency`](Self::annual_frequency).
    fn annual_event_count(&self, rng: &mut Rng) -> usize {
        poisson_count(self.annual_frequency, rng)
    }
}

/// A single **net retained line** the syndicate holds: the most it can lose on
/// one risk after outward reinsurance, sitting in a `territory`. For a
/// catastrophe the whole net line is exposed to the zone's shared occurrence.
///
/// The line also carries what the premium-risk requirement reads beside the cat
/// exposure: the `net_premium` it brought in (net of expenses, what the
/// syndicate's capital was credited), which pays claims before capital does, and
/// its `attritional` exposure, the band of one insured asset it took a share of,
/// which a large single loss strikes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetLine {
    pub territory: Territory,
    pub net_limit: f64,
    pub net_premium: f64,
    pub attritional: Option<AttritionalLine>,
}

impl NetLine {
    /// A line with catastrophe exposure only: no premium, no attritional exposure.
    pub fn new(territory: Territory, net_limit: f64) -> Self {
        NetLine {
            territory,
            net_limit,
            net_premium: 0.0,
            attritional: None,
        }
    }

    /// The line with the premium it brought in, net of expenses.
    pub fn with_premium(self, net_premium: f64) -> Self {
        NetLine {
            net_premium,
            ..self
        }
    }

    /// The line with its attritional exposure.
    pub fn with_attritional(self, attritional: AttritionalLine) -> Self {
        NetLine {
            attritional: Some(attritional),
            ..self
        }
    }
}

/// A line's **attritional exposure**: a `share` of a `layer` over one insured
/// asset, identified by its index among the market's assets, so the tail
/// sample's draws for that asset strike it. `scale` is the syndicate's view of
/// the risk against the market attritional peril: its experience-updated
/// attritional loss cost for the risk over the industry benchmark (its own
/// book's credibility blend and the risk's loss-record modifier), the same view
/// it prices with. A believed strike has the peril's occurrence probability ×
/// `scale` (capped at certainty) and the peril's severity, as loss-proneness
/// scales the truth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttritionalLine {
    pub asset: usize,
    pub sum_insured: f64,
    pub layer: Layer,
    pub share: f64,
    pub scale: f64,
}

impl AttritionalLine {
    /// The line's loss in a believed year whose draws for its asset are
    /// `(occurrence, severity)` uniforms, under the market attritional `peril`.
    fn loss(&self, draw: (f64, f64), peril: &AttritionalPeril) -> f64 {
        let (occurrence, severity) = draw;
        let probability = (peril.occurrence_probability * self.scale).clamp(0.0, 1.0);
        if occurrence < probability {
            let gul = ground_up_loss(
                severity * 2.0 * peril.mean_damage_fraction,
                self.sum_insured,
            );
            self.share * self.layer.insured_loss(gul)
        } else {
            0.0
        }
    }
}

/// A syndicate's **net book**: the net retained lines it currently holds. The
/// object the portfolio tail measure is computed over.
#[derive(Debug, Clone, PartialEq)]
pub struct NetBook {
    pub lines: Vec<NetLine>,
}

impl NetBook {
    /// The distinct territories the book has exposure in, in first-seen order.
    pub fn zones(&self) -> Vec<Territory> {
        let mut zones: Vec<Territory> = Vec::new();
        for line in &self.lines {
            if !zones.contains(&line.territory) {
                zones.push(line.territory);
            }
        }
        zones
    }

    /// The total net retained exposure the book carries in one zone — the sum of
    /// its net lines there. A catastrophe's shared occurrence strikes this whole
    /// aggregate at once, so within-zone exposure adds.
    pub fn zone_exposure(&self, territory: Territory) -> f64 {
        self.lines
            .iter()
            .filter(|l| l.territory == territory)
            .map(|l| l.net_limit)
            .sum()
    }

    /// The premium the book carries, net of expenses: what pays its claims
    /// before capital does.
    pub fn net_premium(&self) -> f64 {
        self.lines.iter().map(|l| l.net_premium).sum()
    }
}

/// A **tail sample**: one draw of `trials` believed catastrophe years from a
/// syndicate's own [`CatModel`], held as the damage fractions of the occurrences
/// striking each zone in each believed year.
///
/// It is the substrate every model-anchored Monte-Carlo read in the model shares —
/// the portfolio tail measure, the marginal capital a layer consumes, the
/// catastrophe ELF, the expected reinstatement credit. All four consume exactly
/// the same draws (a Poisson count of occurrences per zone per year, each with a
/// Pareto damage fraction); what differs is only the arithmetic they do on them.
/// Drawing those years **once** and reading every quote off them is what makes a
/// trial count that can actually resolve a 1-in-200 affordable.
///
/// The sample is deliberately **exposure-free**: a damage fraction is a property
/// of the believed event, not of the book it strikes, so one sample serves a
/// syndicate's whole year — every band, every candidate line, and the book as it
/// grows. That is [common random numbers](https://en.wikipedia.org/wiki/Variance_reduction):
/// the syndicates competing for a band are compared on the *same* simulated
/// futures rather than on independently-drawn ones, so the noise that matters —
/// the noise in the *comparison* — cancels instead of merely averaging down.
///
/// Zones are addressed by [`Territory`], so nothing depends on the order a book
/// happens to list its zones in, and a zone the sample was not drawn over
/// contributes no believed loss.
///
/// The sample may also carry **believed attritional years** ([`AttritionalYears`]),
/// read with the catastrophe years so the portfolio tail measure is premium
/// risk: each believed year's catastrophe and attritional losses together, less
/// the premium the book carries, with the return-period quantile taken of that
/// joint loss.
#[derive(Debug, Clone, PartialEq)]
pub struct TailSample {
    zones: Vec<Territory>,
    trials: usize,
    /// Start offset into `events` for each `(trial, zone)` cell, in trial-major
    /// zone-minor order, with a final sentinel: cell `(t, z)` occupies
    /// `events[offsets[t * zones + z] .. offsets[t * zones + z + 1]]`.
    offsets: Vec<usize>,
    /// The believed occurrences' damage fractions, concatenated in cell order.
    events: Vec<f64>,
    /// Each cell's total believed damage fraction, in the same order as
    /// `offsets`. The portfolio tail measure is linear in exposure, so it reads
    /// only these totals; the per-occurrence detail in `events` is needed just by
    /// the layered reads, which are not.
    totals: Vec<f64>,
    /// The believed years carrying any occurrence at all, and the ones carrying an
    /// occurrence in each zone. A quiet believed year contributes nothing to any of
    /// the reads — a zero loss never displaces anything from the far tail and adds
    /// nothing to a mean — so the reads walk these rather than the whole sample. At
    /// the frequencies a cat model runs at most believed years are quiet, and
    /// skipping them is much of what makes the sample cheap enough to read per quote.
    active: Vec<u32>,
    active_in: Vec<Vec<u32>>,
    /// The believed attritional years: for each believed year and each of the
    /// market's `assets`, the `(occurrence, severity)` uniforms that say whether
    /// the asset is struck and how hard, in trial-major asset-minor order. They
    /// are exposure-free, as the cat draws are: a line reads its asset's draws
    /// through the market attritional `peril` and its own view of the risk (see
    /// [`AttritionalLine`]). Empty when the sample carries no attritional draws.
    assets: usize,
    attritional: std::sync::Arc<Vec<(f64, f64)>>,
    peril: Option<AttritionalPeril>,
    memo: AttritionalMemo,
}

/// **Believed attritional years**, exposure-free: for each of `trials` believed
/// years and each of the market's `assets`, the `(occurrence, severity)`
/// uniforms that say whether the asset is struck and how hard, trial-major
/// asset-minor. A [`TailSample`] reads them under the market attritional peril
/// and each line's view of its risk (see [`AttritionalLine`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AttritionalYears {
    trials: usize,
    assets: usize,
    draws: std::sync::Arc<Vec<(f64, f64)>>,
}

impl AttritionalYears {
    /// Draw `trials` believed years over `assets` from `rng`, two uniforms per
    /// asset per year (the order [`AttritionalPeril::strike`] consumes them in).
    pub fn draw(trials: usize, assets: usize, rng: &mut Rng) -> Self {
        let draws = (0..trials * assets)
            .map(|_| {
                let occurrence = rng.uniform();
                let severity = rng.uniform();
                (occurrence, severity)
            })
            .collect();
        AttritionalYears {
            trials,
            assets,
            draws: std::sync::Arc::new(draws),
        }
    }
}

/// The believed years' attritional losses over the lines a sample last read, so
/// that a book growing a line at a time through the year (as a syndicate's does
/// while it quotes) costs one pass over the believed years per line added, not
/// one per line held at every read. A cache only: two samples holding the same
/// believed years are equal whatever each has cached.
#[derive(Debug, Clone, Default)]
struct AttritionalMemo(std::cell::RefCell<(Vec<AttritionalLine>, Vec<f64>)>);

impl PartialEq for AttritionalMemo {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl TailSample {
    /// Each believed year's attritional loss over a book's `lines`, extending
    /// the memo when the lines it holds are where `lines` starts.
    fn book_attritional(&self, lines: &[AttritionalLine]) -> Vec<f64> {
        let mut memo = self.memo.0.borrow_mut();
        let (seen, per_trial) = &mut *memo;
        let extends = seen.len() <= lines.len()
            && seen[..] == lines[..seen.len()]
            && per_trial.len() == self.trials;
        if !extends {
            seen.clear();
            *per_trial = vec![0.0; self.trials];
        }
        for line in &lines[seen.len()..] {
            for (t, loss) in per_trial.iter_mut().enumerate() {
                *loss += self.attritional_loss(t, std::slice::from_ref(line));
            }
        }
        seen.extend_from_slice(&lines[seen.len()..]);
        per_trial.clone()
    }

    /// [`draw`](Self::draw), followed by the believed attritional years off the
    /// same stream (see [`with_attritional`](Self::with_attritional)).
    pub fn draw_with_attritional(
        model: &CatModel,
        zones: &[Territory],
        peril: &AttritionalPeril,
        assets: usize,
        trials: usize,
        rng: &mut Rng,
    ) -> Self {
        Self::draw(model, zones, trials, rng).with_attritional(peril, assets, rng)
    }

    /// The sample with the believed attritional years added: for each of its
    /// believed years, whether each of the market's `assets` is struck and how
    /// hard, drawn from `rng` trial-major asset-minor, two uniforms each (the
    /// order [`AttritionalPeril::strike`] consumes them in), and read under the
    /// attritional `peril`'s shape.
    pub fn with_attritional(self, peril: &AttritionalPeril, assets: usize, rng: &mut Rng) -> Self {
        let draws = AttritionalYears::draw(self.trials, assets, rng);
        self.with_attritional_years(peril, &draws)
    }

    /// The sample with believed attritional years already drawn: the first of
    /// `years`' believed years, one per believed year of the sample. Drawn once
    /// for the market's year and read by every syndicate's samples, they are the
    /// same futures for every syndicate, as common random numbers, and a
    /// syndicate's view of each risk is what differs between them.
    pub fn with_attritional_years(
        mut self,
        peril: &AttritionalPeril,
        years: &AttritionalYears,
    ) -> Self {
        assert!(
            years.trials >= self.trials,
            "{} believed attritional years for a sample of {}",
            years.trials,
            self.trials
        );
        self.attritional = std::sync::Arc::clone(&years.draws);
        self.assets = years.assets;
        self.peril = Some(*peril);
        self
    }

    /// The believed year's attritional loss over `lines`: each line reads its
    /// own asset's draws. A line on an asset the sample was not drawn over
    /// contributes nothing.
    fn attritional_loss(&self, trial: usize, lines: &[AttritionalLine]) -> f64 {
        let Some(peril) = self.peril.as_ref() else {
            return 0.0;
        };
        let row = trial * self.assets;
        lines
            .iter()
            .filter(|l| l.asset < self.assets)
            .map(|l| l.loss(self.attritional[row + l.asset], peril))
            .sum()
    }

    /// The book's gross loss in believed year `trial`: its catastrophe loss and
    /// its attritional loss together, before premium and any treaty.
    pub fn believed_loss(&self, book: &NetBook, trial: usize) -> f64 {
        let columns = self.columns_of(&book.zones(), book);
        self.aggregate(trial, &columns) + self.attritional_loss(trial, &attritional_lines(book))
    }

    /// Whether any of `lines` can be struck by this sample's attritional draws.
    fn reads_attritional(&self, lines: &[AttritionalLine]) -> bool {
        self.peril.is_some() && lines.iter().any(|l| l.asset < self.assets)
    }

    /// Draw `trials` believed years over `zones` from a syndicate's own cat model.
    ///
    /// The draw order — trial-major, zone-minor, a Poisson count then that many
    /// Pareto damage fractions — is exactly the order the inline Monte-Carlos
    /// consumed before this type existed, so a sample drawn from a stream and a
    /// measure read inline off the same stream see the identical believed years.
    pub fn draw(model: &CatModel, zones: &[Territory], trials: usize, rng: &mut Rng) -> Self {
        let mut offsets = Vec::with_capacity(trials * zones.len() + 1);
        let mut events = Vec::new();
        for _ in 0..trials {
            for _ in zones {
                offsets.push(events.len());
                let count = model.annual_event_count(rng);
                for _ in 0..count {
                    events.push(model.draw_damage_fraction(rng));
                }
            }
        }
        offsets.push(events.len());
        Self::from_cells(zones, trials, offsets, events)
    }

    /// A sample holding the believed years given, not drawn: `cat_years[t][z]`
    /// the damage fractions striking `zones[z]` in believed year `t`, and
    /// `attritional_years[t][a]` the `(occurrence, severity)` uniforms for asset
    /// `a` in it, read under `peril`. For constructing a sample whose worst years
    /// are known.
    pub fn from_years(
        zones: &[Territory],
        cat_years: Vec<Vec<Vec<f64>>>,
        peril: &AttritionalPeril,
        attritional_years: Vec<Vec<(f64, f64)>>,
    ) -> Self {
        let trials = cat_years.len();
        assert_eq!(
            attritional_years.len(),
            trials,
            "one attritional row per year"
        );
        let mut offsets = Vec::with_capacity(trials * zones.len() + 1);
        let mut events = Vec::new();
        for year in &cat_years {
            assert_eq!(year.len(), zones.len(), "one cell per zone");
            for cell in year {
                offsets.push(events.len());
                events.extend(cell);
            }
        }
        offsets.push(events.len());
        let mut sample = Self::from_cells(zones, trials, offsets, events);
        sample.assets = attritional_years.first().map_or(0, Vec::len);
        assert!(
            attritional_years.iter().all(|r| r.len() == sample.assets),
            "one draw per asset in every year"
        );
        sample.attritional = std::sync::Arc::new(attritional_years.into_iter().flatten().collect());
        sample.peril = Some(*peril);
        sample
    }

    /// The sample over cells already laid out (see the fields), with the totals
    /// and active years the reads walk derived from them.
    fn from_cells(
        zones: &[Territory],
        trials: usize,
        offsets: Vec<usize>,
        events: Vec<f64>,
    ) -> Self {
        let totals: Vec<f64> = offsets
            .windows(2)
            .map(|w| events[w[0]..w[1]].iter().sum())
            .collect();
        let mut active: Vec<u32> = Vec::new();
        let mut active_in: Vec<Vec<u32>> = vec![Vec::new(); zones.len()];
        for trial in 0..trials {
            let row = trial * zones.len();
            let mut any = false;
            for (z, column) in active_in.iter_mut().enumerate() {
                if offsets[row + z + 1] > offsets[row + z] {
                    column.push(trial as u32);
                    any = true;
                }
            }
            if any {
                active.push(trial as u32);
            }
        }
        TailSample {
            zones: zones.to_vec(),
            trials,
            offsets,
            events,
            totals,
            active,
            active_in,
            assets: 0,
            attritional: std::sync::Arc::new(Vec::new()),
            peril: None,
            memo: AttritionalMemo::default(),
        }
    }

    /// How many believed years the sample holds.
    pub fn trials(&self) -> usize {
        self.trials
    }

    /// The zones the sample was drawn over.
    pub fn zones(&self) -> &[Territory] {
        &self.zones
    }

    /// Which column of the sample a territory occupies, if it was drawn over.
    fn column(&self, zone: Territory) -> Option<usize> {
        self.zones.iter().position(|&t| t == zone)
    }

    /// The damage fractions of the occurrences striking sample column `column` in
    /// believed year `trial`.
    fn year(&self, trial: usize, column: usize) -> &[f64] {
        let cell = trial * self.zones.len() + column;
        &self.events[self.offsets[cell]..self.offsets[cell + 1]]
    }

    /// The believed year's aggregate portfolio loss over a book, given each of its
    /// zones as a `(sample column, net exposure)` pair: within a zone the year's
    /// occurrences each strike the whole zone aggregate and the losses add; across
    /// zones they simply sum, the diversification being carried by the zones'
    /// independent draws. A zone the sample was not drawn over contributes nothing.
    fn aggregate(&self, trial: usize, columns: &[(usize, f64)]) -> f64 {
        let row = trial * self.zones.len();
        columns
            .iter()
            .map(|&(column, exposure)| self.totals[row + column] * exposure)
            .sum()
    }

    /// A book's zones as `(sample column, net exposure)` pairs, resolved once so
    /// the per-trial loop does no territory lookups.
    fn columns_of(&self, zones: &[Territory], book: &NetBook) -> Vec<(usize, f64)> {
        zones
            .iter()
            .filter_map(|&z| self.column(z).map(|c| (c, book.zone_exposure(z))))
            .collect()
    }

    /// The portfolio tail measure over `book` **with `candidate` added to it** —
    /// what the cat-aggregate limit tests. Read without materialising the
    /// post-addition book: a net line only adds to its own zone's aggregate.
    pub fn net_portfolio_tail_loss_with(
        &self,
        book: &NetBook,
        candidate: NetLine,
        treaty: Option<&Layer>,
        return_period: f64,
    ) -> f64 {
        let mut zones = book.zones();
        if !zones.contains(&candidate.territory) {
            zones.push(candidate.territory);
        }
        if self.trials == 0 {
            return 0.0;
        }
        let mut columns = self.columns_of(&zones, book);
        if let Some(candidate_column) = self.column(candidate.territory) {
            for entry in columns.iter_mut() {
                if entry.0 == candidate_column {
                    entry.1 += candidate.net_limit;
                }
            }
        }
        let extra: Vec<AttritionalLine> = candidate.attritional.into_iter().collect();
        let loss = self.quantile_over(
            &columns,
            &attritional_lines(book),
            &extra,
            treaty,
            return_period,
        );
        net_of_premium(loss, book.net_premium() + candidate.net_premium)
    }

    /// The return-period quantile of the believed years' aggregate loss over a
    /// book already resolved to `(sample column, net exposure)` pairs for its
    /// catastrophe exposure and to its attritional lines (the `book`'s, and any
    /// `extra` beside them): each believed year's catastrophe and attritional
    /// losses together, ceded through the `treaty`, so the quantile is of the
    /// year's combined loss, never a sum of tails.
    fn quantile_over(
        &self,
        columns: &[(usize, f64)],
        book: &[AttritionalLine],
        extra: &[AttritionalLine],
        treaty: Option<&Layer>,
        return_period: f64,
    ) -> f64 {
        let mut rank = TailRank::new(self.trials, return_period);
        // A quiet believed year has no catastrophe loss, but an attritional
        // strike can still land in it: with attritional lines in view every
        // year is read.
        if self.reads_attritional(book) || self.reads_attritional(extra) {
            let on_book = self.book_attritional(book);
            for (t, attritional) in on_book.into_iter().enumerate() {
                let gross =
                    self.aggregate(t, columns) + attritional + self.attritional_loss(t, extra);
                rank.observe(ceded(gross, treaty));
            }
        } else {
            for &t in &self.active {
                rank.observe(ceded(self.aggregate(t as usize, columns), treaty));
            }
        }
        rank.value()
    }

    /// The **portfolio tail measure** read off this sample — see
    /// [`net_portfolio_tail_loss`], of which this is the estimator.
    pub fn net_portfolio_tail_loss(
        &self,
        book: &NetBook,
        treaty: Option<&Layer>,
        return_period: f64,
    ) -> f64 {
        let zones = book.zones();
        if zones.is_empty() || self.trials == 0 {
            return 0.0;
        }
        let loss = self.quantile_over(
            &self.columns_of(&zones, book),
            &attritional_lines(book),
            &[],
            treaty,
            return_period,
        );
        net_of_premium(loss, book.net_premium())
    }

    /// The **marginal capital** a layer consumes, read off this sample — see
    /// [`marginal_capital`], of which this is the estimator. With and without the
    /// candidate are read off the same believed years, so the difference is the
    /// layer's contribution and not Monte-Carlo noise.
    ///
    /// Both sides are the premium-risk measure: each believed year's catastrophe
    /// and attritional losses together, less the premium the book carries. The
    /// layer's own attritional exposure is its whole band over its
    /// [`asset`](LayerExposure::asset), struck at the market peril scaled by
    /// `attritional_scale`, the syndicate's view of the risk (see
    /// [`AttritionalLine`]). The layer's own premium is not netted: it is what
    /// the loading is part of, so it is not known when the capital is read.
    pub fn marginal_capital(
        &self,
        book: &NetBook,
        risk: &LayerExposure,
        attritional_scale: f64,
        return_period: f64,
    ) -> f64 {
        if self.trials == 0 {
            return 0.0;
        }
        let mut zones = book.zones();
        if !zones.contains(&risk.territory) {
            zones.push(risk.territory);
        }
        let columns = self.columns_of(&zones, book);
        let candidate = self.column(risk.territory);
        let book_lines = attritional_lines(book);
        let layer_line = risk.asset.map(|asset| AttritionalLine {
            asset,
            sum_insured: risk.exposure,
            layer: risk.layer,
            share: 1.0,
            scale: attritional_scale,
        });
        let layer_lines: Vec<AttritionalLine> = layer_line.into_iter().collect();
        // Both books are read off the SAME believed years — common random numbers
        // within the one measure, so the difference is the layer's contribution
        // and not the gap between two independent simulations.
        let mut base = TailRank::new(self.trials, return_period);
        let mut with_layer = TailRank::new(self.trials, return_period);
        let mut observe = |t: usize, on_book: f64| {
            let flat = self.aggregate(t, &columns) + on_book;
            let layered: f64 = match candidate {
                Some(c) => self
                    .year(t, c)
                    .iter()
                    .map(|&d| risk.layer.insured_loss(d * risk.exposure))
                    .sum(),
                None => 0.0,
            } + self.attritional_loss(t, &layer_lines);
            base.observe(flat);
            with_layer.observe(flat + layered);
        };
        if self.reads_attritional(&book_lines) || self.reads_attritional(&layer_lines) {
            let on_book = self.book_attritional(&book_lines);
            for (t, attritional) in on_book.into_iter().enumerate() {
                observe(t, attritional);
            }
        } else {
            self.active.iter().for_each(|&t| observe(t as usize, 0.0));
        }
        let premium = book.net_premium();
        (net_of_premium(with_layer.value(), premium) - net_of_premium(base.value(), premium))
            .max(0.0)
    }

    /// The **catastrophe ELF** for a layer over an `exposure` in `territory`, read
    /// off this sample — see [`catastrophe_elf`], of which this is the estimator.
    pub fn catastrophe_elf(&self, layer: &Layer, exposure: f64, territory: Territory) -> f64 {
        if self.trials == 0 {
            return 0.0;
        }
        let Some(column) = self.column(territory) else {
            return 0.0;
        };
        let total: f64 = self.active_in[column]
            .iter()
            .map(|&t| {
                self.year(t as usize, column)
                    .iter()
                    .map(|&d| layer.insured_loss(d * exposure))
                    .sum::<f64>()
            })
            .sum();
        total / self.trials as f64
    }

    /// The **expected reinstatement fraction** for a layer, read off this sample —
    /// see [`expected_reinstatement_fraction`], of which this is the estimator.
    pub fn expected_reinstatement_fraction(
        &self,
        layer: &Layer,
        exposure: f64,
        terms: &ReinstatementTerms,
        territory: Territory,
    ) -> f64 {
        if self.trials == 0 || terms.count == 0 || layer.limit <= 0.0 {
            return 0.0;
        }
        let Some(column) = self.column(territory) else {
            return 0.0;
        };
        let aggregate = (1.0 + terms.count as f64) * layer.limit;
        // The loss paid above the free original limit is what reinstatements
        // restore, capped at the aggregate cover — nil in a quiet believed year.
        let total: f64 = self.active_in[column]
            .iter()
            .map(|&t| {
                let annual_loss: f64 = self
                    .year(t as usize, column)
                    .iter()
                    .map(|&d| layer.insured_loss(d * exposure))
                    .sum();
                (annual_loss.min(aggregate) - layer.limit).max(0.0)
            })
            .sum();
        (total / self.trials as f64) / layer.limit
    }
}

/// A believed year's gross loss ceded through the `treaty`, if any.
fn ceded(gross: f64, treaty: Option<&Layer>) -> f64 {
    match treaty {
        Some(layer) => gross - layer.insured_loss(gross),
        None => gross,
    }
}

/// The attritional exposure of a book's lines.
fn attritional_lines(book: &NetBook) -> Vec<AttritionalLine> {
    book.lines.iter().filter_map(|l| l.attritional).collect()
}

/// A return-period loss less the premium that pays claims before capital does:
/// the **net underwriting loss**. Premium is the same in every believed year, so
/// the quantile of the year's loss less premium is the quantile of the loss,
/// less premium. A book whose premium covers its tail needs no capital for it,
/// never a negative amount.
fn net_of_premium(loss: f64, net_premium: f64) -> f64 {
    (loss - net_premium).max(0.0)
}

/// The believed catastrophe years a syndicate underwrites one year off: a
/// [`TailSample`] for its exposure limits and one for its pricing, each drawn at
/// the trial count its own genome asks for. Both are drawn once at renewal and
/// read by every quote the syndicate makes that year.
#[derive(Debug, Clone, PartialEq)]
struct YearBeliefs {
    exposure: TailSample,
    pricing: TailSample,
}

impl YearBeliefs {
    /// Both samples, each with the believed attritional years of the market's
    /// `assets` under its attritional `peril`: the requirement and the marginal
    /// capital the loading charges for both read premium risk.
    /// The cat years come off `rng`; the attritional years, if any, are the
    /// market's, drawn once for the year and read under its `peril`.
    fn draw(
        genome: &SyndicateGenome,
        zones: &[Territory],
        attritional: Option<(&AttritionalPeril, &AttritionalYears)>,
        rng: &mut Rng,
    ) -> Self {
        let model = &genome.cat_model;
        let exposure = TailSample::draw(model, zones, genome.exposure.tail_trials, rng);
        let pricing = TailSample::draw(model, zones, genome.pricing.tail_trials, rng);
        match attritional {
            Some((peril, years)) => YearBeliefs {
                exposure: exposure.with_attritional_years(peril, years),
                pricing: pricing.with_attritional_years(peril, years),
            },
            None => YearBeliefs { exposure, pricing },
        }
    }
}

/// The syndicate's **portfolio tail measure** read on catastrophe alone: its
/// estimate of the net aggregate catastrophe loss at a chosen `return_period`
/// (e.g. 200 for 1-in-200) over its current net `book`, less the premium the book
/// carries, computed from its OWN [`CatModel`] belief — never the true process —
/// and accounting for **zone correlation**. The measure the requirement reads is
/// premium risk, with attritional losses beside the catastrophes: that is the
/// same read off a sample carrying believed attritional years (see
/// [`TailSample::draw_with_attritional`]).
///
/// Within a zone a catastrophe is one shared occurrence, so the year's events
/// each strike the zone's whole aggregate exposure and the losses **add**; across
/// zones the cat processes are independent, so their losses **diversify**. The
/// measure Monte-Carlo simulates `trials` independent years (each zone drawing
/// its own believed events) and returns the `1 − 1/return_period` quantile of the
/// aggregate net loss. Deterministic given a seeded `rng`.
pub fn portfolio_tail_loss(
    book: &NetBook,
    model: &CatModel,
    return_period: f64,
    trials: usize,
    rng: &mut Rng,
) -> f64 {
    net_portfolio_tail_loss(book, model, None, return_period, trials, rng)
}

/// The portfolio tail measure read **net of outward reinsurance**: identical to
/// [`portfolio_tail_loss`], except that each simulated year's aggregate portfolio
/// loss is ceded through the `treaty` layer before the return-period quantile is
/// taken. `None` is the gross measure, draw for draw.
///
/// The cession must happen **inside** the simulation, not to the gross quantile:
/// a treaty is a layer on the *aggregate*, so which years it bites in — and where
/// its limit exhausts — is a property of the whole simulated distribution.
/// Structural commitment #1 lives here: the exposure limits bind on this net
/// figure, so a primary's headroom, its lines, and its pricing all reflect what it
/// actually retains — and lose that relief the moment a reinsurer stops paying.
pub fn net_portfolio_tail_loss(
    book: &NetBook,
    model: &CatModel,
    treaty: Option<&Layer>,
    return_period: f64,
    trials: usize,
    rng: &mut Rng,
) -> f64 {
    let zones = book.zones();
    if zones.is_empty() || trials == 0 {
        return 0.0;
    }
    // Draw the believed years, then read the measure off them. Splitting the draw
    // from the read is what lets a caller that prices many quotes against one
    // year's beliefs draw ONCE (see [`TailSample`]); reading a single measure off
    // its own fresh draw is the same computation, draw for draw.
    TailSample::draw(model, &zones, trials, rng).net_portfolio_tail_loss(
        book,
        treaty,
        return_period,
    )
}

/// An **outward reinsurance treaty**: an excess-of-loss layer on a *primary's
/// aggregate portfolio loss*, subscribed by a panel of reinsurers. There is no
/// bespoke reinsurance contract type — the treaty reuses the substrate's [`Layer`]
/// (attachment, limit) and [`Panel`] (several liability, pro-rata shares) exactly
/// as an inwards placement does; the only difference is what the layer sits over.
///
/// Reinsurers are **shared**: the same reinsurer id appears on many primaries'
/// panels, which is what makes one reinsurer's failure a correlated shock across
/// primaries rather than a private one.
#[derive(Debug, Clone, PartialEq)]
pub struct ReinsuranceTreaty {
    /// The layer the treaty covers, sitting over the primary's aggregate loss:
    /// `attachment` is the primary's retention, `limit` the cover above it.
    pub layer: Layer,
    /// The reinsurer panel, indexed into the market's reinsurer capital roster.
    pub panel: Panel,
}

/// How a primary **structures and places** its outward programme each year: the
/// retention and cover it buys, expressed as fractions of its own *current
/// capital*, and how wide a reinsurer panel it spreads the treaty over.
///
/// Sizing off capital rather than off the book is what keeps the placement free of
/// circularity — the programme is bought at renewal, before the year's business is
/// written, and the exposure limits then bind on the net figure the treaty creates.
/// It also means a capital-depleted primary buys a *smaller* treaty, so a cat that
/// hurts primaries and reinsurers together tightens both sides at once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReinsuranceProgramme {
    /// The primary's retention as a fraction of its capital — the treaty's attachment.
    pub retention_fraction: f64,
    /// The cover bought above the retention, as a fraction of capital — the limit.
    pub limit_fraction: f64,
    /// How many reinsurers the treaty is spread across. A wider panel diversifies
    /// counterparty risk; because the pool of reinsurers is small and **shared**,
    /// it also couples primaries together more tightly.
    pub panel_size: usize,
    /// The share of the treaty each subscribing reinsurer takes.
    pub reinsurer_line: f64,
}

/// What a treaty actually delivered against a primary's aggregate loss: the
/// amount the reinsurers **paid**, and the **shortfall** they could not.
///
/// The shortfall is how a reinsurer's failure reaches its cedents. It is a
/// deliberately different path from primary insolvency, where the
/// [`CentralFund`] meets the shortfall: a reinsurer is not a Lloyd's member
/// here, so its failure is outside the fund and the shortfall falls back on the
/// **ceding primary**, which had already booked the recovery as part of its net
/// retention.
#[derive(Debug, Clone, PartialEq)]
pub struct TreatyRecovery {
    /// The recovery actually paid by the reinsurer panel and credited to the primary.
    pub recovered: f64,
    /// The part of the due recovery the panel could not fund — the primary retains it.
    pub shortfall: f64,
    /// What each panel member paid and failed to pay, in panel order — the same
    /// per-member [`Settlement`] an inwards panel produces, so a reinsurer's own
    /// loss tally is built from the substrate's settlements exactly as a primary's is.
    pub settlements: Vec<Settlement>,
}

impl ReinsuranceTreaty {
    /// The recovery **due** under the treaty for an aggregate portfolio loss:
    /// the layer's insured loss on that aggregate, pro-rated by the placed
    /// portion of the panel (an unplaced sliver is retained, exactly as on an
    /// inwards layer).
    pub fn recovery_due(&self, aggregate_loss: f64) -> f64 {
        self.layer.insured_loss(aggregate_loss) * self.panel.placed_portion()
    }

    /// Settle the treaty against the reinsurer capital roster and report what was
    /// actually recovered. The panel settles **severally**, through the substrate's
    /// own zero floor: a reinsurer that cannot pay pays `min(share, capital)` and
    /// the remainder is a shortfall that stays with the ceding primary — it is
    /// never redistributed to the solvent co-reinsurers.
    pub fn recover(&self, aggregate_loss: f64, reinsurers: &mut [Syndicate]) -> TreatyRecovery {
        let due = self.layer.insured_loss(aggregate_loss);
        let settlements = self.panel.settle(due, reinsurers);
        TreatyRecovery {
            recovered: settlements.iter().map(|s| s.settled).sum(),
            shortfall: settlements.iter().map(|s| s.shortfall).sum(),
            settlements,
        }
    }
}

/// Why a syndicate **declined** a risk under its exposure limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclineReason {
    /// The syndicate has no loss-absorbing capital (it is in runoff).
    Insolvent,
    /// The net line exceeds the per-risk line limit (`line_fraction × capital`).
    PerRiskLine,
    /// Adding the risk would take the syndicate's capital requirement
    /// (`LLOYDS_UPLIFT × buffer ×` the post-addition return-period net loss)
    /// above its capital.
    CatAggregate,
}

/// A syndicate's quote-time underwriting decision under its exposure limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnderwritingDecision {
    Accept,
    Decline(DeclineReason),
}

/// **Lloyd's uplift**: a member holds its 1-in-200 SCR "to ultimate" plus 35%, its
/// economic capital assessment (§6 *Capital / solvency*). The domain's rule, the
/// same for every member: a constant, never jittered and never tuned.
pub const LLOYDS_UPLIFT: f64 = 1.35;

/// A syndicate's **exposure policy**: the calibration of its two capital-linked
/// limits, both recomputed from *current* capital at quote time. Because both
/// scale with capital, a post-cat drawdown tightens them together — the capacity
/// crunch and the hardening are two faces of one depletion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExposurePolicy {
    /// The return period the portfolio tail measure is read at (e.g. 200).
    pub return_period: f64,
    /// The syndicate's own **capital buffer** (≥ 1) on top of Lloyd's rule: it
    /// writes only while capital covers [`LLOYDS_UPLIFT`] × buffer × its
    /// return-period net loss (its [capital requirement](Self::capital_requirement)).
    /// A genome trait: Lloyd's sets the 1.35, the buffer is the syndicate's own
    /// aversion to running near it.
    pub buffer: f64,
    /// The fraction of capital a single net line may not exceed (per-risk line).
    pub line_fraction: f64,
    /// Monte-Carlo trials used to estimate the portfolio tail measure.
    pub tail_trials: usize,
}

impl ExposurePolicy {
    /// The syndicate's **capital requirement** on a book whose return-period net
    /// underwriting loss (its premium risk: catastrophe and attritional losses
    /// together, less the net premium the book carries) is `tail`:
    /// [`LLOYDS_UPLIFT`] × [`buffer`](Self::buffer) × `tail`. The one figure the
    /// writing limit and capacity headroom read, and the larger part of what the
    /// book needs wherever the per-risk line limit doesn't bind.
    pub fn capital_requirement(&self, tail: f64) -> f64 {
        LLOYDS_UPLIFT * self.buffer * tail
    }

    /// The capital requirement on `book` as it stands, read off believed years
    /// already drawn (see [`TailSample`]), net of the outward `treaty` if any.
    pub fn capital_requirement_from(
        &self,
        book: &NetBook,
        sample: &TailSample,
        treaty: Option<&Layer>,
    ) -> f64 {
        self.capital_requirement(sample.net_portfolio_tail_loss(book, treaty, self.return_period))
    }

    /// **What the book needs**: the capital both writing limits need for the
    /// syndicate to renew `book` as it stands, the larger of its
    /// [capital requirement](Self::capital_requirement_from) (the cat
    /// aggregate) and its largest net line over its
    /// [`line_fraction`](Self::line_fraction) (the per-risk line limit). The
    /// floor below which the syndicate neither distributes nor releases.
    pub fn what_the_book_needs_from(
        &self,
        book: &NetBook,
        sample: &TailSample,
        treaty: Option<&Layer>,
    ) -> f64 {
        self.what_the_book_needs(book, self.capital_requirement_from(book, sample, treaty))
    }

    /// [`what_the_book_needs_from`](Self::what_the_book_needs_from) given the
    /// `requirement` on `book` already read.
    pub fn what_the_book_needs(&self, book: &NetBook, requirement: f64) -> f64 {
        let largest_line = book.lines.iter().map(|l| l.net_limit).fold(0.0, f64::max);
        (largest_line / self.line_fraction).max(requirement)
    }

    /// Assess a candidate net line against the syndicate's limits, recomputed
    /// from its *current* capital and its OWN cat-model belief over its current
    /// net `book`. Declines an insolvent syndicate; declines a net line above the
    /// per-risk line limit; declines when the post-addition portfolio
    /// return-period net loss would exceed the coverable cat aggregate. Otherwise
    /// accepts. The substrate's true cat process is never consulted.
    pub fn assess(
        &self,
        syndicate: &Syndicate,
        book: &NetBook,
        model: &CatModel,
        candidate: NetLine,
        rng: &mut Rng,
    ) -> UnderwritingDecision {
        self.assess_net(syndicate, book, model, None, candidate, rng)
    }

    /// [`assess`](Self::assess) with the syndicate's outward reinsurance in view:
    /// the cat-aggregate test is read on the **net** portfolio tail measure, the
    /// primary's aggregate loss ceded through its `treaty` layer. Structural
    /// commitment #1 — the limits bind on net — is realised here, so buying cover
    /// genuinely buys writing capacity, and losing a reinsurer takes it back.
    /// The per-risk line limit is unchanged: it is a working-layer cap on the line
    /// itself, not an aggregate measure.
    pub fn assess_net(
        &self,
        syndicate: &Syndicate,
        book: &NetBook,
        model: &CatModel,
        treaty: Option<&Layer>,
        candidate: NetLine,
        rng: &mut Rng,
    ) -> UnderwritingDecision {
        if !syndicate.is_solvent() {
            return UnderwritingDecision::Decline(DeclineReason::Insolvent);
        }
        let capital = syndicate.capital();
        if candidate.net_limit > self.line_fraction * capital {
            return UnderwritingDecision::Decline(DeclineReason::PerRiskLine);
        }
        let mut post_addition = book.clone();
        post_addition.lines.push(candidate);
        let sample = TailSample::draw(model, &post_addition.zones(), self.tail_trials, rng);
        self.assess_from(syndicate, book, &sample, treaty, candidate)
    }

    /// [`assess_net`](Self::assess_net) read off believed years already drawn —
    /// see [`TailSample`]. This is where the cat-aggregate test actually lives;
    /// the `rng`-taking forms above draw a sample of their own and delegate here.
    ///
    /// Reading every shortlisted syndicate's assessment off ONE sample per
    /// syndicate-year is what makes a trial count that can resolve the return
    /// period affordable, and it puts the syndicates competing for a band on the
    /// same simulated futures instead of independently-drawn ones. Zones are
    /// addressed by territory inside the sample, so nothing here depends on the
    /// order quotes happen to arrive in.
    pub fn assess_from(
        &self,
        syndicate: &Syndicate,
        book: &NetBook,
        sample: &TailSample,
        treaty: Option<&Layer>,
        candidate: NetLine,
    ) -> UnderwritingDecision {
        if !syndicate.is_solvent() {
            return UnderwritingDecision::Decline(DeclineReason::Insolvent);
        }
        let capital = syndicate.capital();
        if candidate.net_limit > self.line_fraction * capital {
            return UnderwritingDecision::Decline(DeclineReason::PerRiskLine);
        }
        let tail = sample.net_portfolio_tail_loss_with(book, candidate, treaty, self.return_period);
        if self.capital_requirement(tail) > capital {
            return UnderwritingDecision::Decline(DeclineReason::CatAggregate);
        }
        UnderwritingDecision::Accept
    }

    /// The syndicate's **capacity headroom**: the capital its book does not yet
    /// require, as a fraction of its capital, in `[0, 1]`. The consumed portion is
    /// the current book's [capital requirement](Self::capital_requirement) under
    /// the syndicate's own cat-model belief — the same figure the writing limit
    /// binds on in [`assess`](Self::assess), so the limit and the price read one
    /// figure. `1` is an idle book (abundant capital); `0` is a book at its
    /// requirement, or an insolvent syndicate with no capital at all.
    ///
    /// This is the local input the AvT multiplier's headroom channel reads (see
    /// [`headroom_target`]). Because the budget scales with *current* capital, a
    /// post-cat drawdown shrinks it — so a shared catastrophe collapses every
    /// exposed syndicate's headroom together, and their AvT targets harden in step.
    pub fn capacity_headroom(
        &self,
        syndicate: &Syndicate,
        book: &NetBook,
        model: &CatModel,
        rng: &mut Rng,
    ) -> f64 {
        self.capacity_headroom_net(syndicate, book, model, None, rng)
    }

    /// [`capacity_headroom`](Self::capacity_headroom) net of outward reinsurance:
    /// the consumed budget is the **net** portfolio tail measure. A treaty frees
    /// headroom, which softens the syndicate's AvT — and when a reinsurer fails
    /// and the cover goes, the headroom collapses and the ask hardens, with no
    /// cycle-phase variable anywhere in the path.
    pub fn capacity_headroom_net(
        &self,
        syndicate: &Syndicate,
        book: &NetBook,
        model: &CatModel,
        treaty: Option<&Layer>,
        rng: &mut Rng,
    ) -> f64 {
        if syndicate.capital() <= 0.0 {
            return 0.0; // no loss-absorbing capital → no capacity to write
        }
        let sample = TailSample::draw(model, &book.zones(), self.tail_trials, rng);
        self.capacity_headroom_from(syndicate, book, &sample, treaty)
    }

    /// [`capacity_headroom_net`](Self::capacity_headroom_net) read off believed
    /// years already drawn — see [`TailSample`].
    pub fn capacity_headroom_from(
        &self,
        syndicate: &Syndicate,
        book: &NetBook,
        sample: &TailSample,
        treaty: Option<&Layer>,
    ) -> f64 {
        let capital = syndicate.capital();
        if capital <= 0.0 {
            return 0.0;
        }
        let requirement = self.capital_requirement_from(book, sample, treaty);
        ((capital - requirement) / capital).clamp(0.0, 1.0)
    }
}

/// The **Bühlmann-Straub credibility** weight `Z = n / (n + k)` placed on a
/// syndicate's own experience when blending it with an industry benchmark. `n`
/// is the volume (information content) of the syndicate's own experience —
/// exposure-years or claim count — and `k` is the per-syndicate credibility
/// parameter (the ratio of within-syndicate process variance to between-syndicate
/// variance of hypothetical means), part of the selectable genome. Credibility
/// is a function of *information content*, not elapsed time: a dense specialist
/// (large `n`) earns `Z` near 1 and trusts itself; a thin generalist (small `n`)
/// earns `Z` near 0 and leans on the benchmark. With `n = 0`, `Z = 0`.
pub fn credibility(n: f64, k: f64) -> f64 {
    let denominator = n + k;
    if denominator <= 0.0 {
        return 0.0;
    }
    n / denominator
}

/// The **attritional ELF** (expected loss cost) for the attritional component of
/// a layer: the syndicate's own realised **burning cost** blended with an
/// **industry benchmark** by Bühlmann-Straub [`credibility`],
/// `Z·own + (1 − Z)·benchmark`. Attritional losses are high-frequency, so a year
/// is informative and the estimate is **experience-updated** — the structural
/// opposite of the model-anchored catastrophe ELF. `n` is the volume of the
/// syndicate's own experience and `k` its per-syndicate credibility parameter.
pub fn attritional_elf(own_burning_cost: f64, benchmark: f64, n: f64, k: f64) -> f64 {
    let z = credibility(n, k);
    z * own_burning_cost + (1.0 - z) * benchmark
}

/// The unit being priced: a [`Layer`] sitting over an underlying net `exposure`
/// (the syndicate's net retained sum at risk for the risk) in a `territory`. A
/// catastrophe in the territory strikes the whole exposure as one shared
/// occurrence, and the layer bears `clamp(damage_fraction × exposure − attachment,
/// 0, limit)`. Both the catastrophe ELF and the marginal tail capital are read off
/// this.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerExposure {
    pub layer: Layer,
    pub exposure: f64,
    pub territory: Territory,
    /// The reinstatement terms the layer carries. [`ReinstatementTerms::none`] is a
    /// layer with no reinstatement cover; finite terms fold an expected
    /// reinstatement-premium credit into the quoted technical premium (see
    /// [`technical_premium`]).
    pub reinstatement: ReinstatementTerms,
    /// The **loss record** the broker presents with the submission: the risk's own
    /// history of realised attritional losses. It travels with the risk, so every
    /// syndicate quoting this layer prices off the same history — what differs
    /// between them is their credibility `k`, not their data.
    /// [`LossRecord::UNRATED`] is a risk the market has never seen, and a treaty,
    /// whose subject is a portfolio rather than an insured asset.
    pub loss_record: LossRecord,
    /// The insured asset under the layer, by its index among the market's
    /// assets: whose believed attritional draws strike it in the marginal capital
    /// it consumes. `None` for a treaty, whose subject is a portfolio, and for a
    /// layer read on its catastrophe exposure alone.
    pub asset: Option<usize>,
}

/// The **expected reinstatement fraction**: the model-anchored mean fraction of a
/// cat XoL layer's *original limit* that is reinstated in a believed year, over the
/// syndicate's own [`CatModel`]. Each believed year's events strike the whole
/// `exposure` as shared occurrences; their layered losses accumulate, and the
/// portion paid above the original limit (up to the aggregate `(1 + count) × limit`)
/// is what reinstatements restore. The fraction is `E[reinstated] / limit`.
///
/// It is **premium-independent** — a pure property of the layer, its terms, and the
/// belief — so it scales any base premium into the expected reinstatement income
/// the quoted price folds in. Like the cat ELF it is model-anchored, never
/// experience-updated, and deterministic given a seeded `rng`.
pub fn expected_reinstatement_fraction(
    layer: &Layer,
    exposure: f64,
    terms: &ReinstatementTerms,
    model: &CatModel,
    trials: usize,
    rng: &mut Rng,
) -> f64 {
    if trials == 0 || terms.count == 0 || layer.limit <= 0.0 {
        return 0.0;
    }
    let zone = Territory(0);
    TailSample::draw(model, &[zone], trials, rng)
        .expected_reinstatement_fraction(layer, exposure, terms, zone)
}

/// The **catastrophe ELF** (expected loss cost) for the catastrophe component of
/// a layer: the **model-anchored** expected annual cat loss to the layer over its
/// underlying `exposure`, estimated from the syndicate's own [`CatModel`] belief.
/// Each believed event's damage fraction strikes the whole exposure as one shared
/// occurrence (`gul = damage_fraction × exposure`), and that ground-up loss flows
/// up the layer ([`Layer::insured_loss`]); the ELF is the mean annual layered loss
/// over `trials` believed years.
///
/// It is **never experience-updated**: it consumes only the model (and a seeded
/// `rng`), so a run of benign, loss-free years cannot pull it down — a quiet
/// decade is a benign sample, not evidence the hazard fell. Higher layers are
/// reached only by larger believed events, so the cat ELF falls with attachment.
pub fn catastrophe_elf(
    layer: &Layer,
    exposure: f64,
    model: &CatModel,
    trials: usize,
    rng: &mut Rng,
) -> f64 {
    if trials == 0 {
        return 0.0;
    }
    let zone = Territory(0);
    TailSample::draw(model, &[zone], trials, rng).catastrophe_elf(layer, exposure, zone)
}

/// The **actuarial technical price** of a layer: its loss cost loaded for
/// expenses and profit by dividing by the **target loss ratio**,
/// `ATP = loss_cost / target_loss_ratio`. Division by a target loss ratio below
/// 1 is a **multiplicative** loading (`× 1 / target_loss_ratio > 1`), equivalent
/// to the expense form `gross = pure / (1 − expense_ratio)` with the target loss
/// ratio in the role of `1 − expense_ratio`. The multiplicative form self-funds
/// the loading; additive loading systematically underprices. The cost-of-capital
/// loading is added on top (see [`technical_premium`]).
pub fn actuarial_technical_price(loss_cost: f64, target_loss_ratio: f64) -> f64 {
    loss_cost / target_loss_ratio
}

/// The far-tail order statistic of a stream of simulated annual losses, read in
/// one pass. The `(1 − 1/R)` quantile of `n` believed years is the `m`-th LARGEST
/// of them, where `m = n − ceil(n·(1 − 1/R)) + 1` — two or three values for the
/// counts a market actually runs at. Keeping just those is what lets a quote read
/// its tail measure without materialising the whole sample, which is most of what
/// makes a trial count that resolves the return period affordable.
struct TailRank {
    /// How many of the largest values the order statistic needs.
    m: usize,
    /// Those values, ascending; the answer is the smallest of them.
    largest: Vec<f64>,
}

impl TailRank {
    fn new(trials: usize, return_period: f64) -> Self {
        if trials == 0 {
            return TailRank {
                m: 0,
                largest: Vec::new(),
            };
        }
        let rank = ((trials as f64) * (1.0 - 1.0 / return_period)).ceil() as usize;
        let index = rank.saturating_sub(1).min(trials - 1);
        let m = trials - index;
        TailRank {
            m,
            largest: Vec::with_capacity(m),
        }
    }

    fn observe(&mut self, value: f64) {
        if self.m == 0 {
            return;
        }
        if self.largest.len() < self.m {
            let at = self.largest.partition_point(|&v| v < value);
            self.largest.insert(at, value);
        } else if value > self.largest[0] {
            self.largest.remove(0);
            let at = self.largest.partition_point(|&v| v < value);
            self.largest.insert(at, value);
        }
    }

    /// The order statistic. Believed years never observed were quiet ones — a zero
    /// loss, smaller than anything held — so a short list means the rank falls
    /// among them.
    fn value(&self) -> f64 {
        if self.largest.len() < self.m {
            return 0.0;
        }
        self.largest.first().copied().unwrap_or(0.0)
    }
}

/// The **marginal capital** a layer consumes: its marginal contribution to the
/// syndicate's [`portfolio_tail_loss`] measure — the return-period net loss WITH
/// the `risk` (a [`LayerExposure`]) on the book minus WITHOUT it. The existing
/// `book` is the syndicate's current net retained lines, and the measure is
/// computed from the syndicate's own [`CatModel`] belief with zone correlation,
/// exactly as `portfolio_tail_loss`.
///
/// Both the with- and without-layer aggregates are read off the **same** believed
/// event draws (common random numbers, one simulation), so the difference is the
/// layer's clean marginal contribution rather than Monte-Carlo noise. The measure
/// is **layer-aware**: a higher attachment is penetrated only by larger believed
/// events, so an upper, cat-exposed layer that the tail does reach consumes
/// disproportionate tail capital per unit of limit while a remote layer the tail
/// never reaches consumes almost none. This is the capital the cost-of-capital
/// loading charges for (see [`technical_premium`]).
pub fn marginal_capital(
    book: &NetBook,
    risk: &LayerExposure,
    model: &CatModel,
    return_period: f64,
    trials: usize,
    rng: &mut Rng,
) -> f64 {
    if trials == 0 {
        return 0.0;
    }
    // The zones the simulation walks: the book's zones, plus the candidate's
    // territory if the book has no exposure there yet.
    let mut zones = book.zones();
    if !zones.contains(&risk.territory) {
        zones.push(risk.territory);
    }
    TailSample::draw(model, &zones, trials, rng).marginal_capital(book, risk, 1.0, return_period)
}

/// A syndicate's **own book experience** in the attritional class: the running
/// record of what it has actually written and what that book has actually burnt.
///
/// It is the private, per-syndicate counterpart of the risk's broker-presented
/// [`LossRecord`], and the two must not be confused. The loss record rates the
/// *risk* (P9) and is the same in every syndicate's hands. This rates the
/// *syndicate's confidence in itself* (P4): it is what a syndicate has seen, so
/// no two syndicates hold the same one, and it is what turns accumulated exposure
/// into credibility. Specialism is earned here.
///
/// Three running totals:
///
///   * `exposure_years` — layer-shares written, accumulated over the run. This is
///     the credibility volume `n`: a syndicate that has written nothing has none
///     and leans wholly on the benchmark.
///   * `expected` — what those shares were expected to burn attritionally at the
///     industry benchmark;
///   * `incurred` — what they actually burnt.
///
/// **Attritional only.** Catastrophe losses never enter it: a cat loss cost is
/// model-anchored, so a cat year — benign or brutal — must leave a syndicate's
/// burning cost exactly where it found it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BookExperience {
    exposure_years: f64,
    expected: f64,
    incurred: f64,
}

impl BookExperience {
    /// A syndicate that has written nothing: no volume, so [`credibility`] is
    /// zero and it prices wholly off the benchmark.
    pub const NONE: BookExperience = BookExperience {
        exposure_years: 0.0,
        expected: 0.0,
        incurred: 0.0,
    };

    /// Record a subscription written: the `share` of a layer taken, and what that
    /// share was expected to burn attritionally at the benchmark over the year.
    pub fn observe_written(&mut self, share: f64, expected_loss: f64) {
        self.exposure_years += share;
        self.expected += expected_loss;
    }

    /// Record an attritional loss the book actually took.
    pub fn observe_incurred(&mut self, loss: f64) {
        self.incurred += loss;
    }

    /// The credibility volume `n`: exposure-years accumulated in the class.
    pub fn volume(&self) -> f64 {
        self.exposure_years
    }

    /// How the book ran against the benchmark: realised over expected. `1.0` for a
    /// syndicate with no exposure base yet — it has nothing to say about itself.
    pub fn relativity(&self) -> f64 {
        if self.expected <= 0.0 {
            return 1.0;
        }
        self.incurred / self.expected
    }

    /// The [`AttritionalExperience`] this book presents against an industry
    /// `benchmark`: the benchmark scaled by how the book has actually run, the
    /// benchmark itself, and the accumulated volume the blend weights them by.
    pub fn against(&self, benchmark: f64) -> AttritionalExperience {
        AttritionalExperience {
            own_burning_cost: benchmark * self.relativity(),
            benchmark,
            volume: self.exposure_years,
        }
    }
}

/// A syndicate's realised **attritional experience** for a risk, the input to the
/// experience-updated attritional ELF: its own realised **burning cost**, the
/// **industry benchmark** burning cost, and the **volume** `n` of own experience
/// (exposure-years / claim count) that drives Bühlmann-Straub credibility.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttritionalExperience {
    pub own_burning_cost: f64,
    pub benchmark: f64,
    pub volume: f64,
}

/// The per-syndicate **pricing genome** parameters and pricing calibration that
/// build the technical premium. `hurdle_rate` (the cost-of-capital loading rate)
/// and `credibility_k` (the Bühlmann-Straub information-content parameter) are
/// selectable genome parameters that vary across the population (P12);
/// `target_loss_ratio` is pricing calibration; and `return_period` / `tail_trials`
/// configure the portfolio tail measure the cost-of-capital loading reads. They
/// live with the syndicate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PricingParams {
    pub hurdle_rate: f64,
    pub credibility_k: f64,
    pub target_loss_ratio: f64,
    /// The return period the marginal tail capital is read at (e.g. 200).
    pub return_period: f64,
    /// Monte-Carlo trials for the catastrophe ELF and the marginal tail capital.
    pub tail_trials: usize,
}

/// The decomposed **technical premium** (TP) for a layer — the rational price
/// floor, not the market price. Loss cost splits into an experience-updated
/// attritional ELF and a model-anchored catastrophe ELF; the actuarial technical
/// price loads loss cost multiplicatively by the target loss ratio; the
/// cost-of-capital loading is the hurdle rate on the marginal tail capital the
/// layer consumes; and the **expected reinstatement credit** folds the layer's
/// reinstatement terms into the quote.
/// `TP = ATP + cost_of_capital − expected_reinstatement_credit`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TechnicalPremium {
    pub attritional_elf: f64,
    pub catastrophe_elf: f64,
    pub loss_cost: f64,
    pub actuarial_technical_price: f64,
    pub marginal_capital: f64,
    pub cost_of_capital: f64,
    /// The expected reinstatement-premium income the layer's terms will earn,
    /// credited against the quoted price: `factor × E[reinstated_fraction] ×
    /// (ATP + cost_of_capital)`. Zero for a layer with no reinstatement. Because
    /// reinstatement premiums are extra income the layer collects when losses
    /// recur within the year, the quoted base price is lower the more reinstatement
    /// the layer carries — the quoted ROL incorporates the expected reinstatement
    /// cost rather than ignoring the terms.
    pub expected_reinstatement_credit: f64,
    pub technical_premium: f64,
}

/// Compute a syndicate's [`TechnicalPremium`] for a `risk` (a [`LayerExposure`]),
/// given its current net `book`, its own [`CatModel`] belief, its realised
/// attritional [`experience`](AttritionalExperience), and its [`PricingParams`].
/// The rational floor the market's actual premium oscillates around — computing
/// it encodes no market behaviour.
///
/// Loss cost = experience-updated [`attritional_elf`] + model-anchored
/// [`catastrophe_elf`]; the [`actuarial_technical_price`] loads it by the target
/// loss ratio; and the cost-of-capital loading is `hurdle_rate × marginal_capital`,
/// where [`marginal_capital`] is the layer's marginal contribution to the
/// portfolio tail measure. The tail measure's `return_period` and `tail_trials`
/// come from the params; the result is deterministic given a seeded `rng`.
pub fn technical_premium(
    risk: &LayerExposure,
    book: &NetBook,
    model: &CatModel,
    experience: &AttritionalExperience,
    params: &PricingParams,
    rng: &mut Rng,
) -> TechnicalPremium {
    // Two experience channels meet here and stay separate. The blend below is the
    // SYNDICATE's own book against an industry benchmark (P4) — how much it trusts
    // itself. The modifier is the RISK's own broker-presented record (P9) — how
    // much worse than the market mean this particular insured has burnt. One rates
    // the underwriter's confidence, the other rates the submission.
    let attritional = risk.loss_record.modifier(params.credibility_k)
        * attritional_elf(
            experience.own_burning_cost,
            experience.benchmark,
            experience.volume,
            params.credibility_k,
        );
    // Model-anchored, and deliberately outside the modifier: a cat loss cost is
    // never experience-updated, so no loss record moves it.
    let catastrophe = catastrophe_elf(&risk.layer, risk.exposure, model, params.tail_trials, rng);
    let marginal = marginal_capital(
        book,
        risk,
        model,
        params.return_period,
        params.tail_trials,
        rng,
    );
    let reinstatement_fraction = expected_reinstatement_fraction(
        &risk.layer,
        risk.exposure,
        &risk.reinstatement,
        model,
        params.tail_trials,
        rng,
    );
    compose_technical_premium(
        risk,
        params,
        attritional,
        catastrophe,
        marginal,
        reinstatement_fraction,
    )
}

/// A syndicate's **view of a risk's attritional hazard** against the market
/// attritional peril: its experience-updated attritional loss cost for the risk
/// over the industry benchmark, `modifier × (Z·relativity + 1 − Z)`. Its own
/// book's credibility blend (P4) and the risk's broker-presented loss record (P9)
/// both move it; a syndicate with no experience on an unrated risk holds the
/// market's view, 1. It is what the premium-risk measure scales a risk's
/// believed attritional strikes by (see [`AttritionalLine`]), so the requirement
/// reads the risk as the price does.
pub fn attritional_scale(
    loss_record: &LossRecord,
    experience: &AttritionalExperience,
    credibility_k: f64,
) -> f64 {
    let relativity = if experience.benchmark > 0.0 {
        experience.own_burning_cost / experience.benchmark
    } else {
        1.0
    };
    loss_record.modifier(credibility_k)
        * attritional_elf(relativity, 1.0, experience.volume, credibility_k)
}

/// [`technical_premium`] read off believed years already drawn — see
/// [`TailSample`]. The three model-anchored Monte-Carlo reads in a quote (the
/// catastrophe ELF, the marginal capital, the expected reinstatement credit) all
/// come off the SAME sample, so a syndicate prices its whole year against one
/// coherent set of simulated futures and the syndicates competing for a band are
/// compared on the same ones.
pub fn technical_premium_from(
    risk: &LayerExposure,
    book: &NetBook,
    sample: &TailSample,
    experience: &AttritionalExperience,
    params: &PricingParams,
) -> TechnicalPremium {
    let attritional = risk.loss_record.modifier(params.credibility_k)
        * attritional_elf(
            experience.own_burning_cost,
            experience.benchmark,
            experience.volume,
            params.credibility_k,
        );
    let catastrophe = sample.catastrophe_elf(&risk.layer, risk.exposure, risk.territory);
    // The capital the layer consumes is read under the same view of the risk the
    // attritional loss cost just priced it at.
    let scale = attritional_scale(&risk.loss_record, experience, params.credibility_k);
    let marginal = sample.marginal_capital(book, risk, scale, params.return_period);
    let reinstatement_fraction = sample.expected_reinstatement_fraction(
        &risk.layer,
        risk.exposure,
        &risk.reinstatement,
        risk.territory,
    );
    compose_technical_premium(
        risk,
        params,
        attritional,
        catastrophe,
        marginal,
        reinstatement_fraction,
    )
}

/// Assemble a [`TechnicalPremium`] from the four quantities a quote is built out
/// of — the experience-updated attritional ELF, the model-anchored catastrophe
/// ELF, the marginal capital the layer consumes, and the expected reinstatement
/// fraction. The composition is the pricing rule; where the three model-anchored
/// figures came from (a fresh draw or a reused [`TailSample`]) is not.
fn compose_technical_premium(
    risk: &LayerExposure,
    params: &PricingParams,
    attritional: f64,
    catastrophe: f64,
    marginal: f64,
    reinstatement_fraction: f64,
) -> TechnicalPremium {
    let loss_cost = attritional + catastrophe;
    let atp = actuarial_technical_price(loss_cost, params.target_loss_ratio);
    let cost_of_capital = params.hurdle_rate * marginal;
    // Fold the layer's reinstatement terms into the quote. The expected
    // reinstatement-premium income (a fraction of the base price, model-anchored
    // like the cat ELF) is collected when losses recur within the year, so it
    // credits the base price — a layer carrying reinstatements quotes below an
    // otherwise-identical layer that does not.
    let base_premium = atp + cost_of_capital;
    let expected_reinstatement_credit =
        risk.reinstatement.premium_loading(reinstatement_fraction) * base_premium;
    TechnicalPremium {
        attritional_elf: attritional,
        catastrophe_elf: catastrophe,
        loss_cost,
        actuarial_technical_price: atp,
        marginal_capital: marginal,
        cost_of_capital,
        expected_reinstatement_credit,
        technical_premium: (base_premium - expected_reinstatement_credit).max(0.0),
    }
}

/// A **broker**: a stateful intermediary agent that routes coverage requests to
/// syndicates. It holds a **relationship score per syndicate** (indexed by
/// [`SyndicateId`]) and a **broker-level update inertia** governing how slowly
/// those scores move at year-end. Several brokers coexist with heterogeneous
/// relationship portfolios, so different brokers favour different syndicates;
/// that heterogeneity is part of the network topology herding (P3) and
/// stickiness (P5) live on. Routing is relationship-driven — never price-driven.
#[derive(Debug, Clone, PartialEq)]
pub struct Broker {
    /// Relationship score per syndicate, indexed by `SyndicateId.0`. Higher is a
    /// stronger relationship. New entrants (and syndicates beyond the known
    /// roster) score zero — relationships are earned, not given.
    relationships: Vec<f64>,
    /// Year-end update inertia in `[0, 1]`: the weight kept on the old score when
    /// blending in the year's signal. High inertia → sticky relationships that
    /// trail the competitive landscape, which is where renewal stickiness (P5)
    /// emerges. A per-broker parameter, so brokers differ in loyalty.
    pub inertia: f64,
}

/// A syndicate's year's **relationship outcome** with a broker, the signal the
/// year-end relationship update reads. Trust is raised by competitive quoting
/// and winning placements (and sustained by staying solvent — paying claims
/// reliably) and eroded by declining business or, worst of all, going insolvent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RelationshipOutcome {
    /// The syndicate quoted competitively on the broker's business this year.
    pub quoted: bool,
    /// The syndicate won at least one placement from the broker this year.
    pub won: bool,
    /// The syndicate remained solvent (able to pay claims) through the year.
    pub solvent: bool,
}

impl RelationshipOutcome {
    /// The target the relationship score is nudged toward, in `[0, 1]`: insolvency
    /// is the strongest erosion (0); winning is the strongest reinforcement (1);
    /// quoting-but-losing is mildly positive (engaged but unsuccessful); a year
    /// with no engagement erodes toward zero.
    fn signal(&self) -> f64 {
        if !self.solvent {
            0.0
        } else if self.won {
            1.0
        } else if self.quoted {
            0.6
        } else {
            0.1
        }
    }
}

impl Broker {
    /// A broker with the given starting relationship scores and update inertia.
    pub fn new(relationships: Vec<f64>, inertia: f64) -> Self {
        Broker {
            relationships,
            inertia,
        }
    }

    /// The broker's relationship score with a syndicate. Syndicates beyond the
    /// known roster score zero (an unknown is a new relationship).
    pub fn relationship(&self, syndicate: SyndicateId) -> f64 {
        self.relationships.get(syndicate.0).copied().unwrap_or(0.0)
    }

    /// Update the broker's relationship with a syndicate at year-end from the
    /// year's [`RelationshipOutcome`], blending the old score toward the outcome's
    /// signal with the broker's inertia: `new = inertia·old + (1 − inertia)·signal`.
    /// High inertia makes the score trail the competitive landscape, which is
    /// where renewal stickiness (P5) emerges — the lag is the mechanism, not a
    /// hardcoded stickiness factor. Grows the roster if it sees a new syndicate.
    pub fn update_relationship(&mut self, syndicate: SyndicateId, outcome: RelationshipOutcome) {
        if syndicate.0 >= self.relationships.len() {
            self.relationships.resize(syndicate.0 + 1, 0.0);
        }
        let signal = outcome.signal();
        let old = self.relationships[syndicate.0];
        self.relationships[syndicate.0] = self.inertia * old + (1.0 - self.inertia) * signal;
    }

    /// A **relationship-weighted shortlist** of up to `size` of the `capable`
    /// syndicates (those already filtered for solvency, line, and zone), ordered
    /// **lead-first**: the lead is the strongest relationship on the shortlist,
    /// the rest are followers in descending relationship order.
    ///
    /// Selection is a weighted sample **without replacement**, each syndicate's
    /// inclusion weight rising with its relationship score. A small floor on the
    /// weight keeps new entrants (relationship zero) shortlisted *rarely but not
    /// never*, so they can build relationships over years — the relational half
    /// of the counter-cyclical entry lag (P6). Crucially, **price is not an
    /// input**: routing does relationship-driven shortlisting and lead
    /// designation only; which quote wins is the insured's separate clearing
    /// decision, so routing stickiness (P5) never entangles with price selection.
    pub fn shortlist(
        &self,
        capable: &[SyndicateId],
        size: usize,
        rng: &mut Rng,
    ) -> Vec<SyndicateId> {
        // A small floor relative to the strongest relationship: a zero-score
        // entrant keeps a slim, non-zero chance of inclusion against incumbents.
        let max_rel = capable
            .iter()
            .map(|&s| self.relationship(s))
            .fold(0.0_f64, f64::max);
        let floor = 0.01 * max_rel.max(1.0);

        let mut pool: Vec<(SyndicateId, f64)> = capable
            .iter()
            .map(|&s| (s, self.relationship(s) + floor))
            .collect();
        let mut chosen: Vec<SyndicateId> = Vec::new();
        while chosen.len() < size && !pool.is_empty() {
            let total: f64 = pool.iter().map(|(_, w)| w).sum();
            let mut target = rng.uniform() * total;
            let mut picked = pool.len() - 1;
            for (i, (_, w)) in pool.iter().enumerate() {
                target -= w;
                if target <= 0.0 {
                    picked = i;
                    break;
                }
            }
            chosen.push(pool.remove(picked).0);
        }
        // Order lead-first by relationship: the strongest credible relationship
        // leads, the rest follow.
        chosen.sort_by(|&a, &b| {
            self.relationship(b)
                .partial_cmp(&self.relationship(a))
                .expect("relationship scores are finite")
        });
        chosen
    }
}

/// The free-budget fraction treated as **normal** capacity utilisation, where the
/// headroom-implied AvT target is exactly `1` — the syndicate prices at the TP
/// floor the cycle oscillates around. Below it capacity is scarce (target above
/// `1`, holding out); above it capacity is abundant (target below `1`, undercutting
/// to win business). A market-level calibration constant, not a genome trait.
pub const NORMAL_HEADROOM: f64 = 0.5;

/// How far the headroom-implied AvT target swings away from `1` per unit of
/// headroom deviation from [`NORMAL_HEADROOM`]. Calibration — it sets the *shape*
/// of the target curve `AvT*(h)`; how fast a syndicate chases that target is its
/// own genome [`AvtParams::headroom_responsiveness`].
pub const HEADROOM_TARGET_SLOPE: f64 = 1.0;

/// The per-syndicate **AvT genome**: how a syndicate re-prices its ask around the
/// technical-premium floor. All three are selectable parameters market selection
/// acts on (P12) — a syndicate that chases share too hard runs soft and is punished
/// when the tail arrives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AvtParams {
    /// Relaxation rate in `[0, 1]`: the fraction of the gap to the headroom-implied
    /// target the AvT multiplier closes each year. Small → slow-moving, which is
    /// what gives the cycle its inertia.
    pub headroom_responsiveness: f64,
    /// Gain on the placement-feedback channel — how sharply AvT reacts to the gap
    /// between realised win-rate and the syndicate's share-appetite.
    pub feedback_responsiveness: f64,
    /// The **share-appetite**: the target win-rate the feedback loop homeostatically
    /// seeks. Winning more than this lifts AvT (giving margin back); winning less
    /// cuts it (to compete). An explicit, selectable target — never an implied 50%.
    pub share_appetite: f64,
}

/// The **headroom-implied AvT target** `AvT*(h)`: the level a syndicate's capacity
/// state alone says it should price at. Anchored so that normal headroom
/// ([`NORMAL_HEADROOM`]) targets exactly `1` (the TP floor); abundant headroom
/// (idle capital, low opportunity cost of writing) targets **below 1** to win
/// business, and scarce headroom targets **above 1** to hold out. Monotone
/// decreasing in headroom. This is the structural core of the cycle: a shared
/// catastrophe collapses every exposed syndicate's headroom at once, lifting their
/// targets above 1 together — market-wide hardening with no coordinator.
pub fn headroom_target(headroom: f64) -> f64 {
    1.0 + HEADROOM_TARGET_SLOPE * (NORMAL_HEADROOM - headroom)
}

/// The annual **AvT update**: a syndicate's slow-moving ask multiplier re-set once
/// a year at renewal from two purely local inputs, combined **additively**:
///
/// 1. **Headroom channel** — AvT *relaxes toward* the [`headroom_target`] level by
///    the genome [`headroom_responsiveness`](AvtParams::headroom_responsiveness)
///    fraction of the gap. Targeting a *level* (not integrating a per-round nudge)
///    anchors AvT to the TP floor: the floor is the standing attractor and the slow
///    relaxation toward it is the multi-year hard-market persistence.
/// 2. **Feedback channel** — a homeostatic nudge toward the syndicate's
///    [`share_appetite`](AvtParams::share_appetite): `feedback_responsiveness ×
///    (realised_win_rate − share_appetite)`. Winning above appetite lifts AvT to
///    give margin back; winning below cuts it to compete.
///
/// Neither input is a market-phase signal — both read the syndicate's own state, so
/// summing them double-counts nothing. The result is floored at `0` (a price can
/// never be negative).
pub fn updated_avt(current: f64, headroom: f64, realised_win_rate: f64, params: &AvtParams) -> f64 {
    let headroom_channel = params.headroom_responsiveness * (headroom_target(headroom) - current);
    let feedback_channel =
        params.feedback_responsiveness * (realised_win_rate - params.share_appetite);
    (current + headroom_channel + feedback_channel).max(0.0)
}

/// A syndicate's **quote** on a layer: the syndicate and the price it offers.
/// The unit the insured clears on and the lead the followers anchor toward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quote {
    pub syndicate: SyndicateId,
    pub price: f64,
}

/// A syndicate's **blind quote**: its own technical premium scaled by its **ask
/// multiplier** (the AvT lever; 1.0 until the cycle layer moves it), computed
/// from its own TP alone. "Blind" is structural — this sees no other quote — so
/// the lead's quote can never be a reaction to a rival's. Followers also start
/// from their own blind quote before anchoring (see [`anchored_quote`]).
pub fn blind_quote(syndicate: SyndicateId, technical_premium: f64, ask_multiplier: f64) -> Quote {
    Quote {
        syndicate,
        price: technical_premium * ask_multiplier,
    }
}

/// The **derived follower weight** `w ∈ [0, 1]` a follower places on the lead's
/// quote when anchoring its own (see [`anchored_quote`]). It is computed, never
/// a fixed constant — a fixed herding weight would make herding (P3)
/// tautological. It rises when the follower's **own estimate is low-confidence**
/// (`1 − own_confidence`, the same information-content logic as credibility:
/// thin own data leans on the lead) and when the **lead is more reputable**
/// (`lead_reputation`), and is scaled by the follower's per-syndicate **herding
/// susceptibility** (a genome parameter). `own_confidence` and `lead_reputation`
/// are expected in `[0, 1]`; the product is clamped into `[0, 1]`.
pub fn follower_weight(
    own_confidence: f64,
    lead_reputation: f64,
    herding_susceptibility: f64,
) -> f64 {
    (herding_susceptibility * (1.0 - own_confidence) * lead_reputation).clamp(0.0, 1.0)
}

/// A follower's **anchored quote**: its own blind price pulled toward the lead's
/// observed quote by the derived weight `w` (see [`follower_weight`]),
/// `(1 − w)·own_price + w·lead_quote`. The blend moves **price, not belief** — it
/// consumes only prices, so a follower's cat-model parameters are untouched. This
/// is where herding (P3) emerges, and confining it to price keeps it orthogonal
/// to cat-model homogeneity (P14).
pub fn anchored_quote(own_price: f64, lead_quote: f64, w: f64) -> f64 {
    (1.0 - w) * own_price + w * lead_quote
}

/// The **herding concession**: the calibration constant setting how far a fully
/// herded follower (`w = 1`) will write below its own technical view. It is the
/// depth of the reservation-price concession, not a probability — at `w = 1` a
/// follower accepts a firm order `HERDING_CONCESSION` below its own price.
pub const HERDING_CONCESSION: f64 = 0.25;

/// A follower's **acceptance threshold**: the lowest firm order it will subscribe
/// to, `own_price · (1 − w · concession)`. This is where herding (P3) becomes
/// causally live — the derived weight `w` (see [`follower_weight`]) moves the
/// follower's *reservation price*, i.e. how far below its own technical view it
/// will write at a reputable lead's terms. At `w = 0` it is strict independent
/// underwriting (the follower writes only at or above its own price); at high `w`
/// it writes business it prices as unprofitable, which is the channel by which a
/// reputable lead's mispricing propagates across the panel.
///
/// Herding is a **reservation-price concession, not a quote blend**: the threshold
/// moves, the firm order everyone pays does not (see [`form_panel`]). It consumes
/// only prices, so a follower's cat-model beliefs are untouched — that is what
/// keeps P3 orthogonal to cat-model homogeneity (P14). Floored at `0`.
pub fn acceptance_threshold(own_price: f64, w: f64, concession: f64) -> f64 {
    (own_price * (1.0 - w * concession)).max(0.0)
}

/// How much larger a **lead line** is than the same syndicate's ordinary
/// follower line. A lead takes the biggest share of a layer — the domain norm,
/// and the share that carries the reputational signal behind the firm order it
/// set. A market-level calibration constant, not a genome trait: *how much* a
/// syndicate writes is selectable (`target_line`), *that the lead writes more
/// than it would as a follower* is the placement convention.
pub const LEAD_LINE_MULTIPLE: f64 = 2.0;

/// The share a syndicate offers **as lead**: its own `target_line` scaled by
/// [`LEAD_LINE_MULTIPLE`], capped at the whole layer. Followers offer their
/// `target_line` unscaled, so a panel is one large lead line and a tail of
/// smaller follower lines.
pub fn lead_line(target_line: f64) -> f64 {
    (target_line * LEAD_LINE_MULTIPLE).min(1.0)
}

/// A follower's response on a placement: either an (anchored) [`Quote`] or a
/// decline carrying the [`DeclineReason`] from its own exposure policy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FollowerResponse {
    Quote(Quote),
    Decline(DeclineReason),
}

/// A follower's placement response, composing capacity discipline with herding.
/// The follower first applies its OWN exposure limits (the `exposure` decision,
/// produced by [`ExposurePolicy::assess`]): on a decline it drops off the panel
/// regardless of the lead — herding moves price, never capacity discipline. On
/// accept it quotes its own blind `own_price` **anchored** toward `lead_quote`
/// by the derived weight `w` (see [`anchored_quote`]).
pub fn follower_response(
    follower: SyndicateId,
    own_price: f64,
    lead_quote: f64,
    w: f64,
    exposure: UnderwritingDecision,
) -> FollowerResponse {
    match exposure {
        UnderwritingDecision::Decline(reason) => FollowerResponse::Decline(reason),
        UnderwritingDecision::Accept => FollowerResponse::Quote(Quote {
            syndicate: follower,
            price: anchored_quote(own_price, lead_quote, w),
        }),
    }
}

/// A syndicate's offer to subscribe to a layer under **firm-order subscription**:
/// its (anchored) `quote`, its own exposure `decision`, and the `offered_share` —
/// the fraction of the layer limit it is willing to take. Followers' quotes are
/// already anchored toward the lead (see [`anchored_quote`]); the lead's `quote`
/// is the firm order itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubscriptionOffer {
    pub syndicate: SyndicateId,
    pub quote: f64,
    /// The lowest firm order this syndicate will subscribe to — its **acceptance
    /// threshold** (see [`acceptance_threshold`]). For a follower this is its own
    /// price relaxed by its herding weight; for the lead it is the firm order it
    /// set itself.
    pub reservation_price: f64,
    pub decision: UnderwritingDecision,
    pub offered_share: f64,
}

/// How close to `1.0` a panel's placed share counts as full: rounding, not
/// business.
const PANEL_FULL_TOLERANCE: f64 = 1e-12;

/// Form a subscription [`Panel`] by **firm-order subscription** (Model B). The
/// `lead`'s quote is the layer's **firm order** — the single price the insured pays
/// — and the lead takes the first share. Each follower offer is considered in
/// order and **subscribes when both** its own exposure limits permit (`decision` is
/// [`Accept`](UnderwritingDecision::Accept)) **and** the firm order sits **at or
/// above its `reservation_price`** — its [`acceptance_threshold`], the lowest terms
/// it will write at. This is why herding is load-bearing in *formation*: a follower
/// anchored toward a reputable lead **lowers its threshold** and subscribes to a
/// firm order it would otherwise reject.
///
/// The threshold is what the herding weight moves, never the price: measuring an
/// anchored *quote* against the firm order it is anchored to cancels the weight out
/// of the decision — `(1 − w)·own + w·lead ≤ lead ⟺ own ≤ lead` for every `w < 1` —
/// which would leave the channel inert. Herding is a reservation-price concession.
///
/// Fill is **capacity-first**: shares accumulate in order up to the full layer, the
/// last needed share trimmed so the panel never exceeds `1.0`; once full, later
/// willing offers are not needed. If willing capacity falls short the layer is left
/// **partially placed** (the panel's [`placed_portion`](Panel::placed_portion) is
/// below `1.0`). A lead that cannot write (declines on exposure) leaves the layer
/// entirely unplaced — an empty panel.
pub fn form_panel(lead: SubscriptionOffer, followers: &[SubscriptionOffer]) -> Panel {
    let mut entries: Vec<PanelEntry> = Vec::new();
    let firm_order = lead.quote;
    let mut placed = 0.0;

    let subscribe = |offer: &SubscriptionOffer, placed: &mut f64, entries: &mut Vec<PanelEntry>| {
        // Full up to rounding: shares summed in floating point can leave a
        // residue of order 1e-16 that no one should write as a line.
        if *placed >= 1.0 - PANEL_FULL_TOLERANCE {
            return;
        }
        if offer.decision != UnderwritingDecision::Accept {
            return;
        }
        let take = offer.offered_share.min(1.0 - *placed);
        if take <= 0.0 {
            return;
        }
        entries.push(PanelEntry {
            syndicate: offer.syndicate,
            share: take,
        });
        *placed += take;
    };

    // The lead sets the firm order and takes the first share. Only a lead that can
    // write founds a panel; a declining lead leaves the layer unplaced.
    subscribe(&lead, &mut placed, &mut entries);
    if entries.is_empty() {
        return Panel { entries };
    }

    for follower in followers {
        if follower.reservation_price <= firm_order {
            subscribe(follower, &mut placed, &mut entries);
        }
    }

    Panel { entries }
}

/// An **insured**: the demand-side agent seeking cover. It carries a private
/// **risk-aversion loading** (`> 1`) and an **expected loss** on the cover it
/// wants; its **willingness-to-pay** is the product. WTP is a stable preference —
/// an insured's own losses enter the market through experience rating on the
/// supply side (see [`experience_modifier`]), not by perturbing WTP.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Insured {
    /// Risk-aversion loading on expected loss, `> 1`.
    pub risk_aversion: f64,
    /// The insured's expected annual loss on the cover sought.
    pub expected_loss: f64,
}

impl Insured {
    /// The insured's **willingness-to-pay**: `risk_aversion × expected_loss`. The
    /// ceiling on any premium it will accept.
    pub fn willingness_to_pay(&self) -> f64 {
        self.risk_aversion * self.expected_loss
    }
}

/// **Clearing**: the insured takes the **cheapest** quote at or below `wtp`, or
/// `None` if every quote exceeds it. Clearing is a demand-side decision distinct
/// from routing — the relationship-designated lead does not win on its status, so
/// routing stickiness (P5) never entangles with price selection.
pub fn clear_cheapest(quotes: &[Quote], wtp: f64) -> Option<Quote> {
    quotes
        .iter()
        .filter(|q| q.price <= wtp)
        .min_by(|a, b| a.price.partial_cmp(&b.price).expect("prices are finite"))
        .copied()
}

/// One band of an insured's desired tower as offered to it: the [`Layer`], the
/// **expected loss** it covers (its value to the insured), and the **cleared
/// price** for that band (the cheapest acceptable quote on it).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TowerLayerOffer {
    pub layer: Layer,
    pub expected_loss: f64,
    pub price: f64,
}

/// The outcome of an insured structuring its tower against its WTP budget.
#[derive(Debug, Clone, PartialEq)]
pub enum TowerPurchase {
    /// The bands bound (a subset of those offered when restructured) and the
    /// total premium paid.
    Bound {
        layers: Vec<Layer>,
        total_price: f64,
    },
    /// No band was affordable within WTP — the insured self-insures entirely.
    Declined,
}

/// **Demand-side restructuring**: the insured fits its tower to a `wtp` budget.
/// If the whole offered tower fits, it buys all of it. Otherwise it drops the
/// **worst value-for-money** band (highest price-to-expected-loss ratio) and
/// retries — the fine-grained quantity elasticity that raises retention, lowers
/// limit, or self-insures a tranche when prices spike, damping apparent
/// hard-market profitability (P1). If not even one band fits, it declines.
pub fn restructure_tower(offers: &[TowerLayerOffer], wtp: f64) -> TowerPurchase {
    let mut kept: Vec<&TowerLayerOffer> = offers.iter().collect();
    // Worst value-for-money first, so popping from the end drops it.
    kept.sort_by(|a, b| {
        let la = a.price / a.expected_loss.max(f64::MIN_POSITIVE);
        let lb = b.price / b.expected_loss.max(f64::MIN_POSITIVE);
        la.partial_cmp(&lb).expect("loadings are finite")
    });
    while !kept.is_empty() {
        let total: f64 = kept.iter().map(|o| o.price).sum();
        if total <= wtp {
            let mut layers: Vec<Layer> = kept.iter().map(|o| o.layer).collect();
            // Restore tower order (ascending attachment) for the bound layers.
            layers.sort_by(|a, b| {
                a.attachment
                    .partial_cmp(&b.attachment)
                    .expect("attachments are finite")
            });
            return TowerPurchase::Bound {
                layers,
                total_price: total,
            };
        }
        kept.pop(); // drop the worst value-for-money band and retry
    }
    TowerPurchase::Declined
}

/// A risk's **loss record**: its own history of realised **attritional** losses,
/// presented by the broker with the submission (P9).
///
/// The record travels with the risk, so every syndicate quoting it sees the same
/// history and the credibility volume `n` on the [`experience_modifier`] is a
/// property of the *record*, not of the quoting syndicate. What still differs
/// between two syndicates looking at the same record is their own credibility
/// `k` — a genome trait — which is why the same history rates differently in
/// different hands without ever being different data.
///
/// It holds three running totals and nothing else:
///
///   * `years` — exposure-years observed, the credibility volume;
///   * `losses` — the ground-up attritional losses the asset actually suffered;
///   * `expected_losses` — what an asset of that size was expected to burn over
///     the same years at the **market-mean** hazard, the exposure base that makes
///     the ratio a relativity.
///
/// The expectation is deliberately the market mean and not the asset's own
/// **loss-proneness**: the record is the *observable trace* of the hazard, never
/// the hazard itself, which stays substrate truth no agent reads. Inferring one
/// from the other is exactly what experience rating is.
///
/// Catastrophe losses never enter it. A cat loss cost is model-anchored, not
/// experience-updated — a benign sample says nothing about a heavy tail — so a
/// cat year moves neither this record nor the attritional burning cost.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LossRecord {
    years: f64,
    losses: f64,
    expected_losses: f64,
}

impl LossRecord {
    /// A risk the market has never seen: no record at all, so it is **unrated**
    /// (modifier 1.0) whatever credibility the quoting syndicate carries.
    pub const UNRATED: LossRecord = LossRecord {
        years: 0.0,
        losses: 0.0,
        expected_losses: 0.0,
    };

    /// Add one exposure-year to the record: the ground-up **attritional** loss the
    /// asset actually suffered, against the market-mean expectation for an asset
    /// of its size over that year. A clean year is a zero loss against a positive
    /// expectation — it is evidence, and it counts.
    pub fn observe_year(&mut self, realised_loss: f64, expected_loss: f64) {
        self.years += 1.0;
        self.losses += realised_loss;
        self.expected_losses += expected_loss;
    }

    /// The exposure-years in the record — the credibility volume `n`.
    pub fn years(&self) -> f64 {
        self.years
    }

    /// The realised **attritional** ground-up losses the record has accumulated.
    pub fn losses(&self) -> f64 {
        self.losses
    }

    /// The record's **burning cost relativity**: realised over expected. `1.0` is
    /// a risk that has burnt exactly the market mean; above is a chronic
    /// loss-generator. `1.0` for a record with no exposure base yet.
    pub fn relativity(&self) -> f64 {
        if self.expected_losses <= 0.0 {
            return 1.0;
        }
        self.losses / self.expected_losses
    }

    /// The [`experience_modifier`] this record earns in the hands of a syndicate
    /// whose credibility parameter is `k`.
    pub fn modifier(&self, k: f64) -> f64 {
        experience_modifier(self.losses, self.expected_losses, self.years, k)
    }
}

/// The **experience-rating modifier** a syndicate applies to its loss-cost
/// estimate for a *specific* risk, given that insured's own **loss history**
/// (P9). It credibility-weights the insured's realised loss relativity
/// (`own_losses / expected_losses`) against unity: `(1 − Z) · 1 + Z · relativity`
/// with `Z = credibility(n, k)` on the volume `n` of the insured's own history.
///
/// A clean history (`own < expected`) earns a **credit** (`< 1`); a chronic one
/// (`own > expected`) earns a **surcharge** (`> 1`); an insured with no own
/// history (`n = 0`) is **unrated** (`1`). Applied as a multiplier on loss cost,
/// it surcharges chronic loss-generators beyond an insured's WTP so the pool
/// self-selects — bad risks priced out — as an emergent consequence, not a cull.
pub fn experience_modifier(own_losses: f64, expected_losses: f64, n: f64, k: f64) -> f64 {
    if expected_losses <= 0.0 {
        return 1.0;
    }
    let relativity = own_losses / expected_losses;
    let z = credibility(n, k);
    (1.0 - z) * 1.0 + z * relativity
}

// ============================================================================
// The annual market engine
// ----------------------------------------------------------------------------
// The full end-to-end annual simulation loop that exercises the real substrate:
// demand → placement → within-year losses → year-end. The emergent underwriting
// cycle (P1) is whatever the population of local AvT rules produces over a
// multi-decade run — there is no market-phase variable, coordinator, or
// `AP = TP × f(t)` curve anywhere in here.
//
// Capital turns over inside the loop: distributions release profit at year-end and
// endogenous entry (P6) commits fresh capital along a rising supply curve, lagged
// through formation. Exit stays emergent — a syndicate withdraws by pricing itself
// out or by hitting the zero floor into runoff; there is no leave-the-market event.
//
// Both experience channels are live in here and stay separate. Each insured
// carries a broker-presented `LossRecord` of its realised attritional losses,
// travelling with the risk onto every submission, and it rates the risk's own
// attritional loss cost (P9). Each syndicate carries a `BookExperience` of what it
// has written and what that book has burnt, and it is what the credibility blend
// weighs against the industry benchmark (P4). Neither is fed by a catastrophe.
//
// Deferred (seams documented, end-state design intact): the decomposed GWP→NEP
// chain (a single expense ratio, reinsurance ceded = 0); and the quarter-day
// renewal calendar (one annual cohort, all policies incept at 0 and expire at 1).
// One stub also remains beside the two channels above: the follower's own-confidence
// input to the herding weight still reads a constant volume rather than its book
// experience. Wiring it changes the herding channel (P3), not experience rating,
// so it belongs with that phenomenon rather than here.
// ============================================================================

/// A broker's identity within the market's roster — an index into the brokers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BrokerId(pub usize);

/// The per-syndicate **genome**: the full vector of selectable parameters market
/// selection acts on (P12), bundled so a population varies across them. It unions
/// the pricing, exposure, AvT, and distribution parameters with the herding
/// susceptibility and the target line a syndicate offers on any one layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyndicateGenome {
    pub cat_model: CatModel,
    pub exposure: ExposurePolicy,
    pub pricing: PricingParams,
    pub avt: AvtParams,
    pub distribution: DistributionParams,
    /// Scales the follower weight `w` when anchoring toward a lead (P3).
    pub herding_susceptibility: f64,
    /// The share of any one layer's limit the syndicate offers to subscribe.
    pub target_line: f64,
    /// The syndicate's systematic **reserving bias**: the fractional error in the
    /// IBNR reserve it books against its true outstanding liability. Negative is
    /// optimistic (under-reserved, releasing apparent profit now and paying for it
    /// at development); positive is conservative. This is the agent's estimation
    /// error, not a property of the loss — the truth is the substrate's — and it is
    /// selectable (P12), so the market can punish the over-optimistic.
    pub reserving_bias: f64,
}

/// A **syndicate agent**: its genome plus the slow-moving and within-year state it
/// carries through the loop. Capital lives in the market's parallel capital roster
/// (so the substrate's settlement cascade can debit a `&mut [Syndicate]` slice);
/// everything else — the AvT multiplier, the current net book, the year's tallies —
/// lives here.
#[derive(Debug, Clone, PartialEq)]
pub struct SyndicateAgent {
    pub genome: SyndicateGenome,
    /// The capital the agent is seeded with — consumed by [`Market::new`] to build
    /// the persistent capital roster.
    pub initial_capital: f64,
    /// The [capital requirement on its opening book](Market::opening_requirement)
    /// under its own genome: set for an entrant when it forms, and for a founder
    /// when its capital is sized by the opening rule
    /// ([`Market::with_capital_at_opening_requirement`]); zero otherwise. A
    /// reading only (`solvent_opening_requirement`): no rule reads it.
    pub opening_requirement: f64,
    /// The slow-moving AvT multiplier, re-set once a year at renewal.
    pub avt: f64,
    /// The net retained book, rebuilt each year as the annual cohort places.
    pub book: NetBook,
    // Within-year tallies, reset at the start of each year:
    /// Bound placements the agent was shortlisted on (the win-rate denominator).
    pub shortlisted: u32,
    /// Bound placements the agent subscribed to (the win-rate numerator).
    pub won: u32,
    /// Net earned premium this year (placement premium net of expense, plus
    /// reinstatement income).
    pub premium: f64,
    /// **Gross** claims the substrate actually debited this calendar year, before
    /// any outward reinsurance recovery. The exposure limits do not read this —
    /// they read net — but it is tracked throughout, because the gross book is what
    /// a primary genuinely controls and net is only as good as its reinsurers.
    /// For a cedent it also carries, from year-end, the claims beyond its floor
    /// that the Central Fund met or left unpaid: the treaty responds to its whole
    /// gross claim, whoever paid it.
    pub gross_losses: f64,
    /// Reinsurance recoveries actually **received** this year (not merely due): the
    /// paid part of the treaty settlement. The unpaid part is the shortfall the
    /// primary retains, and it never appears here.
    pub recoveries: f64,
    /// This year's claims the syndicate could not pay from its capital and the
    /// Central Fund met for it. With `fund_unpaid` it is the gross claim beyond
    /// the floor that the year-end floor test nets the recovery against (#145).
    pub fund_advanced: f64,
    /// This year's claims the syndicate could not pay and the fund, dry, left
    /// unpaid.
    pub fund_unpaid: f64,
    /// Recoveries that were due to this primary but **not paid**, accumulated over
    /// the whole run. It survives `reset_year`: it is the running total of what
    /// counterparty failure alone has cost this syndicate, and what the
    /// shared-reinsurer substrate's checks read.
    pub retained_shortfall: f64,
    /// Reinsurance premium **ceded** out this year — an explicit deduction in the
    /// gross-to-net statement, not a blended expense ratio.
    pub ceded_premium: f64,
    /// The primary's outward reinsurance treaty for the current year, if it buys
    /// cover: a layer on its own aggregate portfolio loss, placed with a panel of
    /// shared reinsurers. `None` is an unreinsured syndicate — and a reinsurer,
    /// which buys no retrocession.
    pub treaty: Option<ReinsuranceTreaty>,
    /// Claims incurred this calendar year: the near-term settled part plus the
    /// IBNR reserve booked on this year's occurrences, plus every development
    /// movement on prior underwriting years still open. This is the calendar-year
    /// incurred the combined ratio reads — so a mis-reserved year flatters it now
    /// and steps it up when the truth arrives.
    pub losses: f64,
    /// Development movements booked this calendar year on prior underwriting
    /// years: positive adverse, negative favourable. Included in `losses`, held
    /// separately so the current underwriting year's own result excludes it.
    pub development: f64,
    /// The syndicate's **track record**: an exponentially-weighted mean of the
    /// annual total-return signal it earned per unit of opening capital —
    /// underwriting result plus investment income. It is the success measure
    /// inheritance weights on (P12), so a genome that has actually made money for
    /// several years is more likely to seed new capacity than one that had a
    /// single lucky year. A fresh entrant carries no record at all (zero), so it
    /// cannot be a parent until it has earned one.
    pub realised_return: f64,
    /// The syndicate's **own book experience** in the attritional class — what it
    /// has written and what that book has burnt, accumulated over the whole run.
    /// It survives `reset_year`: credibility is bought with years, and a syndicate
    /// that forgot its book every January would never earn any.
    pub book_experience: BookExperience,
    /// The open **underwriting year accounts** (the 3-year account): one per year
    /// still inside its open period, each carrying its IBNR reserve and the result
    /// its final distribution is gated on. They survive `reset_year` — that is the
    /// whole point of a multi-year account.
    pub accounts: Vec<UnderwritingYearAccount>,
}

impl SyndicateAgent {
    /// A fresh agent on the TP floor (`AvT = 1`) with an empty book and clean
    /// tallies.
    pub fn new(initial_capital: f64, genome: SyndicateGenome) -> Self {
        SyndicateAgent {
            genome,
            initial_capital,
            opening_requirement: 0.0,
            avt: 1.0,
            book: NetBook { lines: Vec::new() },
            shortlisted: 0,
            won: 0,
            premium: 0.0,
            losses: 0.0,
            gross_losses: 0.0,
            recoveries: 0.0,
            fund_advanced: 0.0,
            fund_unpaid: 0.0,
            retained_shortfall: 0.0,
            ceded_premium: 0.0,
            treaty: None,
            development: 0.0,
            realised_return: 0.0,
            book_experience: BookExperience::NONE,
            accounts: Vec::new(),
        }
    }

    /// Close the year's gross-to-net loss statement: net incurred is the gross the
    /// substrate debited less the recoveries actually **received**. Called once
    /// after the loss phase, before the reserving roll — everything downstream
    /// (the 3-year account, the combined ratio, the total-return signal) reads the
    /// net figure, so an unpaid recovery lands on the primary's own result.
    fn settle_net_incurred(&mut self) {
        self.losses = self.gross_losses - self.recoveries;
    }

    /// The syndicate's total booked IBNR across its open underwriting years — the
    /// liability it believes it still carries.
    pub fn outstanding_reserves(&self) -> f64 {
        self.accounts.iter().map(|a| a.booked_reserve()).sum()
    }

    /// Roll the syndicate's **3-year account** at year-end and return the capital
    /// movements the caller must apply.
    ///
    /// Three things happen, in order:
    /// 1. every open underwriting year develops one step — its estimate walks
    ///    toward the true ultimate, and the movement is booked into this calendar
    ///    year's incurred and against that year's own result;
    /// 2. any year reaching **RITC** closes, and its crystallised result leaves
    ///    with the return — an open year's profit is not distributable;
    /// 3. this underwriting year opens its account: the claims `paid` split into
    ///    the near-term settled part and an IBNR reserve booked at the syndicate's
    ///    own biased estimate, with the year's result (premium less its own
    ///    incurred, plus the `income` its float earned) held until that account
    ///    closes in turn.
    ///
    /// Capital already carries the full `paid` amount, so the only balance-sheet
    /// adjustment on opening is the estimation error itself: optimism hands
    /// capital back now and owes it at development, conservatism the reverse.
    fn roll_underwriting_year(&mut self, year: usize, paid: f64, income: f64) -> ReservingRoll {
        let mut development = 0.0;
        for account in self.accounts.iter_mut() {
            development += account.develop();
        }
        self.development = development;
        self.losses += development;

        let mut closed: Vec<f64> = Vec::new();
        self.accounts.retain(|account| {
            if account.is_closed() {
                closed.push(account.result);
                false
            } else {
                true
            }
        });

        let true_outstanding = ibnr_outstanding(paid);
        let mut account =
            UnderwritingYearAccount::open(year, true_outstanding, self.genome.reserving_bias);
        let booking = account.booked_reserve() - true_outstanding;
        self.losses += booking;
        account.result = self.premium - (paid + booking) + income;
        self.accounts.push(account);

        ReservingRoll {
            development,
            booking,
            closed,
        }
    }

    fn reset_year(&mut self) {
        self.book = NetBook { lines: Vec::new() };
        self.shortlisted = 0;
        self.won = 0;
        self.premium = 0.0;
        self.losses = 0.0;
        self.gross_losses = 0.0;
        self.recoveries = 0.0;
        self.fund_advanced = 0.0;
        self.fund_unpaid = 0.0;
        self.ceded_premium = 0.0;
        self.development = 0.0;
    }
}

/// What one year-end roll of a syndicate's 3-year account owes its balance sheet:
/// the development movement on the years still open, the booking adjustment for
/// the year just opened (both signed — positive debits capital), and the
/// crystallised results of the years that reached RITC and may now distribute.
struct ReservingRoll {
    development: f64,
    booking: f64,
    closed: Vec<f64>,
}

/// The **cat-belief population** (P14): the market-level distribution a syndicate's
/// *cat model* — its belief about the true cat process — is drawn from, held
/// separately from the general genome population so belief dispersion can be varied
/// with every other trait pinned.
///
/// Two knobs, and the pair is the whole experiment:
///
///   * the **heterogeneity spread** — fractional dispersion of belief across the
///     population, so a low spread means every syndicate holds nearly the same model;
///   * the **shared bias** — a single common offset of that model *from the truth*,
///     so the whole population is wrong in the same direction at once.
///
/// Homogeneous **and** correct is harmless; homogeneous **and** biased is the
/// systemic-risk condition. The bias is applied when a belief is *constructed*,
/// never read at runtime: no agent ever observes the cat process.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CatBeliefPopulation {
    /// The population's central cat model *before* the shared bias — in a
    /// well-calibrated market, numerically the true cat process.
    pub centre: CatModel,
    /// Fractional dispersion of belief around the biased centre: a parameter is
    /// drawn uniformly on `centre · [1 ± heterogeneity_spread]`. Zero is perfect
    /// homogeneity.
    pub heterogeneity_spread: f64,
    /// The population's common offset from the truth, signed so that **negative is
    /// optimistic** (the market believes catastrophes are rarer, smaller and
    /// lighter-tailed than they are) and positive pessimistic. Zero is a correctly
    /// calibrated population.
    pub shared_bias: f64,
}

impl CatBeliefPopulation {
    /// A perfectly calibrated, perfectly homogeneous population: every draw is the
    /// centre. The reference market's default, and the arm every biased arm is
    /// read against.
    pub fn calibrated(centre: CatModel) -> Self {
        Self {
            centre,
            heterogeneity_spread: 0.0,
            shared_bias: 0.0,
        }
    }

    /// The population's **biased centre**: the shared offset applied to the centre,
    /// before any heterogeneity.
    pub fn biased_centre(&self) -> CatModel {
        let b = 1.0 + self.shared_bias;
        let c = self.centre;
        cat_model_from_load(
            c.annual_frequency * b,
            c.min_damage_fraction * b,
            c.believed_mean_damage() * b * b,
        )
    }

    /// Draw one syndicate's cat model: the biased centre, jittered uniformly across
    /// the heterogeneity spread.
    ///
    /// Both knobs act on the three quantities a cat model *costs* risk with — the
    /// event frequency, the minimum damage, and the mean damage — and the tail index
    /// is then derived from the last two. That is deliberate: jittering `tail_alpha`
    /// directly is not load-neutral (the Pareto mean `α/(α−1)` is sharply convex, so
    /// symmetric dispersion in alpha is a systematic *increase* in believed cost),
    /// and a heterogeneity knob that also moved the population's average belief
    /// would confound the two knobs the experiment is trying to separate. Here the
    /// spread scatters belief at an unchanged average and the bias moves the
    /// average — the market's believed cat load scales as `(1 + shared_bias)³`.
    ///
    /// Always consumes exactly three uniforms, whatever the knobs are set to, so an
    /// arm's random stream does not depend on its settings.
    pub fn sample(&self, rng: &mut Rng) -> CatModel {
        let centre = self.centre;
        let b = 1.0 + self.shared_bias;
        let mut jitter =
            |base: f64| base * (1.0 + self.heterogeneity_spread * (2.0 * rng.uniform() - 1.0));
        let frequency = jitter(centre.annual_frequency * b);
        let min_damage = jitter(centre.min_damage_fraction * b);
        // The mean carries the bias twice: once with the scale, once against the
        // tail. An optimistic population therefore believes catastrophes are rarer,
        // smaller AND lighter-tailed, which is what a shared model error looks like.
        let mean_damage = jitter(centre.believed_mean_damage() * b * b);
        cat_model_from_load(frequency, min_damage, mean_damage)
    }
}

/// Build a cat model from the three quantities it costs risk with — event
/// frequency, minimum damage `x_m`, and mean damage — by inverting the Pareto mean
/// `m = x_m · α / (α − 1)` for the tail index. A mean at or below the scale is not
/// a Pareto at all, so it is floored just above it (an extremely light tail).
fn cat_model_from_load(frequency: f64, min_damage: f64, mean_damage: f64) -> CatModel {
    let min_damage = min_damage.clamp(1e-6, 1.0);
    let mean_damage = mean_damage.max(min_damage * 1.000_001);
    CatModel {
        annual_frequency: frequency.max(0.0),
        min_damage_fraction: min_damage,
        tail_alpha: (mean_damage / (mean_damage - min_damage)).clamp(1.000_001, 1_000.0),
    }
}

/// The **population distribution** a market's syndicate genomes are drawn from: a
/// central genome plus a fractional `spread` of heterogeneity around its selectable
/// traits. It is the distribution used at market formation, and it is the *only*
/// source of an entrant's genome (P6) — entry deliberately carries no
/// survivor-weighted inheritance and no mutation, which belong to selection over
/// the genome (P12) and are built separately.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenomePopulation {
    /// The population's central genome — every draw jitters around this.
    pub centre: SyndicateGenome,
    /// Fractional dispersion: a trait is drawn uniformly on `centre · [1 ± spread]`.
    /// It governs the *general* genome traits only — the cat model has its own
    /// population, so belief dispersion can be swept with everything else pinned.
    pub spread: f64,
    /// The **cat-belief population** the syndicate's cat model is drawn from (P14):
    /// its own heterogeneity spread and shared bias, deliberately independent of
    /// `spread`.
    pub cat_belief: CatBeliefPopulation,
}

impl GenomePopulation {
    /// A population around `centre` whose general traits *and* whose beliefs both
    /// disperse at `spread`, correctly calibrated (no shared bias) — the default,
    /// and the base a sweep overrides the belief knobs on.
    pub fn new(centre: SyndicateGenome, spread: f64) -> Self {
        Self {
            centre,
            spread,
            cat_belief: CatBeliefPopulation {
                centre: centre.cat_model,
                heterogeneity_spread: spread,
                shared_bias: 0.0,
            },
        }
    }

    /// Draw one genome from the population. Only the *selectable* traits vary —
    /// the cat model (a syndicate's belief about the cat process, so entrants
    /// inherit the population's spread of belief, not the truth), share-appetite,
    /// hurdle rate, AvT responsiveness, herding susceptibility, target line, and
    /// payout rule. Monte-Carlo trial counts and other numerical calibration are
    /// carried across unchanged: they are not traits selection acts on.
    pub fn sample(&self, rng: &mut Rng) -> SyndicateGenome {
        let c = self.centre;
        let release_level = jittered_release_level(c.distribution.release_level, self.spread, rng);
        // Belief comes from its own population, never from the general spread. It
        // draws first so the general traits keep the random stream they always had.
        let cat_model = self.cat_belief.sample(rng);
        let mut jitter = |base: f64| base * (1.0 + self.spread * (2.0 * rng.uniform() - 1.0));
        SyndicateGenome {
            cat_model,
            exposure: ExposurePolicy {
                // The buffer never drops below Lloyd's own line: no member writes
                // under its ECA.
                buffer: jitter(c.exposure.buffer).max(1.0),
                line_fraction: jitter(c.exposure.line_fraction),
                ..c.exposure
            },
            pricing: PricingParams {
                hurdle_rate: jitter(c.pricing.hurdle_rate),
                target_loss_ratio: jitter(c.pricing.target_loss_ratio),
                ..c.pricing
            },
            avt: AvtParams {
                headroom_responsiveness: jitter(c.avt.headroom_responsiveness),
                feedback_responsiveness: jitter(c.avt.feedback_responsiveness),
                share_appetite: jitter(c.avt.share_appetite),
            },
            distribution: DistributionParams {
                payout_fraction: jitter(c.distribution.payout_fraction),
                release_level,
            },
            herding_susceptibility: jitter(c.herding_susceptibility),
            target_line: jitter(c.target_line),
            // Reserving bias jitters **additively**, not fractionally: it is a
            // signed error centred near zero, and a multiplicative jitter would
            // degenerate to no dispersion at all at a zero-centred bias.
            reserving_bias: c.reserving_bias + self.spread * (2.0 * rng.uniform() - 1.0),
        }
    }
}

/// The salt of the fork the release level is drawn off (see [`Rng::fork`]).
const RELEASE_LEVEL_SALT: u64 = 0x5245_4C45_4153_4521;

/// A release level drawn fractionally around `base` within `± spread`, never
/// below 1 (Lloyd's releases only what sits above the requirement). It draws
/// off a fork of `rng`, so the trait, added after the others, leaves every
/// other trait's draws and every seeded trajectory's stream where they were.
fn jittered_release_level(base: f64, spread: f64, rng: &Rng) -> f64 {
    let mut own = rng.fork(RELEASE_LEVEL_SALT);
    (base * (1.0 + spread * (2.0 * own.uniform() - 1.0))).max(1.0)
}

/// The market's **genome distribution** at a point in time: the population mean of
/// the traits selection acts on, and the width of the distribution around the
/// hurdle rate. It is the reading P12 is judged on — a converged population holds
/// its mean and keeps its width bounded, a diffusing one does not.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct GenomeDistribution {
    mean_hurdle_rate: f64,
    hurdle_rate_spread: f64,
    mean_share_appetite: f64,
    mean_reserving_bias: f64,
    mean_herding_susceptibility: f64,
    mean_release_level: f64,
}

impl GenomeDistribution {
    /// Read the distribution across the **solvent** population: a syndicate in
    /// runoff has been culled and its genome no longer counts.
    fn of(agents: &[SyndicateAgent], capitals: &[Syndicate]) -> Self {
        let genomes: Vec<&SyndicateGenome> = agents
            .iter()
            .zip(capitals.iter())
            .filter(|(_, capital)| capital.is_solvent())
            .map(|(agent, _)| &agent.genome)
            .collect();
        if genomes.is_empty() {
            return Self::default();
        }
        let mean = |f: fn(&SyndicateGenome) -> f64| {
            genomes.iter().map(|g| f(g)).sum::<f64>() / genomes.len() as f64
        };
        let mean_hurdle_rate = mean(|g| g.pricing.hurdle_rate);
        let hurdles: Vec<f64> = genomes.iter().map(|g| g.pricing.hurdle_rate).collect();
        Self {
            mean_hurdle_rate,
            hurdle_rate_spread: population_std(&hurdles, mean_hurdle_rate),
            mean_share_appetite: mean(|g| g.avt.share_appetite),
            mean_reserving_bias: mean(|g| g.reserving_bias),
            mean_herding_susceptibility: mean(|g| g.herding_susceptibility),
            mean_release_level: mean(|g| g.distribution.release_level),
        }
    }
}

/// How much of a syndicate's **track record** survives each year: the inertia of
/// the exponentially-weighted mean of its total return on capital. High enough
/// that inheritance reads a genome's sustained performance rather than its last
/// roll of the dice, low enough that a syndicate whose luck has genuinely turned
/// stops seeding new capacity within a cycle.
const TRACK_RECORD_INERTIA: f64 = 0.7;

/// The market's **evolutionary parameters** (P12): how new capacity inherits its
/// genome from the incumbents that are making money, and how much variation
/// mutation injects on the way in.
///
/// Selection needs both channels to converge. Insolvency culling alone only
/// *prunes* — it removes the worst genomes but replaces them with nothing — and an
/// entrant drawn from a fixed prior replenishes the distribution from an arbitrary
/// source that no market outcome can move, so the population can never settle.
/// Inheritance makes the replacement distribution a function of what actually
/// worked, and mutation keeps enough variation for selection to keep acting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inheritance {
    /// Fractional dispersion mutation applies to an inherited trait: the child is
    /// the parent's trait on `[1 ± mutation_rate]` (the reserving bias, a signed
    /// error centred near zero, mutates additively). Zero is perfect copying.
    pub mutation_rate: f64,
    /// How sharply inheritance concentrates on the *most* profitable incumbents.
    /// A parent is drawn with weight `exp(selection_strength · realised return)`,
    /// so zero is uniform across the profitable pool and larger values crowd the
    /// draw onto the best performers.
    pub selection_strength: f64,
}

impl Inheritance {
    /// Draw an entrant's genome by **success-weighted inheritance** from the
    /// `incumbents` — each a genome and the realised total return it earned on its
    /// capital — with mutation. Only *profitable* incumbents can be parents; when
    /// none of them is, there is nothing for capital to imitate and the draw falls
    /// back to the population `prior`.
    pub fn draw(
        &self,
        incumbents: &[(SyndicateGenome, f64)],
        prior: &GenomePopulation,
        rng: &mut Rng,
    ) -> SyndicateGenome {
        let parents: Vec<&(SyndicateGenome, f64)> =
            incumbents.iter().filter(|(_, r)| *r > 0.0).collect();
        if parents.is_empty() {
            return prior.sample(rng);
        }
        // Softmax over the realised return: `exp(strength · return)` is positive
        // whatever the return is and degenerates to a uniform draw at zero
        // strength, so the knob spans "imitate anything that works" to "imitate
        // only the best" without a discontinuity at either end.
        let weights: Vec<f64> = parents
            .iter()
            .map(|(_, r)| (self.selection_strength * r).exp())
            .collect();
        let total: f64 = weights.iter().sum();
        if !(total.is_finite() && total > 0.0) {
            return prior.sample(rng);
        }
        let mut ticket = rng.uniform() * total;
        let mut chosen = parents[parents.len() - 1].0;
        for (parent, weight) in parents.iter().zip(&weights) {
            ticket -= *weight;
            if ticket <= 0.0 {
                chosen = parent.0;
                break;
            }
        }
        self.mutate(chosen, rng)
    }

    /// Mutate an inherited genome: every **selectable** trait is perturbed within
    /// `[1 ± mutation_rate]` of the parent's value, and nothing else moves. The
    /// Monte-Carlo trial counts and return periods are numerical calibration, not
    /// traits selection acts on, so they are carried across untouched.
    fn mutate(&self, parent: SyndicateGenome, rng: &mut Rng) -> SyndicateGenome {
        let rate = self.mutation_rate;
        let release_level = jittered_release_level(parent.distribution.release_level, rate, rng);
        let mut jitter = |base: f64| base * (1.0 + rate * (2.0 * rng.uniform() - 1.0));
        // The cat model mutates through the three quantities it *costs* risk with,
        // exactly as a belief is drawn (P14): perturbing the tail index directly
        // would not be load-neutral, so mutation would drift the believed cat load
        // even with no selection acting on it.
        let c = parent.cat_model;
        let cat_model = cat_model_from_load(
            jitter(c.annual_frequency),
            jitter(c.min_damage_fraction),
            jitter(c.believed_mean_damage()),
        );
        SyndicateGenome {
            cat_model,
            exposure: ExposurePolicy {
                buffer: jitter(parent.exposure.buffer).max(1.0),
                line_fraction: jitter(parent.exposure.line_fraction),
                ..parent.exposure
            },
            pricing: PricingParams {
                hurdle_rate: jitter(parent.pricing.hurdle_rate),
                credibility_k: jitter(parent.pricing.credibility_k),
                target_loss_ratio: jitter(parent.pricing.target_loss_ratio),
                ..parent.pricing
            },
            avt: AvtParams {
                headroom_responsiveness: jitter(parent.avt.headroom_responsiveness),
                feedback_responsiveness: jitter(parent.avt.feedback_responsiveness),
                share_appetite: jitter(parent.avt.share_appetite),
            },
            distribution: DistributionParams {
                payout_fraction: jitter(parent.distribution.payout_fraction),
                release_level,
            },
            herding_susceptibility: jitter(parent.herding_susceptibility),
            target_line: jitter(parent.target_line),
            // Additive, like the population draw: a signed error centred near zero
            // would never move under a fractional mutation.
            reserving_bias: parent.reserving_bias + rate * (2.0 * rng.uniform() - 1.0),
        }
    }
}

/// The market's **capital-supply curve** (P6): how much fresh capital commits to
/// the market at a given observable return, and how long it takes to trade.
///
/// The return it reads is the market's [`excess_return`], its total return in
/// excess of the year's yield. The curve **rises** — the easiest capital deploys
/// first and each further unit demands a progressively higher excess return, so
/// the marginal unit's required excess is `hurdle_spread + marginal_return_slope
/// · quantity`. Below the hurdle nothing commits. Encoding a supply *curve* is
/// legitimate the same way the technical premium is: it responds to the market's
/// own realised return, never to a scripted spawn schedule or a designer-set
/// cycle phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CapitalSupply {
    /// The return on capital in excess of the year's yield below which no new
    /// capital commits at all: what capital wants for bearing underwriting risk
    /// over what it earns without it.
    pub hurdle_spread: f64,
    /// How much extra return the marginal unit of capital demands — the slope of
    /// the rising supply curve. Larger → capital is scarcer / slower to respond.
    pub marginal_return_slope: f64,
    /// Years between capital committing and the syndicate it funds writing its
    /// first business. The lag is what lets a hard market sustain elevated rates
    /// long enough to attract capital before that capital competes it away (P6).
    pub formation_lag: usize,
    /// The capital one new syndicate is founded with. Committed capital forms
    /// whole syndicates; a remainder too small to found one does not trade.
    pub entrant_capital: f64,
    /// The distribution an entrant's genome is drawn from when there is no
    /// success to inherit from — the same population the market was formed from.
    pub population: GenomePopulation,
    /// The market's **evolutionary parameters** (P12): success-weighted
    /// inheritance with mutation. `None` is the fixed prior — every entrant
    /// drawn from the fixed `population` prior, which prunes but never converges.
    pub inheritance: Option<Inheritance>,
}

/// The capital that commits to the market at an `observed_return`, read off the
/// rising supply curve: the quantity whose marginal unit is exactly indifferent,
/// `(observed_return − hurdle) / slope`, and nothing at or below the hurdle.
pub fn committed_capital(observed_return: f64, supply: &CapitalSupply) -> f64 {
    if supply.marginal_return_slope <= 0.0 {
        return 0.0;
    }
    ((observed_return - supply.hurdle_spread) / supply.marginal_return_slope).max(0.0)
}

/// The return on capital **entry** reads: the market's total return (its
/// `underwriting_result` plus its `investment_income`, over the
/// `opening_capital` it earned them on) **in excess of the year's yield**.
/// Capital at Lloyd's earns its own yield whether or not it underwrites (the
/// "double use" of FAL, domain §4.5), so what underwriting adds on top is the
/// underwriting result and the income on the premium float; the yield on the
/// capital itself is the opportunity cost, not a reason to enter. Zero with no
/// capital to measure over.
pub fn excess_return(
    underwriting_result: f64,
    investment_income: f64,
    opening_capital: f64,
    yield_rate: f64,
) -> f64 {
    if opening_capital > 0.0 {
        (underwriting_result + investment_income) / opening_capital - yield_rate
    } else {
        0.0
    }
}

/// The **exogenous market-yield process** (read by P1.3 and P1.4): a mean-reverting AR(1) interest-rate
/// path that capital and premium float earn their investment return at.
///
/// The yield is exogenous by design, not by simplification — the interest-rate
/// environment is macroeconomic, genuinely outside the insurance market, an input
/// the market responds to rather than a phenomenon it generates. It is the one
/// place an external time series is faithful. Its path and parameters are
/// **scenario inputs**: holding everything else fixed and shifting only the regime
/// is the controlled study the design calls for.
///
/// It is emphatically **not** a cycle driver in disguise: nothing reads the yield
/// to decide the market is hard or soft. It credits capital, and it reaches agents
/// only through their own local total-return signal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YieldProcess {
    /// The long-run mean the rate reverts to.
    pub mean: f64,
    /// AR(1) persistence in `[0, 1)`: the fraction of the gap to `mean` that
    /// survives each step. Higher → slower reversion, longer rate regimes.
    pub persistence: f64,
    /// Standard deviation of the annual innovation. Zero gives a deterministic
    /// reversion path.
    pub volatility: f64,
    /// The rate the path starts at.
    pub initial: f64,
    /// Seed for the yield path's own generator. The path is drawn from a stream
    /// independent of the market's, so shifting a market parameter does not
    /// reshuffle the macro environment — which is what makes the high-yield vs
    /// low-yield comparison genuinely other-things-equal.
    pub seed: u64,
}

/// One step of the AR(1) yield recursion:
/// `next = mean + persistence · (current − mean) + volatility · ε`, with `ε` a
/// standard normal draw. With zero volatility it is pure geometric reversion.
pub fn next_yield(current: f64, process: &YieldProcess, rng: &mut Rng) -> f64 {
    let shock = rng.standard_normal();
    process.mean + process.persistence * (current - process.mean) + process.volatility * shock
}

/// The **investment income** a syndicate earns over one year at the exogenous
/// market `rate`: its `opening_capital` earns the full year, and the year's
/// premium **float** — the net underwriting flow written and run off across the
/// year, so held for half of it on average — earns
/// [`FLOAT_EARNING_FRACTION`] of it.
///
/// A run of losses that has already consumed the float leaves nothing invested
/// rather than a negative balance, so the base is floored at zero. A negative
/// macro rate legitimately produces negative income: the environment can charge
/// for holding capital.
pub fn investment_income(rate: f64, opening_capital: f64, underwriting_result: f64) -> f64 {
    rate * (opening_capital + FLOAT_EARNING_FRACTION * underwriting_result).max(0.0)
}

/// The fraction of a year the **premium float** earns its investment return for
/// Premium is written and losses run off across the year rather than at its
/// start, so on average the year's net underwriting flow is held for half of it,
/// while opening capital earns the full year.
pub const FLOAT_EARNING_FRACTION: f64 = 0.5;

/// The fraction of a claim that **settles near-term**, in the year the loss
/// occurs. The remainder is incurred-but-not-reported: an outstanding liability
/// the syndicate can only *estimate*, and which develops toward its true ultimate
/// over the underwriting year's open period.
pub const NEAR_TERM_SETTLED_FRACTION: f64 = 0.55;

/// The **true outstanding** part of a year's claims — the ground-truth liability
/// still to run off once the near-term settled part is paid. This is substrate
/// truth: no agent observes it. What an agent carries on its balance sheet is its
/// [`booked_reserve`] estimate of it.
pub fn ibnr_outstanding(incurred_claims: f64) -> f64 {
    (1.0 - NEAR_TERM_SETTLED_FRACTION) * incurred_claims.max(0.0)
}

/// The **IBNR reserve** a syndicate books against a `true_outstanding` liability:
/// its *estimate* of ultimate loss, distorted by its own systematic
/// `reserving_bias` (negative = optimistic / under-reserved, positive =
/// conservative / over-reserved). A reserve is never negative.
///
/// This is the belief half of the truth/belief split — the same separation the cat
/// process / cat model pair already enforces. The gap between this estimate and
/// the true outstanding is exactly what later development has to close.
pub fn booked_reserve(true_outstanding: f64, reserving_bias: f64) -> f64 {
    (true_outstanding * (1.0 + reserving_bias)).max(0.0)
}

/// The **open period** of an underwriting year: the Lloyd's 3-year account. The
/// year of occurrence plus two development years, at the end of which
/// reinsurance-to-close crystallises whatever is left.
pub const OPEN_PERIOD_YEARS: usize = 3;

/// The fraction of the outstanding estimation error that closes at the **first**
/// development year. The remainder falls at RITC, so a mis-reserved year lands as
/// two lagged shocks 12 and 24 months after the loss rather than one.
pub const RESERVE_DEVELOPMENT_SPEED: f64 = 0.5;

/// One syndicate's **underwriting year account** — the 3-year account.
///
/// It holds two numbers that must never be confused: the syndicate's own
/// `booked_reserve` (its *estimate* of the outstanding liability, the only one it
/// acts on) and the substrate's `true_outstanding` (ground truth, which no agent
/// observes). Development is the estimate walking toward the truth; the movement
/// each step is the year's development charge, debiting capital when adverse and
/// crediting it when favourable. At the end of the open period **RITC** crystallises
/// the remainder in one step and the year closes.
///
/// It also carries the underwriting year's `result`, accumulated as the account
/// develops. That result is what the year's **final distribution** is released
/// against — an open year's profit cannot be distributed, so RITC gates it.
///
/// The estimation error currently modelled is exactly the syndicate's systematic
/// [`reserving_bias`](SyndicateGenome::reserving_bias): an unbiased reserver books
/// the truth and develops nothing. Idiosyncratic reserving noise on top of the
/// bias is a further seam, not a change of form — development is already the gap
/// between estimate and realised ultimate closing, never a scripted release rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnderwritingYearAccount {
    /// The underwriting year this account belongs to.
    pub underwriting_year: usize,
    /// The year's result as booked so far: the occurrence year's total return,
    /// adjusted by every development movement since. Distributed at RITC.
    pub result: f64,
    /// The syndicate's booked estimate of the outstanding liability (belief).
    booked: f64,
    /// The substrate's true remaining liability (ground truth, unobservable).
    true_outstanding: f64,
    /// Development age in years: `0` on opening, `OPEN_PERIOD_YEARS - 1` at RITC.
    age: usize,
}

impl UnderwritingYearAccount {
    /// Open an account for `underwriting_year` against a `true_outstanding`
    /// liability, booking the syndicate's biased estimate of it.
    pub fn open(underwriting_year: usize, true_outstanding: f64, reserving_bias: f64) -> Self {
        UnderwritingYearAccount {
            underwriting_year,
            result: 0.0,
            booked: booked_reserve(true_outstanding, reserving_bias),
            true_outstanding,
            age: 0,
        }
    }

    /// The syndicate's current booked estimate of its outstanding liability.
    pub fn booked_reserve(&self) -> f64 {
        self.booked
    }

    /// Whether the account has reached RITC and closed.
    pub fn is_closed(&self) -> bool {
        self.age >= OPEN_PERIOD_YEARS - 1
    }

    /// Advance the account one development year, returning the **development
    /// movement**: positive is adverse (strengthening, a debit to capital),
    /// negative is favourable (a release, a credit). The movement is also booked
    /// against the year's `result`, so the account's distributable profit reflects
    /// every true-up.
    ///
    /// Before the open period ends the estimate converges partway
    /// ([`RESERVE_DEVELOPMENT_SPEED`]); at the final step **RITC** crystallises the
    /// whole remaining gap, so cumulative development over the account's life is
    /// exactly the initial estimation error and total capital impact is the true
    /// ultimate.
    pub fn develop(&mut self) -> f64 {
        if self.is_closed() {
            return 0.0;
        }
        self.age += 1;
        let target = if self.is_closed() {
            self.true_outstanding
        } else {
            self.booked + RESERVE_DEVELOPMENT_SPEED * (self.true_outstanding - self.booked)
        };
        let movement = target - self.booked;
        self.booked = target;
        self.result -= movement;
        movement
    }
}

/// A demand-side **insured** in the market: an asset to cover, a risk-aversion
/// loading (its WTP is risk-aversion × expected loss), and the broker it places
/// through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarketInsured {
    pub asset: Asset,
    pub risk_aversion: f64,
    pub broker: BrokerId,
    /// The risk's **loss record**, accumulated year after year and presented by
    /// its broker with every submission. It grows whether or not the risk bought
    /// cover — the asset burns either way — and every syndicate quoting the risk
    /// sees exactly this record.
    pub loss_record: LossRecord,
}

/// The **insured population**: the market-level distribution a cohort of insureds
/// is drawn from — the demand-side counterpart of the [`CatBeliefPopulation`],
/// held as its own parameter so the dispersion of the risks can be varied with
/// everything else pinned.
///
/// Its **population spread** is one fractional half-width applied to each
/// dimension an insured differs on — how big its asset is, how loss-prone that
/// asset is, and how much it will pay to be rid of the risk. Every draw is
/// mean-preserving, so the spread scatters the population without moving its
/// average: at any spread the mean sum insured and mean risk aversion are the
/// values configured here and the mean loss-proneness is exactly 1, i.e. the
/// market [`AttritionalPeril`] remains the population's average hazard. Zero
/// spread reproduces a cohort of carbon copies.
///
/// The **hazard spread** is held as its own field because loss-proneness is the
/// one dimension no agent can see: pinning it while the observable dispersion
/// runs (or the reverse) is the controlled experiment that shows the pricing and
/// placement path never reads the truth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InsuredPopulation {
    /// Population mean sum insured.
    pub mean_sum_insured: f64,
    /// Population mean risk aversion (the WTP loading on expected loss).
    pub mean_risk_aversion: f64,
    /// The **population spread**: the fractional half-width of the mean-preserving
    /// uniform dispersion of the *observable* dimensions — sum insured and risk
    /// aversion. `0.0` is a homogeneous population; `0.4` scatters each insured
    /// over `±40%` of the population average.
    pub spread: f64,
    /// The **hazard spread**: the same half-width on the asset's own
    /// loss-proneness, the dimension that is substrate truth.
    pub hazard_spread: f64,
    /// The seed of the population's own generator, so drawing the cohort is
    /// independent of every underwriting draw: changing a spread changes the
    /// risks and nothing else about the world they are offered into.
    pub seed: u64,
}

impl InsuredPopulation {
    /// A population of carbon copies: today's market, and the zero of both knobs.
    pub fn homogeneous(mean_sum_insured: f64, mean_risk_aversion: f64) -> Self {
        InsuredPopulation {
            mean_sum_insured,
            mean_risk_aversion,
            spread: 0.0,
            hazard_spread: 0.0,
            seed: 0,
        }
    }

    /// The same population dispersed on every dimension at one spread — the
    /// single knob a scenario turns.
    pub fn dispersed(self, spread: f64, seed: u64) -> Self {
        InsuredPopulation {
            spread,
            hazard_spread: spread,
            seed,
            ..self
        }
    }

    /// Draw a cohort of `count` insureds in `territory`, brokers rotating across
    /// `n_brokers` as they always have.
    ///
    /// Each dimension is drawn as an evenly spaced ladder over the spread and then
    /// shuffled independently of the others, so the cohort's mean is **exactly**
    /// the population average however few insureds there are — a thirty-risk
    /// market cannot accidentally be a market of expensive risks — while size,
    /// loss-proneness and risk aversion stay uncorrelated. Each dimension consumes
    /// its own shuffle whatever its spread is set to, so moving one spread leaves
    /// the other dimensions exactly where they were.
    pub fn cohort(
        &self,
        count: usize,
        territory: Territory,
        n_brokers: usize,
        rng: &mut Rng,
    ) -> Vec<MarketInsured> {
        let ladder = |mean: f64, spread: f64, rng: &mut Rng| -> Vec<f64> {
            let mut rungs: Vec<f64> = (0..count)
                .map(|i| {
                    let quantile = (i as f64 + 0.5) / count.max(1) as f64;
                    mean * (1.0 + spread * (2.0 * quantile - 1.0))
                })
                .collect();
            // Fisher-Yates, so the ladder carries no order across dimensions.
            for i in (1..rungs.len()).rev() {
                let j = (rng.uniform() * (i + 1) as f64) as usize;
                rungs.swap(i, j.min(i));
            }
            rungs
        };
        let sums_insured = ladder(self.mean_sum_insured, self.spread, rng);
        let pronenesses = ladder(1.0, self.hazard_spread, rng);
        let aversions = ladder(self.mean_risk_aversion, self.spread, rng);
        (0..count)
            .map(|i| MarketInsured {
                asset: Asset {
                    sum_insured: sums_insured[i],
                    territory,
                    loss_proneness: pronenesses[i],
                },
                risk_aversion: aversions[i],
                broker: BrokerId(i % n_brokers.max(1)),
                loss_record: LossRecord::UNRATED,
            })
            .collect()
    }
}

/// One **territory market**: the true catastrophe process (owned by the substrate,
/// seen by no agent) and the cohort of insureds seeking cover in the zone.
#[derive(Debug, Clone)]
pub struct TerritoryMarket {
    pub territory: Territory,
    pub peril: CatastrophePeril,
    pub insureds: Vec<MarketInsured>,
}

/// The per-year diagnostic readings the CSV emission and the HITL cycle read are
/// built from — one row per simulated year.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YearReport {
    /// Zero-based simulation year this row reports (the run's first year is `0`).
    pub year: usize,
    /// Mean AvT multiplier across solvent syndicates.
    pub mean_avt: f64,
    /// Population standard deviation of AvT across solvent syndicates — the spread
    /// of asks the heterogeneous genomes settle at.
    pub avt_spread: f64,
    /// The effective market rate achieved: premium-weighted `AP / TP` over the
    /// year's bound placements (1.0 = priced exactly at the technical floor).
    pub rate_index: f64,
    /// The **combined ratio** on §6's definition: the loss ratio plus the expense
    /// ratio, both over net earned premium — the headline whose split between
    /// major-cat and benign years is the cycle diagnostic. §6's NEP is gross written
    /// premium less outward reinsurance ceded, so the expenses (the expense
    /// ratio on what the insureds paid) are a cost read against it, not a
    /// deduction from it: NEP is `premium_net_of_expenses` with the expenses added back.
    /// Zero in a year that earned nothing.
    pub combined_ratio: f64,
    /// The **loss ratio**: calendar-year incurred losses, net of reinsurance,
    /// over the same net earned premium. `combined_ratio` less this is the
    /// expense ratio. Zero in a year that earned nothing.
    pub loss_ratio: f64,
    /// Number of syndicates still solvent at year-end (the population that sets
    /// the AvT and headroom aggregates above).
    pub solvent_count: usize,
    /// Syndicates formed at the start of this year — lagged capital coming online
    /// along the supply curve (P6). Zero in a market with no capital supply wired.
    pub entrants: usize,
    /// Syndicates that hit the **zero floor this year** — solvent at the year's
    /// opening and in runoff at its close. The clustering of this count in time is
    /// what makes a correlated failure visible as *systemic* rather than as a run
    /// of unlucky individuals (P14).
    pub insolvencies: usize,
    /// Mean post-distribution capacity headroom across solvent syndicates.
    pub mean_headroom: f64,
    /// Number of true catastrophe events across all territories this year.
    pub cat_events: usize,
    /// Number of layers bound this year.
    pub placements: usize,
    /// Mean number of subscribing syndicates on a layer bound this year — the
    /// **panel-size** reading. Granularity is what lets placement share move across
    /// a panel and what gives herding (P3) a population of followers to cluster:
    /// a two-member panel has nowhere for share to move. Zero in a year that bound
    /// nothing.
    pub mean_panel_size: f64,
    /// Mean **placed portion** of a layer bound this year: how much of the limit the
    /// panel actually subscribed. Below `1.0` is partial placement — the insured
    /// retains or restructures the unplaced remainder. At Lloyd's-scale lines a
    /// layer fills only if enough followers subscribe, so this is a standing
    /// reading, not an edge case. Zero in a year that bound nothing.
    pub mean_placed_portion: f64,
    /// Subscriptions bound this year at a firm order **below the subscriber's own
    /// technical view** — a follower writing at the lead's terms on the strength of
    /// who set them. Zero in a market with no price herding; it is the direct
    /// reading of herding (P3) propagating a lead's price across the panel.
    pub concessive_subscriptions: usize,
    /// Insureds that bought **no cover at all** this year — priced out of every
    /// band they were offered, or offered nothing that placed. Read it with its
    /// **narrow meaning**: it counts outright exits only. Because
    /// [`restructure_tower`] sheds the worst value-for-money band first, a risk
    /// surcharged past its budget usually *shrinks its tower* rather than leaving,
    /// and that response never reaches this counter. `limit_bound` against
    /// `limit_offered` is the observable that sees it.
    pub insured_declines: usize,
    /// The **limit the market put in front of the insureds** this year: for every
    /// band that formed a panel, the band limit times the portion the panel
    /// subscribed. The denominator of the band-shedding reading.
    pub limit_offered: f64,
    /// What the market **asked for the whole offered tower** as a fraction of the
    /// **willingness-to-pay** it was asked against, summed over the risks that were
    /// offered anything. Below `1.0` the pool can buy everything it was shown and
    /// still has slack — the room a surcharge must climb through before it prices
    /// a risk out; above `1.0` the tower cannot be bought whole and bands shed.
    /// Zero in a year that offered nothing.
    pub offered_price_to_wtp: f64,
    /// The **attritional share of the loss cost** the market offered cover on this
    /// year: the attritional expectation over the total (attritional + catastrophe)
    /// expectation, across the bands that formed a panel. The experience modifier
    /// scopes to the attritional component only — a cat loss cost is model-anchored
    /// and never experience-updated — so this is the ceiling on how far a
    /// surcharge can move a quoted price. Zero in a year that offered nothing.
    pub attritional_share: f64,
    /// The **limit the insureds actually kept**: the same figure restricted to the
    /// bands that survived [`restructure_tower`]. Below `limit_offered` is a pool
    /// that has shed cover under price without necessarily declining anything
    /// (P9, and the quantity elasticity that damps the cycle, P1).
    pub limit_bound: f64,
    /// The **burning cost of the pool the market actually took on** this year:
    /// the mean realised-over-expected on the broker-presented loss records of the
    /// risks bound, weighted by the **attritional exposure** each placement carried
    /// (the band's benchmark loss cost times the portion placed). `1.0` is a market
    /// carrying exactly the population's average hazard; below it is a market that
    /// has selected the better risks and left the worse ones to retain their own
    /// losses. Weighting by attritional exposure is what makes it a *self-selection*
    /// reading rather than a headcount: a chronic risk that restructures its
    /// attritional band away has left the pool even though it still buys a cat
    /// layer. Zero in a year that took on no attritional exposure at all.
    pub pool_burning_cost: f64,
    /// Total premium the syndicates kept this year, after the expense ratio
    /// came off what the insureds paid. Neither gross written premium
    /// (`written_premium`) nor net earned premium (`net_earned_premium`): the
    /// expenses are a cost read against NEP, not a deduction from it.
    pub premium_net_of_expenses: f64,
    /// **Net earned premium** on §6's definition: `premium_net_of_expenses` with the
    /// expenses added back (gross written premium less outward reinsurance).
    /// The base of `combined_ratio`, `loss_ratio` and `attritional_loss_ratio`,
    /// and of the catastrophe ratio the major-cat split reads (C6, C7, C9).
    pub net_earned_premium: f64,
    /// Total incurred losses this year, **net** of reinsurance recoveries — the
    /// figure the combined ratio and the total-return signal read.
    pub incurred_losses: f64,
    /// Total **gross** incurred losses this year, before outward reinsurance. Equal
    /// to `incurred_losses` in a market with no reinsurance wired.
    pub gross_incurred_losses: f64,
    /// Reinsurance premium ceded out by primaries this year.
    pub ceded_premium: f64,
    /// Reinsurance recoveries actually received by primaries this year.
    pub reinsurance_recoveries: f64,
    /// Recoveries that were **due but not paid** because a reinsurer ran out of
    /// capital: the channel by which a reinsurer's failure reaches its cedents.
    /// The ceding primaries retain this.
    pub reinsurance_shortfall: f64,
    /// How many **distinct primaries** were left short by a reinsurer this year.
    /// A count above one is the correlated secondary shock itself: several cedents
    /// losing an expected recovery in the same instant because they were relying on
    /// the same balance sheet.
    pub cedents_short: usize,
    /// Reinsurers still solvent at year-end. Zero in a market with no reinsurance.
    pub solvent_reinsurers: usize,
    /// The exogenous market yield this year's investment return was earned at
    /// Zero in a market with no yield process wired.
    pub yield_rate: f64,
    /// Total investment income credited to capital this year — the second half of
    /// the total-return signal agents act on.
    pub investment_income: f64,
    /// Net reserve development booked this year across the market: positive is
    /// adverse (prior years strengthening — a lagged shock with no fresh cat),
    /// negative is favourable (releases). Included in `incurred_losses`.
    pub reserve_development: f64,
    /// Total IBNR still booked on open underwriting years at year-end.
    pub outstanding_reserves: f64,
    /// Profit paid out to providers this year. Only **closed** underwriting years
    /// distribute, so this is zero until the first account reaches RITC.
    pub distributions: f64,
    /// Idle capital **released** to providers this year: what sat above each
    /// syndicate's release level × what its book needs, after the distribution.
    /// Apart from `distributions`, since it returns capital whatever its origin.
    pub releases: f64,
    /// The **genome distribution** at year-end, across the solvent population —
    /// the traits selection acts on, so a long run's convergence toward its
    /// attractor is legible from the emission itself (P12).
    pub mean_hurdle_rate: f64,
    /// Population standard deviation of the hurdle rate: the *width* of the genome
    /// distribution, which is what tells a diffusing population from a converged
    /// one.
    pub hurdle_rate_spread: f64,
    /// Mean share-appetite across the solvent population.
    pub mean_share_appetite: f64,
    /// Mean reserving bias across the solvent population — negative is a market
    /// that has selected for optimistic reserving.
    pub mean_reserving_bias: f64,
    /// Mean herding susceptibility across the solvent population.
    pub mean_herding_susceptibility: f64,
    /// Mean release level across the solvent population: how much capital,
    /// as a multiple of what its book needs, the market chooses to keep.
    pub mean_release_level: f64,
    /// **Total insured value**: the sum insured across every insured in the
    /// market's cohort, whether or not it bought cover this year (the domain's
    /// definition, `docs/lloyds/README.md` §1). The exposure base the calibration
    /// hypotheses C1 and C3 are read per unit of.
    pub tiv: f64,
    /// **Written premium**: what the insureds paid for the cover bound this year,
    /// the firm order on each bound layer times the portion placed, before the
    /// expense ratio comes off. `premium_net_of_expenses` is what the
    /// syndicates keep; this is the insured's side of the same placements, the
    /// numerator of the effective rate on line (C3).
    pub written_premium: f64,
    /// The year's **catastrophe insured loss**: what the bound layers owed on this
    /// year's catastrophe events, across their panels (paid plus any shortfall an
    /// insolvent member left to the Central Fund). Gross of outward reinsurance and
    /// before reserving: the loss as it occurred, not as it was booked, so it is
    /// not a component of `incurred_losses`. The numerator of C1 and the quantity
    /// C2 reads the spread of.
    pub cat_losses: f64,
    /// The year's **attritional insured loss**, on the same basis as
    /// `cat_losses`: what the bound layers owed on this year's attritional
    /// claims.
    pub attritional_losses: f64,
    /// The **attritional loss ratio** on §6's base: `attritional_losses` over
    /// net earned premium, the combined ratio's base (`premium_net_of_expenses` with the
    /// expenses added back). With no outward reinsurance, as in the reference
    /// market, that is gross earned premium, the basis C4's gross range is on.
    /// The quantity C4 reads. Zero in a year that earned nothing.
    pub attritional_loss_ratio: f64,
    /// **Renewal retention**: of the lines written last year (one syndicate's
    /// share of one insured's band), the share the same syndicate writes again
    /// this year on the same band — a syndicate's own retention rate, pooled
    /// across the market and counted per line. A shed band, a lost insured and a
    /// syndicate replaced on the panel all count against it. The quantity P5
    /// reads. Zero in the first year, which has nothing expiring.
    pub renewal_retention: f64,
    /// **Band renewal**: of the lines written last year, the share whose band
    /// (the same insured's same band) is bound again this year, by any
    /// syndicate — the demand side of renewal retention. Counted per line, so
    /// `renewal_retention / band_renewal` is exactly the retention on renewed
    /// bands, the panel side. The quantity C8 reads: whether an insured's
    /// account renewed at all, the whole-account retention §6's figure counts.
    /// Zero in the first year, which has nothing expiring.
    pub band_renewal: f64,
    /// The **Central Fund's balance** at year-end: what the levies and the
    /// releases of syndicates on the floor have built, less what it has paid for
    /// failed syndicates.
    pub central_fund_balance: f64,
    /// The **Central Fund levy** charged this year: [`CENTRAL_FUND_RATE`] on
    /// every primary's gross written premium (`written_premium`), debited from
    /// capital. It is not in `premium_net_of_expenses`, so the combined ratio excludes it.
    pub central_fund_levy: f64,
    /// What the Central Fund **paid** this year on the claims of syndicates on
    /// the zero floor: their shares of in-force layers they could not meet.
    pub central_fund_payments: f64,
    /// What those claims left **unpaid** because the fund ran dry. It stays with
    /// the insureds: the model has no call on members to replenish the fund.
    pub central_fund_unpaid: f64,
    /// What syndicates on the zero floor **released** to the Central Fund this
    /// year: every credit they would have taken (investment income, favourable
    /// reserve movements, recoveries, reinstatement premium). The floor is
    /// absorbing, so a syndicate in runoff keeps none of it.
    pub central_fund_releases: f64,
    /// The **capital of the solvent syndicates** at year-end, summed: what they
    /// hold after the year's losses, development and distributions. The
    /// numerator of the market's solvency ratio (C11).
    pub solvent_capital: f64,
    /// Their **1-in-200 net underwriting loss**, summed: each solvent
    /// syndicate's own believed one-year loss at the [`SOLVENCY_RETURN_PERIOD`]
    /// over its year-end book, catastrophe and attritional together, net of its
    /// outward treaty and less the net premium the book carries: its premium
    /// risk, the model's counterpart of the premium-risk part of a syndicate's
    /// SCR. The denominator of C11.
    pub solvent_tail_loss: f64,
    /// Their **capital requirement** on their year-end books, summed: each
    /// solvent syndicate's [`LLOYDS_UPLIFT`] × buffer × its 1-in-200, the one
    /// figure its writing limit and headroom read. Over
    /// `solvent_capital`, how much of the capital the books actually require.
    pub solvent_requirement: f64,
    /// The **capital they opened with**, summed: a founder's opening capital, an
    /// entrant's entrant capital. Over it, `solvent_capital` reads how far
    /// capital has grown since each syndicate formed.
    pub solvent_opening_capital: f64,
    /// The **requirement on their opening books**, summed: each one's target
    /// line on every risk in the market, under its own genome (zero for a
    /// founder whose capital was not sized by the opening rule). Over it,
    /// `solvent_opening_capital` reads what the opening rule's line term adds,
    /// and it over `solvent_requirement` how much thinner the books written
    /// are than the books capital was sized for.
    pub solvent_opening_requirement: f64,
    /// The **capital this year's entrants opened with**, summed: what entry
    /// added to the market's capital, beside what the market's result kept.
    pub entrant_capital: f64,
}

/// The return period of the tail loss the market's solvency ratio is read over
/// (`solvent_tail_loss`): 1-in-200, the one-year 99.5% of Lloyd's SCR.
pub const SOLVENCY_RETURN_PERIOD: f64 = 200.0;

/// A bound tower for one insured, held through the loss phase: the asset it covers
/// and the placed reinstatement layers (one per kept band).
struct InsuredPlacement {
    /// Which insured in the territory's cohort this tower belongs to, so the
    /// year's realised attritional loss can be written back onto that risk's own
    /// loss record.
    insured: usize,
    asset: Asset,
    layers: Vec<ReinstatementLayer>,
}

/// Monte-Carlo trials an insured uses to value its own expected loss (for WTP).
const DEMAND_TRIALS: usize = 80;

/// The syndicates writing each band of each insured's tower in one year, indexed
/// `[territory][insured][band]`: the lines renewal retention compares year on year.
type Lines = Vec<Vec<[Vec<SyndicateId>; 2]>>;

/// The **annual market engine**. Holds the syndicate agents, their persistent
/// capital roster, the brokers, the territory markets, and the shared attritional
/// peril, and steps the whole market forward one year at a time.
#[derive(Debug, Clone)]
pub struct Market {
    agents: Vec<SyndicateAgent>,
    capitals: Vec<Syndicate>,
    brokers: Vec<Broker>,
    territories: Vec<TerritoryMarket>,
    attritional: AttritionalPeril,
    expense_ratio: f64,
    panel_size: usize,
    rng: Rng,
    year: usize,
    /// The capital-supply regime, if this market has endogenous entry wired (P6).
    capital_supply: Option<CapitalSupply>,
    /// Capital that has committed but not yet finished forming: `(year it can
    /// first trade, amount)`.
    forming: Vec<(usize, f64)>,
    /// Committed capital not yet large enough to found a syndicate — it waits in
    /// the formation queue and joins the next tranche that can fund one.
    unformed_capital: f64,
    /// The exogenous market-yield regime, if this market has investment income
    /// wired, together with the current rate and the path's own generator.
    investment: Option<(YieldProcess, f64, Rng)>,
    /// The **reinsurers**. They are syndicate agents in every respect — the
    /// same finite capital with its hard zero floor, the same portfolio tail
    /// measure over a net book of zone lines, the same TP-style pricing, the same
    /// insolvency-into-runoff lifecycle — and are held in their own roster only
    /// because what they write is *other syndicates' aggregate losses* rather than
    /// single assets. A separate reinsurer class would be redundant.
    reinsurers: Vec<SyndicateAgent>,
    reinsurer_capitals: Vec<Syndicate>,
    /// How primaries structure and place their outward programme, if wired.
    programme: Option<ReinsuranceProgramme>,
    /// Last year's lines: the subscribers on every band bound, indexed
    /// `[territory][insured][band]`. What this year's renewals are compared with
    /// for `renewal_retention`. Empty before the first year.
    last_lines: Lines,
    /// Lloyd's **Central Fund**: levied on every primary's gross written premium
    /// at [`CENTRAL_FUND_RATE`], it pays the claims a syndicate on the floor
    /// cannot. Reinsurers are not Lloyd's members here, so they neither pay the
    /// levy nor draw on it. It opens empty.
    central_fund: CentralFund,
}

impl Market {
    /// Assemble a market. Each agent's `initial_capital` seeds the persistent
    /// capital roster; capital carries over between years with no re-endowment.
    pub fn new(
        agents: Vec<SyndicateAgent>,
        brokers: Vec<Broker>,
        territories: Vec<TerritoryMarket>,
        attritional: AttritionalPeril,
        expense_ratio: f64,
        panel_size: usize,
        rng: Rng,
    ) -> Self {
        let capitals = agents
            .iter()
            .map(|a| Syndicate::with_capital(a.initial_capital))
            .collect();
        Market {
            agents,
            capitals,
            brokers,
            territories,
            attritional,
            expense_ratio,
            panel_size,
            rng,
            year: 0,
            capital_supply: None,
            forming: Vec::new(),
            unformed_capital: 0.0,
            investment: None,
            reinsurers: Vec::new(),
            reinsurer_capitals: Vec::new(),
            programme: None,
            last_lines: Vec::new(),
            central_fund: CentralFund::with_balance(0.0),
        }
    }

    /// The Central Fund's current balance.
    pub fn central_fund_balance(&self) -> f64 {
        self.central_fund.balance()
    }

    /// Wire the **exogenous market yield** (read by P1.3 and P1.4) onto the market: from here on,
    /// each year capital and premium float earn an investment return at the
    /// prevailing rate, the income credits capital, and it joins the underwriting
    /// result in the total-return signal that drives distributions and entry.
    ///
    /// The path is drawn from its own generator, seeded off the process, so it is
    /// independent of every underwriting draw — shifting the yield regime while
    /// holding the market seed leaves the underwriting world untouched, which is
    /// what makes the high-yield/low-yield comparison a controlled experiment.
    pub fn with_yield_process(mut self, process: YieldProcess) -> Self {
        let rng = Rng::seeded(process.seed);
        self.investment = Some((process, process.initial, rng));
        self
    }

    /// The market's exogenous yield regime, if investment income is wired.
    pub fn yield_process(&self) -> Option<YieldProcess> {
        self.investment.as_ref().map(|(p, _, _)| *p)
    }

    /// Wire **endogenous entry** (P6) onto the market: from here on, each year-end
    /// reads the market's own realised return on capital, commits whatever the
    /// rising supply curve offers at that return, and instantiates the resulting
    /// syndicates once they clear the formation lag. Without a supply the pool
    /// only ever shrinks (through insolvency).
    pub fn with_capital_supply(mut self, supply: CapitalSupply) -> Self {
        self.capital_supply = Some(supply);
        self
    }

    /// Wire **outward reinsurance** onto the market: a shared pool of
    /// finite-capital `reinsurers` and the `programme` every primary buys at
    /// renewal. From here on each primary cedes a layer of its own aggregate
    /// portfolio loss, its exposure limits bind on the resulting net figure, and a
    /// reinsurer that runs out of capital stops paying — stripping the expected
    /// recovery from every primary on its panels at once.
    ///
    /// The reinsurers are ordinary [`SyndicateAgent`]s: same genome, same capital
    /// with its zero floor, same portfolio tail measure, same runoff on insolvency.
    pub fn with_reinsurance(
        mut self,
        programme: ReinsuranceProgramme,
        reinsurers: Vec<SyndicateAgent>,
    ) -> Self {
        self.reinsurer_capitals = reinsurers
            .iter()
            .map(|a| Syndicate::with_capital(a.initial_capital))
            .collect();
        self.reinsurers = reinsurers;
        self.programme = Some(programme);
        self
    }

    /// How many reinsurers are in the shared pool.
    pub fn reinsurer_count(&self) -> usize {
        self.reinsurers.len()
    }

    /// A reinsurer's current capital balance. Zero means it is in runoff and pays
    /// nothing more on the treaties it wrote.
    pub fn reinsurer_capital(&self, id: SyndicateId) -> f64 {
        self.reinsurer_capitals[id.0].capital()
    }

    /// A reinsurer's current AvT multiplier — the ask it quotes treaties at, over
    /// its own technical premium. It moves on exactly the same headroom channel a
    /// primary's does.
    pub fn reinsurer_avt(&self, id: SyndicateId) -> f64 {
        self.reinsurers[id.0].avt
    }

    /// The recoveries a primary was due but never received, accumulated over the
    /// run — what counterparty failure alone has cost it.
    pub fn retained_shortfall(&self, id: SyndicateId) -> f64 {
        self.agents[id.0].retained_shortfall
    }

    /// A primary's outward treaty for the year just placed, if it buys cover.
    pub fn treaty(&self, id: SyndicateId) -> Option<&ReinsuranceTreaty> {
        self.agents[id.0].treaty.as_ref()
    }

    /// The market's capital-supply regime, if endogenous entry is wired (P6).
    /// Set every syndicate's **reserving bias** — the founders' and the entrant
    /// population's alike — to a single value. The controlled-study lever for P13:
    /// holding the seed and every other genome trait fixed and moving only the
    /// bias makes the optimistic-vs-honest comparison genuinely other-things-equal.
    pub fn with_reserving_bias(mut self, bias: f64) -> Self {
        for agent in self.agents.iter_mut() {
            agent.genome.reserving_bias = bias;
        }
        if let Some(supply) = self.capital_supply.as_mut() {
            supply.population.centre.reserving_bias = bias;
        }
        self
    }

    /// Scale the market's **capital endowment** — the founders' balances and the
    /// entrant capital — by a common factor, leaving the insured cohort, the perils
    /// and every genome trait untouched. The distribution floor and the release
    /// level read what the syndicate's book needs, so they do not scale with the
    /// endowment.
    ///
    /// This is a scenario knob, not a phenomenon: it says how thickly the market is
    /// capitalised against the exposure it is asked to carry. The reference market
    /// is deliberately well capitalised, so it is the lever that says *how far from
    /// the edge* a given belief error leaves it.
    pub fn with_capital_scale(mut self, scale: f64) -> Self {
        for (i, agent) in self.agents.iter_mut().enumerate() {
            agent.initial_capital *= scale;
            self.capitals[i] = Syndicate::with_capital(self.capitals[i].capital() * scale);
        }
        if let Some(supply) = self.capital_supply.as_mut() {
            supply.entrant_capital *= scale;
        }
        self
    }

    /// Pin every syndicate's **credibility parameter `k`** — founders and the
    /// entrant population alike — to one value.
    ///
    /// The control lever for both experience-rating channels at once, because `k`
    /// is what turns accumulated evidence into weight: a very large `k` drives
    /// every `Z` to zero, so a risk's broker-presented loss record earns it no
    /// modifier (P9) and a syndicate's own book earns it no departure from the
    /// benchmark (P4). Running that arm against the reference is how much of an
    /// effect is the *rating mechanism* rather than the heterogeneity underneath
    /// it.
    pub fn with_credibility_k(mut self, k: f64) -> Self {
        for agent in self.agents.iter_mut() {
            agent.genome.pricing.credibility_k = k;
        }
        for reinsurer in self.reinsurers.iter_mut() {
            reinsurer.genome.pricing.credibility_k = k;
        }
        if let Some(supply) = self.capital_supply.as_mut() {
            supply.population.centre.pricing.credibility_k = k;
        }
        self
    }

    /// Pin every syndicate's **herding susceptibility** — founders and the entrant
    /// population alike — to one value. The control lever that keeps price herding
    /// (P3) and cat-model homogeneity (P14) separable: pinning it at zero removes
    /// the price channel entirely, so anything that survives is belief.
    pub fn with_herding_susceptibility(mut self, susceptibility: f64) -> Self {
        for agent in self.agents.iter_mut() {
            agent.genome.herding_susceptibility = susceptibility;
        }
        if let Some(supply) = self.capital_supply.as_mut() {
            supply.population.centre.herding_susceptibility = susceptibility;
        }
        self
    }

    /// Draw every syndicate's **cat model** from a [`CatBeliefPopulation`] (P14):
    /// the founders on the roster now *and* the entrant population alike, so a
    /// spread/bias sweep reaches the market's initial state and not merely the
    /// syndicates that arrive later.
    ///
    /// The bias is applied here, at construction, from the scenario's own knob —
    /// it is never a runtime channel from the substrate's truth to an agent. What
    /// makes the belief *wrong* is that the scenario centres the population on the
    /// true process and then offsets it; the agents themselves see nothing.
    ///
    /// Every draw consumes the same three uniforms whatever the knobs are set to,
    /// so two arms of a sweep differ in belief and in nothing else.
    pub fn with_cat_beliefs(mut self, beliefs: CatBeliefPopulation) -> Self {
        for agent in self.agents.iter_mut() {
            agent.genome.cat_model = beliefs.sample(&mut self.rng);
        }
        if let Some(supply) = self.capital_supply.as_mut() {
            supply.population.cat_belief = beliefs;
            supply.population.centre.cat_model = beliefs.biased_centre();
        }
        self
    }

    /// Scale the **catastrophe regime**: every territory's true cat frequency and
    /// every syndicate's *believed* frequency, moved by the same factor.
    ///
    /// Truth and belief move together deliberately. The knob is not a mispricing
    /// knob — that is [`with_cat_beliefs`](Self::with_cat_beliefs) — it is a
    /// **regime** knob, and the only thing it changes about the market is the
    /// **composition of the loss cost**: how much of what an insured is buying
    /// cover against is the attritional component experience rating (P9) is
    /// allowed to rate, and how much is the model-anchored catastrophe component it
    /// is not. It consumes nothing from the market's generator, so `1.0` is the
    /// market it was applied to, year for year.
    pub fn with_cat_frequency_scale(mut self, scale: f64) -> Self {
        for tm in self.territories.iter_mut() {
            tm.peril.annual_frequency *= scale;
        }
        for agent in self.agents.iter_mut() {
            agent.genome.cat_model.annual_frequency *= scale;
        }
        for reinsurer in self.reinsurers.iter_mut() {
            reinsurer.genome.cat_model.annual_frequency *= scale;
        }
        if let Some(supply) = self.capital_supply.as_mut() {
            supply.population.centre.cat_model.annual_frequency *= scale;
            supply.population.cat_belief.centre.annual_frequency *= scale;
        }
        self
    }

    /// Redraw every territory's cohort of insureds from an [`InsuredPopulation`]:
    /// the risks in the market become genuinely different risks, dispersed in
    /// size, in willingness-to-pay, and in the loss-proneness of the asset itself.
    ///
    /// Each territory keeps its cohort size and its territory; only the insureds
    /// change. The draw runs on the population's **own** generator, seeded off the
    /// population, so it consumes nothing from the market stream: at zero spread
    /// the market is the one it was before, run for run.
    pub fn with_insured_population(mut self, population: InsuredPopulation) -> Self {
        let mut rng = Rng::seeded(population.seed);
        let n_brokers = self.brokers.len();
        for tm in self.territories.iter_mut() {
            tm.insureds = population.cohort(tm.insureds.len(), tm.territory, n_brokers, &mut rng);
        }
        self
    }

    /// A syndicate's **opening book**: its target line on every risk in the
    /// market — what it would carry writing its own line on the whole cohort. The
    /// book founding capital is sized against (see [`opening_requirement`]).
    ///
    /// [`opening_requirement`]: Self::opening_requirement
    pub fn opening_book(&self, genome: &SyndicateGenome) -> NetBook {
        opening_book_on(&self.territories, genome)
    }

    /// The **capital requirement on a syndicate's opening book**: Lloyd's 1.35 ×
    /// its buffer × the 1-in-200 net underwriting loss of its
    /// [`opening_book`](Self::opening_book) under its own beliefs (its cat model,
    /// and the market attritional peril at the market's view of every risk, since
    /// it has no experience yet), gross (no programme is bought before the first
    /// renewal). The book carries no premium: none has been written. Read off
    /// believed years drawn on a fixed generator of their own, so it consumes
    /// nothing from the market stream and the same genome on the same market
    /// always opens at the same figure.
    pub fn opening_requirement(&self, genome: &SyndicateGenome) -> f64 {
        opening_requirement_on(&self.territories, &self.attritional, genome)
    }

    /// The **capital a syndicate opens with**: what its
    /// [`opening_book`](Self::opening_book) needs under both of its writing
    /// limits. That is its [`opening_requirement`](Self::opening_requirement)
    /// (the cat aggregate), or, where it is more, its largest opening line over
    /// its `line_fraction` (the per-risk line limit). The largest opening line is
    /// its target line on the largest risk's whole value, which is the line it
    /// writes on a band when it leads (`lead_line`), so a founder opened on the
    /// requirement alone could cover its 1-in-200 and still not lead the risk.
    pub fn opening_capital(&self, genome: &SyndicateGenome) -> f64 {
        genome
            .exposure
            .what_the_book_needs(&self.opening_book(genome), self.opening_requirement(genome))
    }

    /// Open every founder at its [`opening_capital`](Self::opening_capital),
    /// and size the capital entry funds each new syndicate with by the same rule
    /// for the population's central genome. Founding capital is then an initial
    /// condition the rules set, not a figure in currency; the warm-up washes it
    /// out. Apply after the insured population is drawn: the opening book is
    /// written on it.
    pub fn with_capital_at_opening_requirement(mut self) -> Self {
        let founding: Vec<f64> = self
            .agents
            .iter()
            .map(|a| self.opening_capital(&a.genome))
            .collect();
        for (i, capital) in founding.into_iter().enumerate() {
            self.agents[i].opening_requirement = self.opening_requirement(&self.agents[i].genome);
            self.agents[i].initial_capital = capital;
            self.capitals[i] = Syndicate::with_capital(capital);
        }
        if let Some(centre) = self.capital_supply.map(|s| s.population.centre) {
            let entrant = self.opening_capital(&centre);
            if let Some(supply) = self.capital_supply.as_mut() {
                supply.entrant_capital = entrant;
            }
        }
        self
    }

    /// Every insured in the market, across all territories — the demand side as
    /// the substrate holds it. A read-only window: the asset's loss-proneness is
    /// visible here because this is the substrate's own view, not an agent's.
    pub fn insureds(&self) -> impl Iterator<Item = &MarketInsured> {
        self.territories.iter().flat_map(|tm| tm.insureds.iter())
    }

    /// The market-wide **attritional peril**: the population average hazard every
    /// asset's own loss-proneness disperses around. The substrate's truth, exposed
    /// here for the substrate's own diagnostics — no agent reads it either.
    pub fn attritional_peril(&self) -> AttritionalPeril {
        self.attritional
    }

    /// Set (or clear) the market's **evolutionary parameters** (P12): how new
    /// capacity inherits its genome from the incumbents that are making money.
    ///
    /// Clearing it (`None`) puts entry back on the fixed population prior, which
    /// is what a *controlled* experiment on any other knob needs: with inheritance
    /// live, an entrant's genome is a function of the run's own history, so the
    /// population an arm is nominally holding fixed drifts underneath it.
    pub fn with_inheritance(mut self, inheritance: Option<Inheritance>) -> Self {
        if let Some(supply) = self.capital_supply.as_mut() {
            supply.inheritance = inheritance;
        }
        self
    }

    /// A syndicate's current **cat model** — its belief about the cat process, the
    /// thing the spread/bias knobs move. Never the truth.
    pub fn cat_model(&self, id: SyndicateId) -> CatModel {
        self.agents[id.0].genome.cat_model
    }

    /// A syndicate's herding susceptibility — the price channel, kept readable so
    /// a sweep can report the setting it actually ran at.
    pub fn herding_susceptibility(&self, id: SyndicateId) -> f64 {
        self.agents[id.0].genome.herding_susceptibility
    }

    /// The market's total booked IBNR across every syndicate's open underwriting
    /// years.
    pub fn outstanding_reserves(&self) -> f64 {
        self.agents.iter().map(|a| a.outstanding_reserves()).sum()
    }

    pub fn capital_supply(&self) -> Option<CapitalSupply> {
        self.capital_supply
    }

    /// How many syndicates are on the market's roster (solvent, in runoff, or
    /// newly formed) — it grows as lagged entrants come online.
    pub fn roster_size(&self) -> usize {
        self.agents.len()
    }

    /// The next year to be simulated (0 before the first [`step_year`](Self::step_year)).
    pub fn year(&self) -> usize {
        self.year
    }

    /// A syndicate's current capital balance.
    pub fn capital(&self, id: SyndicateId) -> f64 {
        self.capitals[id.0].capital()
    }

    /// A broker's current relationship score with a syndicate. A syndicate the
    /// broker has never traded with — every entrant, on the day it forms — scores
    /// zero.
    pub fn relationship(&self, broker: BrokerId, syndicate: SyndicateId) -> f64 {
        self.brokers[broker.0].relationship(syndicate)
    }

    /// A syndicate's **genome** — the vector of selectable parameters selection
    /// acts on. Read to observe how the population's genome distribution moves
    /// over a long run (P12).
    pub fn genome(&self, id: SyndicateId) -> SyndicateGenome {
        self.agents[id.0].genome
    }

    /// A syndicate's **track record**: the exponentially-weighted mean total
    /// return on capital it has earned, and the success measure inheritance
    /// weights entrants' parents by (P12).
    pub fn realised_return(&self, id: SyndicateId) -> f64 {
        self.agents[id.0].realised_return
    }

    /// A syndicate's **own book experience** in the attritional class: the
    /// exposure it has accumulated and how that book has run against the
    /// benchmark. It is what its credibility blend is built from (P4) — private to
    /// it, and never the broker-presented loss record that rates a risk (P9).
    pub fn book_experience(&self, id: SyndicateId) -> BookExperience {
        self.agents[id.0].book_experience
    }

    /// A syndicate's current AvT multiplier.
    pub fn avt(&self, id: SyndicateId) -> f64 {
        self.agents[id.0].avt
    }

    /// A syndicate's **panel share**: the fraction of all limit subscribed across
    /// the market in the year just stepped that this syndicate wrote. It is the
    /// direct reading of how placement share is distributed — and so of how it
    /// redistributes toward survivors when syndicates go into runoff and erodes
    /// again as entrants build broker relationships. Zero before the first year.
    pub fn panel_share(&self, id: SyndicateId) -> f64 {
        let written = |a: &SyndicateAgent| a.book.lines.iter().map(|l| l.net_limit).sum::<f64>();
        let total: f64 = self.agents.iter().map(written).sum();
        if total <= 0.0 {
            return 0.0;
        }
        written(&self.agents[id.0]) / total
    }

    /// A syndicate's current capacity headroom under its own book and beliefs.
    pub fn headroom(&self, id: SyndicateId) -> f64 {
        let agent = &self.agents[id.0];
        let mut rng = Rng::seeded(0x4845_4144 ^ id.0 as u64 ^ self.year as u64);
        agent.genome.exposure.capacity_headroom_net(
            &self.capitals[id.0],
            &agent.book,
            &agent.genome.cat_model,
            agent.treaty.as_ref().map(|t| &t.layer),
            &mut rng,
        )
    }

    /// Step the whole market forward one year and return the year's diagnostics:
    /// demand meets supply (firm-order subscription panels), within-year cat and
    /// attritional losses settle through the substrate cascade, and the year-end
    /// rolls (tally → distributions → AvT re-set off post-distribution headroom →
    /// relationship update → roll forward).
    pub fn step_year(&mut self) -> YearReport {
        let Market {
            agents,
            capitals,
            brokers,
            territories,
            attritional,
            expense_ratio,
            panel_size,
            rng,
            year,
            capital_supply,
            forming,
            unformed_capital,
            investment,
            reinsurers,
            reinsurer_capitals,
            programme,
            last_lines,
            central_fund,
        } = self;
        // The Central Fund's year: what it levied and received here; what it
        // paid and could not pay, the fund keeps itself.
        central_fund.open_year();
        let mut fund_levy = 0.0f64;
        let mut fund_released = 0.0f64;
        let expense_ratio = *expense_ratio;
        let panel_size = *panel_size;

        // --- Entry: capital that has cleared the formation lag comes online ----
        // Entrants are instantiated BEFORE renewal, so their first act is to
        // compete for this year's business. They arrive with fresh capital, a
        // genome drawn from the population distribution, an AvT on the technical
        // floor, and NO broker relationships — every broker's roster scores an
        // unknown syndicate zero, so an entrant is shortlisted rarely at first and
        // has to build its book over years (the relational half of the lag, P6).
        let mut entrants = 0usize;
        let mut entrant_capital = 0.0;
        if let Some(supply) = capital_supply.as_ref() {
            let ready: f64 = forming
                .iter()
                .filter(|(ready_year, _)| *ready_year <= *year)
                .map(|(_, amount)| *amount)
                .sum();
            forming.retain(|(ready_year, _)| *ready_year > *year);
            if supply.entrant_capital > 0.0 {
                let count = (ready / supply.entrant_capital).floor() as usize;
                // Success-weighted inheritance (P12): the pool capital can imitate
                // is the SOLVENT incumbents and their track records — a syndicate
                // in runoff has already been culled and cannot seed anything. With
                // no inheritance wired, or with nothing in the market making
                // money, the entrant falls back to the population prior.
                let pool: Vec<(SyndicateGenome, f64)> = match supply.inheritance {
                    Some(_) => agents
                        .iter()
                        .zip(capitals.iter())
                        .filter(|(_, capital)| capital.is_solvent())
                        .map(|(agent, _)| (agent.genome, agent.realised_return))
                        .collect(),
                    None => Vec::new(),
                };
                for _ in 0..count {
                    let genome = match supply.inheritance {
                        Some(inheritance) => inheritance.draw(&pool, &supply.population, rng),
                        None => supply.population.sample(rng),
                    };
                    let mut entrant = SyndicateAgent::new(supply.entrant_capital, genome);
                    // A reading of what its own opening book requires (#172):
                    // drawn on its own generator, so it moves nothing.
                    entrant.opening_requirement =
                        opening_requirement_on(territories, attritional, &genome);
                    agents.push(entrant);
                    capitals.push(Syndicate::with_capital(supply.entrant_capital));
                    entrants += 1;
                    entrant_capital += supply.entrant_capital;
                }
            }
        }

        // The year's exogenous market yield. It is advanced once per year off its
        // OWN generator, before anything underwrites, so the macro environment is
        // independent of every market draw. Nothing downstream reads it as a market
        // signal: it only sets the rate capital and float earn at.
        let yield_rate = match investment.as_mut() {
            Some((process, rate, yield_rng)) => {
                *rate = next_yield(*rate, process, yield_rng);
                *rate
            }
            None => 0.0,
        };

        // Opening capital: the base the year's return on capital is measured over,
        // and the balance that earns a full year of investment return.
        let opening_capitals: Vec<f64> = capitals.iter().map(|c| c.capital()).collect();
        let opening_capital: f64 = opening_capitals.iter().sum();

        // The book each primary carried into renewal, kept before the reset: it is
        // what the outward programme is quoted against. Reinsurance is bought at
        // renewal, ahead of the year's writing, so it can only be priced off the
        // exposure the primary is coming from — never off the book it has not
        // written yet, which would be circular. A primary with no prior book (a
        // founder in year 0, an entrant in its first year) is quoted on its
        // opening book instead: the book it sets out to write, fixed before the
        // year's writing like a prior book. Quoted on nothing, its treaty would
        // cost nothing and still recover on what it writes during the year.
        let prior_books: Vec<NetBook> = agents
            .iter()
            .map(|a| {
                if a.book.lines.is_empty() {
                    opening_book_on(territories, &a.genome)
                } else {
                    a.book.clone()
                }
            })
            .collect();

        for agent in agents.iter_mut() {
            agent.reset_year();
        }
        for reinsurer in reinsurers.iter_mut() {
            reinsurer.reset_year();
        }

        // --- The year's believed catastrophe years ----------------------------
        // Every syndicate draws its believed years ONCE, at renewal, and prices
        // and assesses the whole year off them. Two things follow. The cost
        // of a Monte-Carlo read stops scaling with the number of quotes, so a
        // trial count that can actually resolve the 1-in-200 the limits bind on is
        // affordable. And the syndicates competing for a band are compared on the
        // SAME simulated futures rather than independently-drawn ones, which is
        // where the noise that matters — the noise in the comparison — cancels
        // instead of merely averaging down.
        //
        // The samples are drawn over the market's whole territory list in a fixed
        // roster order, before any quoting, so the stream does not depend on who
        // quotes what; and the sample addresses zones by territory, so it does not
        // depend on the order a book lists them in either.
        //
        // The believed attritional years are drawn once for the year, for every
        // asset in the market whether or not anyone writes it, and every
        // syndicate's samples read them: they are exposure-free and belief-free
        // (a syndicate's view of a risk enters only when a line reads them), so
        // one draw serves the market, fixed before any quoting, and the
        // syndicates are compared on the same attritional futures. They come off
        // a fork of the market's generator, which leaves its own stream where it
        // was: the catastrophes, the routing and every other draw of the year are
        // the same whatever the number of believed years or assets. A reinsurer's
        // book is primaries' portfolios, never an insured asset, so its samples
        // read none.
        let sample_zones: Vec<Territory> = territories.iter().map(|t| t.territory).collect();
        let asset_offsets = asset_offsets(territories);
        let assets: usize = territories.iter().map(|t| t.insureds.len()).sum();
        let believed_years = agents
            .iter()
            .map(|a| {
                a.genome
                    .exposure
                    .tail_trials
                    .max(a.genome.pricing.tail_trials)
            })
            .max()
            .unwrap_or(0);
        let attritional_years = AttritionalYears::draw(
            believed_years,
            assets,
            &mut rng.fork(ATTRITIONAL_BELIEF_SALT),
        );
        let peril: &AttritionalPeril = attritional;
        let beliefs: Vec<YearBeliefs> = agents
            .iter()
            .map(|a| {
                YearBeliefs::draw(
                    &a.genome,
                    &sample_zones,
                    Some((peril, &attritional_years)),
                    rng,
                )
            })
            .collect();
        let reinsurer_beliefs: Vec<YearBeliefs> = reinsurers
            .iter()
            .map(|a| YearBeliefs::draw(&a.genome, &sample_zones, None, rng))
            .collect();

        // --- Outward reinsurance renews ---------------------------------------
        // Each solvent primary buys a layer on its own aggregate portfolio loss,
        // sized off its CURRENT capital, from a panel drawn out of the shared
        // reinsurer pool. The panels deliberately OVERLAP: the pool is small and
        // every reinsurer sits on several primaries' treaties, which is the
        // structure a correlated counterparty shock needs — with a private reinsurer
        // per primary there is nothing to transmit.
        if let Some(programme) = programme.as_ref() {
            place_outward_programmes(
                programme,
                agents,
                capitals,
                reinsurers,
                reinsurer_capitals,
                &prior_books,
                &reinsurer_beliefs,
            );
        }

        // --- Placement (renewal): the annual cohort places its towers ----------
        let mut placements: Vec<Vec<InsuredPlacement>> = Vec::with_capacity(territories.len());
        let mut bound_layers = 0usize;
        // Subscriptions written at a firm order below the subscriber's own price —
        // the herding channel (P3) in the act of propagating the lead's terms.
        let mut concessive_subscriptions = 0usize;
        // The panel-composition tally: subscribers summed over bound layers.
        let mut panel_members = 0usize;
        let mut placed_portions = 0.0f64;
        // The self-selection readout (P9): the attritional exposure the market takes
        // on, and how heavily the risks carrying it have been burning. Accumulated
        // at binding, off the records as the brokers presented them.
        let mut pool_exposure = 0.0f64;
        let mut pool_burden = 0.0f64;
        // The band-shedding readout (P9): the limit the market actually put in
        // front of the insureds, and how much of it they kept. A risk that sheds
        // its worst-value band still buys, so this — not `insured_declines` —
        // is what sees a pool contract under price.
        let mut limit_offered = 0.0f64;
        let mut limit_bound = 0.0f64;
        // The headroom readout (P9): what the market asked for the whole tower it
        // offered, against the willingness-to-pay it was offered against. It is
        // the distance a surcharge has to climb before it prices anyone out.
        let mut offered_price = 0.0f64;
        let mut offered_wtp = 0.0f64;
        // The rateable-share readout (P9): how much of the loss cost the market
        // offered cover on is ATTRITIONAL — the only component an experience
        // modifier may touch, cat being model-anchored. It bounds how far a
        // surcharge can move a price at all.
        let mut offered_attritional_cost = 0.0f64;
        let mut offered_loss_cost = 0.0f64;
        let mut sum_ap = 0.0; // premium-weighted actual premium (rate index numerator)
        let mut sum_tp = 0.0; // premium-weighted technical premium (denominator)
        // The renewal readout (P5): who writes each band bound this year, compared
        // with last year's lines once the year is placed.
        let mut lines: Lines = territories
            .iter()
            .map(|tm| vec![[Vec::new(), Vec::new()]; tm.insureds.len()])
            .collect();

        for (ti, tm) in territories.iter().enumerate() {
            let truth = CatModel {
                annual_frequency: tm.peril.annual_frequency,
                min_damage_fraction: tm.peril.min_damage_fraction,
                tail_alpha: tm.peril.tail_alpha,
            };
            let mut territory_placements: Vec<InsuredPlacement> = Vec::new();

            for (insured_index, insured) in tm.insureds.iter().enumerate() {
                let si = insured.asset.sum_insured;
                // A two-band tower: a primary `[0, si/2]` and an excess `[si/2, si]`.
                // Both carry one reinstatement, so a clustered second event triggers
                // within-year hardening.
                let bands = [
                    Layer {
                        attachment: 0.0,
                        limit: si / 2.0,
                    },
                    Layer {
                        attachment: si / 2.0,
                        limit: si / 2.0,
                    },
                ];
                let terms = ReinstatementTerms {
                    count: 1,
                    factor: 1.0,
                };

                // Form a panel for each band, collecting the insured's offers.
                struct BandPanel {
                    /// The band's position in the tower (0 primary, 1 excess).
                    band_index: usize,
                    band: Layer,
                    panel: Panel,
                    firm_order: f64,
                    lead_tp: f64,
                    shortlist: Vec<SyndicateId>,
                    /// Each follower's OWN price on the band, kept so a subscription
                    /// written below the follower's own technical view — the
                    /// propagation of the lead's price (P3) — is countable.
                    follower_views: Vec<(SyndicateId, f64)>,
                    /// The industry benchmark attritional loss cost on the band —
                    /// what a share of it is expected to burn, and so the exposure
                    /// base each subscriber's own book experience accumulates.
                    attritional_benchmark: f64,
                }
                let mut band_panels: Vec<BandPanel> = Vec::new();
                let mut offers: Vec<TowerLayerOffer> = Vec::new();
                let mut expected_total = 0.0;

                for (band_index, band) in bands.into_iter().enumerate() {
                    let capable: Vec<SyndicateId> = capitals
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.is_solvent())
                        .map(|(i, _)| SyndicateId(i))
                        .collect();
                    if capable.is_empty() {
                        continue;
                    }
                    let broker = &brokers[insured.broker.0];
                    let shortlist = broker.shortlist(&capable, panel_size, rng);
                    if shortlist.is_empty() {
                        continue;
                    }
                    let lead_id = shortlist[0];
                    // The submission carries the broker-presented loss record, so
                    // the lead and every follower quoting this band rate it off the
                    // SAME history (P9). What differs between them is their own
                    // credibility `k`, not their data.
                    let asset = asset_offsets[ti] + insured_index;
                    let risk = LayerExposure {
                        layer: band,
                        exposure: si,
                        territory: tm.territory,
                        reinstatement: terms,
                        loss_record: insured.loss_record,
                        asset: Some(asset),
                    };

                    // The insured's own expected loss on the band (it knows its own
                    // risk), for WTP and value-ranking — true cat ELF + a small
                    // attritional term.
                    let cat_el = catastrophe_elf(&band, si, &truth, DEMAND_TRIALS, rng);
                    let attr_mean = band.insured_loss(
                        attritional.occurrence_probability * attritional.mean_damage_fraction * si,
                    );
                    let band_expected = cat_el + attr_mean;
                    expected_total += band_expected;

                    // The lead quotes blind: firm order = its TP · AvT.
                    let lead = &agents[lead_id.0];
                    // The credibility blend is the lead's OWN book against the
                    // industry benchmark (P4) — what it has written and what that
                    // book has burnt, not a constant.
                    let lead_experience = lead.book_experience.against(attr_mean);
                    let lead_tp = technical_premium_from(
                        &risk,
                        &lead.book,
                        &beliefs[lead_id.0].pricing,
                        &lead_experience,
                        &lead.genome.pricing,
                    )
                    .technical_premium;
                    let firm_order = lead_tp * lead.avt;
                    let lead_reputation = {
                        let r = broker.relationship(lead_id);
                        r / (r + 1.0)
                    };

                    // Build each shortlisted syndicate's subscription offer.
                    let mut lead_offer = None;
                    let mut follower_offers: Vec<SubscriptionOffer> = Vec::new();
                    let mut follower_views: Vec<(SyndicateId, f64)> = Vec::new();
                    for (pos, &id) in shortlist.iter().enumerate() {
                        let agent = &agents[id.0];
                        // The lead writes the larger line (see `lead_line`); every
                        // follower offers its own selectable `target_line`. The
                        // exposure assessment is made on the share actually offered.
                        let offered_share = if pos == 0 {
                            lead_line(agent.genome.target_line)
                        } else {
                            agent.genome.target_line
                        };
                        // The line as it would sit on the book: its share of the
                        // band's limit, the premium the firm order would bring in
                        // on it, and the asset it covers, read at the syndicate's
                        // own view of the risk.
                        let candidate = written_line(
                            tm.territory,
                            asset,
                            si,
                            band,
                            offered_share,
                            offered_share * firm_order * (1.0 - expense_ratio),
                            attritional_scale(
                                &insured.loss_record,
                                &agent.book_experience.against(attr_mean),
                                agent.genome.pricing.credibility_k,
                            ),
                        );
                        let decision = agent.genome.exposure.assess_from(
                            &capitals[id.0],
                            &agent.book,
                            &beliefs[id.0].exposure,
                            agent.treaty.as_ref().map(|t| &t.layer),
                            candidate,
                        );
                        let offer = if pos == 0 {
                            SubscriptionOffer {
                                syndicate: id,
                                quote: firm_order,
                                reservation_price: firm_order,
                                decision,
                                offered_share,
                            }
                        } else {
                            let own_experience = agent.book_experience.against(attr_mean);
                            let own_tp = technical_premium_from(
                                &risk,
                                &agent.book,
                                &beliefs[id.0].pricing,
                                &own_experience,
                                &agent.genome.pricing,
                            )
                            .technical_premium;
                            let own_price = own_tp * agent.avt;
                            // Confidence in its own view is the same information
                            // content the blend reads: a syndicate that has written
                            // little has little to be confident about, and anchors
                            // harder on a reputable lead.
                            // NOTE: the volume here is a fixed constant, not the
                            // follower's accumulated volume. Feeding the real volume
                            // in would change how hard a mature syndicate herds — a
                            // change to the herding channel (P3), not to experience
                            // rating — so the two stay apart.
                            let own_confidence =
                                credibility(10.0, agent.genome.pricing.credibility_k);
                            let w = follower_weight(
                                own_confidence,
                                lead_reputation,
                                agent.genome.herding_susceptibility,
                            );
                            let anchored = anchored_quote(own_price, firm_order, w);
                            // w moves the ACCEPTANCE THRESHOLD, not the price paid: the
                            // anchored quote is carried for reporting, but what decides
                            // subscription is how far below its own view the follower
                            // will write at the lead's terms (P3).
                            let reservation_price =
                                acceptance_threshold(own_price, w, HERDING_CONCESSION);
                            follower_views.push((id, own_price));
                            SubscriptionOffer {
                                syndicate: id,
                                quote: anchored,
                                reservation_price,
                                decision,
                                offered_share,
                            }
                        };
                        if pos == 0 {
                            lead_offer = Some(offer);
                        } else {
                            follower_offers.push(offer);
                        }
                    }

                    let lead_offer = lead_offer.expect("a non-empty shortlist has a lead");
                    let panel = form_panel(lead_offer, &follower_offers);
                    let placed_portion = panel.placed_portion();
                    if placed_portion <= 0.0 {
                        continue;
                    }
                    limit_offered += band.limit * placed_portion;
                    offered_attritional_cost += attr_mean;
                    offered_loss_cost += band_expected;
                    offers.push(TowerLayerOffer {
                        layer: band,
                        expected_loss: band_expected,
                        price: firm_order * placed_portion,
                    });
                    band_panels.push(BandPanel {
                        band_index,
                        band,
                        panel,
                        firm_order,
                        lead_tp,
                        shortlist,
                        follower_views,
                        attritional_benchmark: attr_mean,
                    });
                }

                if band_panels.is_empty() {
                    continue;
                }

                // Elastic demand: the insured fits its tower to its WTP, dropping the
                // worst value-for-money bands when the market hardens (the cycle
                // damper, P1).
                let wtp = insured.risk_aversion * expected_total;
                offered_price += offers.iter().map(|o| o.price).sum::<f64>();
                offered_wtp += wtp;
                let kept: Vec<Layer> = match restructure_tower(&offers, wtp) {
                    TowerPurchase::Bound { layers, .. } => layers,
                    TowerPurchase::Declined => continue,
                };

                // Commit the kept bands: update books, credit net premium, tally
                // wins, and hold the placed layer for the loss phase.
                let mut insured_layers: Vec<ReinstatementLayer> = Vec::new();
                for bp in band_panels.into_iter().filter(|bp| kept.contains(&bp.band)) {
                    bound_layers += 1;
                    lines[ti][insured_index][bp.band_index] =
                        bp.panel.entries.iter().map(|e| e.syndicate).collect();
                    panel_members += bp.panel.entries.len();
                    placed_portions += bp.panel.placed_portion();
                    limit_bound += bp.band.limit * bp.panel.placed_portion();
                    let attritional_exposure = bp.attritional_benchmark * bp.panel.placed_portion();
                    pool_exposure += attritional_exposure;
                    pool_burden += attritional_exposure * insured.loss_record.relativity();
                    sum_ap += bp.firm_order * bp.panel.placed_portion();
                    sum_tp += bp.lead_tp * bp.panel.placed_portion();
                    // Every shortlisted member on a bound band saw the opportunity
                    // (the win-rate denominator) — including those whose quote sat
                    // above the firm order and so did not subscribe.
                    for &id in &bp.shortlist {
                        agents[id.0].shortlisted += 1;
                    }
                    // Subscribers take their share: net premium credited, book grown,
                    // a win tallied (the numerator).
                    for entry in &bp.panel.entries {
                        let i = entry.syndicate.0;
                        let net_premium = entry.share * bp.firm_order * (1.0 - expense_ratio);
                        capitals[i].credit(net_premium);
                        agents[i].premium += net_premium;
                        // The Central Fund levy on the line's gross written
                        // premium: a charge on the member's capital, outside
                        // the syndicate's earned premium and its combined ratio.
                        let levy =
                            central_fund.levy(entry.share * bp.firm_order, CENTRAL_FUND_RATE);
                        capitals[i].settle(levy);
                        fund_levy += levy;
                        // The line goes on the book with the premium it brought
                        // in and the asset it covers, at the view of the risk the
                        // syndicate quoted it at (read before this line adds to
                        // its experience).
                        let scale = attritional_scale(
                            &insured.loss_record,
                            &agents[i].book_experience.against(bp.attritional_benchmark),
                            agents[i].genome.pricing.credibility_k,
                        );
                        agents[i].book.lines.push(written_line(
                            tm.territory,
                            asset_offsets[ti] + insured_index,
                            si,
                            bp.band,
                            entry.share,
                            net_premium,
                            scale,
                        ));
                        agents[i].won += 1;
                        // The exposure-year this subscription buys the syndicate,
                        // and what the benchmark says the share should burn: the
                        // base its own attritional burning cost is read against. A
                        // band no attritional loss can reach carries no attritional
                        // information, so it buys no credibility either.
                        if bp.attritional_benchmark > 0.0 {
                            agents[i].book_experience.observe_written(
                                entry.share,
                                entry.share * bp.attritional_benchmark,
                            );
                        }
                        // The propagation readout: this subscriber took the lead's
                        // firm order below its own technical view — business it
                        // prices as unprofitable, written on the lead's reputation.
                        if bp
                            .follower_views
                            .iter()
                            .any(|&(fid, own)| fid == entry.syndicate && bp.firm_order < own)
                        {
                            concessive_subscriptions += 1;
                        }
                    }
                    insured_layers.push(ReinstatementLayer::new(
                        bp.band,
                        bp.panel,
                        terms,
                        bp.firm_order,
                        0.0,
                        1.0,
                    ));
                }
                if !insured_layers.is_empty() {
                    territory_placements.push(InsuredPlacement {
                        insured: insured_index,
                        asset: insured.asset,
                        layers: insured_layers,
                    });
                }
            }
            placements.push(territory_placements);
        }

        // How many risks bought nothing at all: the exit the pool self-selects
        // through (P9), read straight off who ended renewal without a tower.
        let insured_declines: usize = territories
            .iter()
            .enumerate()
            .map(|(ti, tm)| tm.insureds.len() - placements[ti].len())
            .sum();
        let pool_burning_cost = if pool_exposure > 0.0 {
            pool_burden / pool_exposure
        } else {
            0.0
        };
        // Renewal retention (P5): of last year's lines, the share the same
        // syndicate writes again on the same insured's same band. A band shed, an
        // insured lost, or a syndicate replaced on the panel all count against it.
        // Band renewal (C8's quantity) splits it: of the same lines, the share whose band is
        // bound again by anyone (demand churn), so that retention over band
        // renewal is the share kept on renewed bands (panel churn).
        let (expiring, retained, renewed) = last_lines
            .iter()
            .flatten()
            .zip(lines.iter().flatten())
            .flat_map(|(was, now)| was.iter().zip(now.iter()))
            .flat_map(|(was, now)| was.iter().map(move |s| (now.contains(s), !now.is_empty())))
            .fold((0usize, 0usize, 0usize), |(n, k, b), (kept, bound)| {
                (n + 1, k + kept as usize, b + bound as usize)
            });
        let share = |part: usize| {
            if expiring > 0 {
                part as f64 / expiring as f64
            } else {
                0.0
            }
        };
        let renewal_retention = share(retained);
        let band_renewal = share(renewed);
        *last_lines = lines;

        // --- Within-year losses -----------------------------------------------
        let mut cat_event_count = 0usize;
        // The year's insured loss by peril, as the layers owed it: the split the
        // calibration hypotheses read (C1, C2, C4).
        let mut cat_losses = 0.0f64;
        let mut attritional_losses = 0.0f64;
        for (ti, tm) in territories.iter_mut().enumerate() {
            let cat_events = tm.peril.annual_events(rng); // the true process
            cat_event_count += cat_events.len();
            // The shared catastrophe occurrence strikes the whole zone: every
            // exposed layer absorbs the SAME events (correlated losses). It never
            // touches a loss record — a cat loss cost is model-anchored, and a
            // benign or brutal cat sample says nothing about the attritional
            // hazard the record is evidence about.
            for placement in placements[ti].iter_mut() {
                let si = placement.asset.sum_insured;
                for layer in placement.layers.iter_mut() {
                    let settlements = layer.absorb_year(&cat_events, si, capitals);
                    cat_losses += settlements.iter().map(EventSettlement::owed).sum::<f64>();
                    let payment = central_fund.meet(shortfall_of(&settlements));
                    attribute_shortfall(&settlements, &layer.panel, payment, agents);
                    fund_released +=
                        central_fund.receive(reinstatement_release(&settlements, &layer.panel));
                    attribute(&settlements, &layer.panel, agents);
                }
            }

            // Attritional: independent per asset (the pooling half), drawn for
            // EVERY insured in the cohort — the asset burns whether or not it
            // bought cover, and either way the year goes onto its loss record,
            // which is what the broker presents at the next renewal. Only a risk
            // that actually placed a tower settles through layers.
            let mut placement_of: Vec<Option<usize>> = vec![None; tm.insureds.len()];
            for (pi, placement) in placements[ti].iter().enumerate() {
                placement_of[placement.insured] = Some(pi);
            }
            for (ii, insured) in tm.insureds.iter_mut().enumerate() {
                let gul = attritional.strike(&insured.asset, rng);
                // The exposure base the record is read against: what an asset of
                // this size was expected to burn at the MARKET-MEAN hazard. It is
                // deliberately not the asset's own loss-proneness — the record is
                // the observable trace of the hazard, never the hazard itself.
                let expected = attritional.occurrence_probability
                    * attritional.mean_damage_fraction
                    * insured.asset.sum_insured;
                insured.loss_record.observe_year(gul, expected);
                if gul <= 0.0 {
                    continue;
                }
                let date = rng.uniform();
                let Some(pi) = placement_of[ii] else {
                    // Uninsured: the loss falls on the insured itself. It is still
                    // evidence about the risk, so it is still on the record.
                    continue;
                };
                for layer in placements[ti][pi].layers.iter_mut() {
                    let settlement = layer.absorb_event(gul, date, capitals);
                    attritional_losses += settlement.owed();
                    let payment =
                        central_fund.meet(shortfall_of(std::slice::from_ref(&settlement)));
                    attribute_shortfall(
                        std::slice::from_ref(&settlement),
                        &layer.panel,
                        payment,
                        agents,
                    );
                    fund_released += central_fund.receive(reinstatement_release(
                        std::slice::from_ref(&settlement),
                        &layer.panel,
                    ));
                    // The ATTRITIONAL half of what the book burnt, kept on each
                    // subscriber's own experience. Only this path feeds it: the cat
                    // settlements above never do, because a cat loss cost is
                    // model-anchored and is never experience-updated.
                    for (entry, settled) in layer.panel.entries.iter().zip(&settlement.claim) {
                        agents[entry.syndicate.0]
                            .book_experience
                            .observe_incurred(settled.settled);
                    }
                    attribute(&[settlement], &layer.panel, agents);
                }
            }
        }

        // --- Outward reinsurance recovers -------------------------------------
        // A treaty is a layer on the primary's AGGREGATE portfolio loss, so it can
        // only be settled once the year's losses are all in. The panel settles
        // severally through the substrate's zero floor: a reinsurer pays
        // `min(share, capital)` and the unpaid remainder falls back on the CEDING
        // PRIMARY — a different path from primary insolvency, where the Central
        // Fund meets the shortfall: reinsurers are not Lloyd's members here, so
        // their failure is outside the fund. Because reinsurers are shared, one failure strips
        // expected recoveries from several primaries in the same instant.
        let mut total_recoveries = 0.0;
        let mut total_shortfall = 0.0;
        let mut cedents_short = 0usize;
        for agent in agents.iter_mut() {
            let Some(treaty) = agent.treaty.clone() else {
                continue;
            };
            // The treaty responds to the cedent's whole gross claim, including
            // what it could not pay from its capital: the insureds' claims are
            // the same whoever meets them. Its gross statement reads the same
            // whole claim, so its net incurred is never below zero.
            agent.gross_losses += agent.fund_advanced + agent.fund_unpaid;
            let recovery = treaty.recover(agent.gross_losses, reinsurer_capitals);
            agent.recoveries = recovery.recovered;
            agent.retained_shortfall += recovery.shortfall;
            total_recoveries += recovery.recovered;
            total_shortfall += recovery.shortfall;
            if recovery.shortfall > 0.0 {
                cedents_short += 1;
            }
            // The claim lands on each reinsurer's own loss tally, from the very same
            // settlements — a reinsurer books an inwards loss the way a primary does.
            for (entry, settled) in treaty.panel.entries.iter().zip(&recovery.settlements) {
                reinsurers[entry.syndicate.0].gross_losses += settled.settled;
            }
        }
        for (i, agent) in agents.iter_mut().enumerate() {
            if agent.recoveries > 0.0 {
                // The floor is tested net of the year's recoveries (#145): a
                // cedent that reached it on gross claims its recovery meets never
                // failed, and repays what the fund advanced. One still on the
                // floor net of it keeps none of it, and the recovery goes to the
                // fund that met its shortfall.
                let net = recover_net(
                    &mut capitals[i],
                    opening_capitals[i] > 0.0,
                    agent.recoveries,
                    agent.fund_advanced,
                    agent.fund_unpaid,
                );
                central_fund.repay(net.repaid_to_fund, net.unpaid_met);
                fund_released += central_fund.receive(net.release);
            }
            agent.settle_net_incurred();
        }
        let total_ceded: f64 = agents.iter().map(|a| a.ceded_premium).sum();
        let solvent_reinsurers = reinsurer_capitals.iter().filter(|r| r.is_solvent()).count();

        // --- Year-end: tally → distributions → AvT → relationships → roll ------
        let mut mean_headroom_acc = 0.0;
        let mut solvent_count = 0usize;
        let mut solvent_capital = 0.0;
        let mut solvent_tail_loss = 0.0;
        let mut solvent_requirement = 0.0;
        let mut solvent_opening_capital = 0.0;
        let mut solvent_opening_requirement = 0.0;
        let mut insolvencies = 0usize;
        let mut avt_values: Vec<f64> = Vec::new();
        let mut total_premium = 0.0;
        let mut total_losses = 0.0;
        let mut total_investment = 0.0;

        let mut total_development = 0.0;
        let mut total_reserves = 0.0;
        let mut total_distributions = 0.0;
        let mut total_releases = 0.0;

        for (i, agent) in agents.iter_mut().enumerate() {
            total_premium += agent.premium;
            // What the substrate actually paid out this year. Only the near-term
            // part of it was truly due now; the rest is an outstanding liability
            // the syndicate can only estimate.
            let paid = agent.losses;

            // Investment income: opening capital earns a full year at the
            // exogenous yield, and the year's premium float — net of the claims
            // actually PAID out of it — earns the part-year it was held for. Float
            // is cash, so an unpaid IBNR reserve does not shrink it.
            let income = investment_income(yield_rate, opening_capitals[i], agent.premium - paid);
            if income > 0.0 {
                // A syndicate on the floor keeps none of it (runoff is absorbing).
                fund_released += central_fund.receive(credit_or_release(&mut capitals[i], income));
            } else if income < 0.0 {
                // A negative macro rate debits capital, subject to the zero floor.
                capitals[i].settle(-income);
            }
            total_investment += income;

            // The syndicate's own **total-return signal** for the year, per unit of
            // the capital it opened with: underwriting result plus investment
            // income. It rolls into the track record inheritance reads (P12) — a
            // slow mean, so one lucky year does not make a genome the market copies.
            if opening_capitals[i] > 0.0 {
                let total_return = (agent.premium - paid + income) / opening_capitals[i];
                agent.realised_return = TRACK_RECORD_INERTIA * agent.realised_return
                    + (1.0 - TRACK_RECORD_INERTIA) * total_return;
            }

            // --- The 3-year account rolls (P13) -------------------------------
            // Open years develop toward the true ultimate, years reaching RITC
            // close, and this year's claims split into settled + IBNR. Every
            // movement is a real capital debit or credit arriving 12 and 24 months
            // after the loss — the lagged shock that can extend a hard market with
            // no fresh catastrophe — and each goes through the zero floor. A
            // syndicate on the floor keeps no favourable movement: it is released
            // to the Central Fund.
            let roll = agent.roll_underwriting_year(*year, paid, income);
            for movement in [roll.development, roll.booking] {
                fund_released += central_fund.receive(apply_to_capital(&mut capitals[i], movement));
            }
            total_losses += agent.losses;

            // Distributions release the crystallised profit of the years that just
            // closed — RITC is what gates an underwriting year's final release —
            // above the floor and suppressed in loss years, debited before AvT
            // reads headroom. The result they read is the TOTAL return:
            // underwriting plus investment income, so a high-yield regime keeps
            // capital flowing out even when underwriting alone was thin.
            // The floor is what the syndicate's book needs: the larger of its
            // capital requirement on it, read off the same believed years and
            // the same net figure as its writing limit and its headroom, and its
            // largest net line over its line fraction. After the distribution
            // the syndicate releases whatever sits above its release level ×
            // that: idle capital, retained yield included, leaves the market.
            let requirement = agent.genome.exposure.capital_requirement_from(
                &agent.book,
                &beliefs[i].exposure,
                agent.treaty.as_ref().map(|t| &t.layer),
            );
            let needs = agent
                .genome
                .exposure
                .what_the_book_needs(&agent.book, requirement);
            let paid = year_end_payout(
                capitals[i].capital(),
                &roll.closed,
                needs,
                &agent.genome.distribution,
            );
            for payout in [paid.distributed, paid.released] {
                if payout > 0.0 {
                    capitals[i].settle(payout);
                }
            }
            total_distributions += paid.distributed;
            total_releases += paid.released;
            total_development += roll.development;
            total_reserves += agent.outstanding_reserves();

            // AvT re-set off post-distribution headroom + realised win-rate.
            let headroom = agent.genome.exposure.capacity_headroom_from(
                &capitals[i],
                &agent.book,
                &beliefs[i].exposure,
                agent.treaty.as_ref().map(|t| &t.layer),
            );
            let win_rate = if agent.shortlisted > 0 {
                agent.won as f64 / agent.shortlisted as f64
            } else {
                agent.genome.avt.share_appetite // no opportunities → feedback neutral
            };
            agent.avt = updated_avt(agent.avt, headroom, win_rate, &agent.genome.avt);

            if !capitals[i].is_solvent() && opening_capitals[i] > 0.0 {
                // Solvent at the year's opening, on the floor at its close.
                insolvencies += 1;
            }
            if capitals[i].is_solvent() {
                solvent_count += 1;
                mean_headroom_acc += headroom;
                avt_values.push(agent.avt);
                solvent_capital += capitals[i].capital();
                solvent_tail_loss += beliefs[i].exposure.net_portfolio_tail_loss(
                    &agent.book,
                    agent.treaty.as_ref().map(|t| &t.layer),
                    SOLVENCY_RETURN_PERIOD,
                );
                solvent_requirement += requirement;
                solvent_opening_capital += agent.initial_capital;
                solvent_opening_requirement += agent.opening_requirement;
            }
        }
        // The fund's last receipt of the year is in: what it received after
        // running dry meets the year's unpaid claims before it stays in the
        // balance (#173).
        central_fund.close_year();

        // --- Reinsurers roll -------------------------------------------------
        // The same year-end the primaries just went through, on the same code: the
        // reinsurer's net incurred closes, and its AvT is re-set off its OWN
        // post-loss capacity headroom over the treaty limits it has taken on. A
        // reinsurer stretched by a cat therefore hardens its treaty pricing next
        // renewal — reinsurance-side hardening emerges from the same local channel,
        // not from any market-wide phase. Its placement feedback is neutral: it is
        // approached with a share of every treaty it is panelled on, so it has no
        // win-rate to read.
        for (j, reinsurer) in reinsurers.iter_mut().enumerate() {
            reinsurer.settle_net_incurred();
            let headroom = reinsurer.genome.exposure.capacity_headroom_from(
                &reinsurer_capitals[j],
                &reinsurer.book,
                &reinsurer_beliefs[j].exposure,
                None,
            );
            let appetite = reinsurer.genome.avt.share_appetite;
            reinsurer.avt = updated_avt(reinsurer.avt, headroom, appetite, &reinsurer.genome.avt);
        }

        // Relationships update slowly from the year's experience (aggregate read).
        for broker in brokers.iter_mut() {
            for (i, agent) in agents.iter().enumerate() {
                broker.update_relationship(
                    SyndicateId(i),
                    RelationshipOutcome {
                        quoted: agent.shortlisted > 0,
                        won: agent.won > 0,
                        solvent: capitals[i].is_solvent(),
                    },
                );
            }
        }

        // --- Entry: this year's return commits capital along the supply curve --
        // The signal is the market's OWN realised total return on capital in
        // excess of the year's yield: underwriting result plus the income on the
        // premium float, since the capital would have earned the yield anyway. It
        // is an observable market outcome, not a cycle phase: nothing here knows
        // whether the market is hard or soft.
        if let Some(supply) = capital_supply.as_ref() {
            let market_return = excess_return(
                total_premium - total_losses,
                total_investment,
                opening_capital,
                yield_rate,
            );
            *unformed_capital += committed_capital(market_return, supply);
            // Capital forms **whole syndicates**: a commitment too small to found
            // one waits in the queue for the next, so a run of good years can fund
            // an entrant that no single year would have.
            if supply.entrant_capital > 0.0 && *unformed_capital >= supply.entrant_capital {
                let count = (*unformed_capital / supply.entrant_capital).floor();
                let funded = count * supply.entrant_capital;
                *unformed_capital -= funded;
                forming.push((*year + 1 + supply.formation_lag, funded));
            }
        }

        // The year's genome distribution across the surviving population: what
        // culling and inheritance have left standing, read straight off the roster.
        let genome = GenomeDistribution::of(agents, capitals);

        let mean_avt = if avt_values.is_empty() {
            0.0
        } else {
            avt_values.iter().sum::<f64>() / avt_values.len() as f64
        };
        let avt_spread = population_std(&avt_values, mean_avt);
        // §6's base: net earned premium is gross written premium less outward
        // reinsurance, so the expenses the syndicates kept back go back on top of
        // the premium they earned net of them; the combined ratio then reads them
        // as a cost against it.
        let expenses = expense_ratio * sum_ap;
        let net_earned_premium = total_premium + expenses;
        let (loss_ratio, combined_ratio) = if net_earned_premium > 0.0 {
            let loss_ratio = total_losses / net_earned_premium;
            (loss_ratio, loss_ratio + expenses / net_earned_premium)
        } else {
            (0.0, 0.0)
        };
        let report = YearReport {
            year: *year,
            mean_avt,
            avt_spread,
            rate_index: if sum_tp > 0.0 { sum_ap / sum_tp } else { 1.0 },
            combined_ratio,
            loss_ratio,
            solvent_count,
            entrants,
            insolvencies,
            mean_headroom: if solvent_count > 0 {
                mean_headroom_acc / solvent_count as f64
            } else {
                0.0
            },
            cat_events: cat_event_count,
            placements: bound_layers,
            mean_panel_size: if bound_layers > 0 {
                panel_members as f64 / bound_layers as f64
            } else {
                0.0
            },
            mean_placed_portion: if bound_layers > 0 {
                placed_portions / bound_layers as f64
            } else {
                0.0
            },
            concessive_subscriptions,
            insured_declines,
            limit_offered,
            limit_bound,
            offered_price_to_wtp: if offered_wtp > 0.0 {
                offered_price / offered_wtp
            } else {
                0.0
            },
            attritional_share: if offered_loss_cost > 0.0 {
                offered_attritional_cost / offered_loss_cost
            } else {
                0.0
            },
            pool_burning_cost,
            premium_net_of_expenses: total_premium,
            net_earned_premium,
            incurred_losses: total_losses,
            // Gross calendar-year incurred is the net figure with the recoveries
            // added back: reserve development and the booking adjustment sit on the
            // net retention, so they belong to both sides of the statement.
            gross_incurred_losses: total_losses + total_recoveries,
            ceded_premium: total_ceded,
            reinsurance_recoveries: total_recoveries,
            reinsurance_shortfall: total_shortfall,
            cedents_short,
            solvent_reinsurers,
            yield_rate,
            investment_income: total_investment,
            reserve_development: total_development,
            outstanding_reserves: total_reserves,
            distributions: total_distributions,
            releases: total_releases,
            mean_hurdle_rate: genome.mean_hurdle_rate,
            hurdle_rate_spread: genome.hurdle_rate_spread,
            mean_share_appetite: genome.mean_share_appetite,
            mean_reserving_bias: genome.mean_reserving_bias,
            mean_herding_susceptibility: genome.mean_herding_susceptibility,
            mean_release_level: genome.mean_release_level,
            tiv: territories
                .iter()
                .flat_map(|tm| tm.insureds.iter())
                .map(|i| i.asset.sum_insured)
                .sum(),
            // The rate index's numerator is exactly what the insureds paid.
            written_premium: sum_ap,
            cat_losses,
            attritional_losses,
            attritional_loss_ratio: if net_earned_premium > 0.0 {
                attritional_losses / net_earned_premium
            } else {
                0.0
            },
            renewal_retention,
            band_renewal,
            central_fund_balance: central_fund.balance(),
            central_fund_levy: fund_levy,
            central_fund_payments: central_fund.paid(),
            central_fund_unpaid: central_fund.unpaid(),
            central_fund_releases: fund_released,
            solvent_capital,
            solvent_tail_loss,
            solvent_requirement,
            solvent_opening_capital,
            solvent_opening_requirement,
            entrant_capital,
        };

        *year += 1;
        report
    }

    /// Run the market for `years` years, returning the per-year diagnostics.
    pub fn run(&mut self, years: usize) -> Vec<YearReport> {
        (0..years).map(|_| self.step_year()).collect()
    }
}

impl YearReport {
    /// The share of the limit offered that the insureds actually kept: `1.0` is a
    /// pool that bought everything it was shown, below that is **band-shedding**.
    /// `1.0` in a year that offered nothing, so an empty market reads as no
    /// shedding rather than as total shedding.
    pub fn limit_bound_share(&self) -> f64 {
        if self.limit_offered <= 0.0 {
            return 1.0;
        }
        self.limit_bound / self.limit_offered
    }

    /// The CSV header matching [`csv_row`](Self::csv_row), column for column.
    pub const CSV_HEADER: &'static str = "year,mean_avt,avt_spread,rate_index,combined_ratio,loss_ratio,solvent_count,entrants,insolvencies,mean_headroom,cat_events,placements,mean_panel_size,mean_placed_portion,concessive_subscriptions,insured_declines,limit_offered,limit_bound,offered_price_to_wtp,attritional_share,pool_burning_cost,premium_net_of_expenses,incurred_losses,gross_incurred_losses,ceded_premium,reinsurance_recoveries,reinsurance_shortfall,cedents_short,solvent_reinsurers,yield_rate,investment_income,reserve_development,outstanding_reserves,distributions,releases,mean_hurdle_rate,hurdle_rate_spread,mean_share_appetite,mean_reserving_bias,mean_herding_susceptibility,mean_release_level,tiv,written_premium,cat_losses,attritional_losses,attritional_loss_ratio,renewal_retention,band_renewal,central_fund_balance,central_fund_levy,central_fund_payments,central_fund_unpaid,central_fund_releases,net_earned_premium,solvent_capital,solvent_tail_loss,solvent_requirement,solvent_opening_capital,solvent_opening_requirement,entrant_capital";

    /// The year's diagnostics as ordered `(column, value)` pairs — the single
    /// source of truth for column order and per-field formatting that both
    /// [`csv_row`](Self::csv_row) and [`reports_to_json`] render from, so the CSV
    /// and JSON emissions can never drift out of sync. Every value is a bare JSON
    /// number (no quoting needed); the keys match [`CSV_HEADER`](Self::CSV_HEADER).
    fn columns(&self) -> [(&'static str, String); 60] {
        [
            ("year", self.year.to_string()),
            ("mean_avt", format!("{:.6}", self.mean_avt)),
            ("avt_spread", format!("{:.6}", self.avt_spread)),
            ("rate_index", format!("{:.6}", self.rate_index)),
            ("combined_ratio", format!("{:.6}", self.combined_ratio)),
            ("loss_ratio", format!("{:.6}", self.loss_ratio)),
            ("solvent_count", self.solvent_count.to_string()),
            ("entrants", self.entrants.to_string()),
            ("insolvencies", self.insolvencies.to_string()),
            ("mean_headroom", format!("{:.6}", self.mean_headroom)),
            ("cat_events", self.cat_events.to_string()),
            ("placements", self.placements.to_string()),
            ("mean_panel_size", format!("{:.6}", self.mean_panel_size)),
            (
                "mean_placed_portion",
                format!("{:.6}", self.mean_placed_portion),
            ),
            (
                "concessive_subscriptions",
                self.concessive_subscriptions.to_string(),
            ),
            ("insured_declines", self.insured_declines.to_string()),
            ("limit_offered", format!("{:.6}", self.limit_offered)),
            ("limit_bound", format!("{:.6}", self.limit_bound)),
            (
                "offered_price_to_wtp",
                format!("{:.6}", self.offered_price_to_wtp),
            ),
            (
                "attritional_share",
                format!("{:.6}", self.attritional_share),
            ),
            (
                "pool_burning_cost",
                format!("{:.6}", self.pool_burning_cost),
            ),
            (
                "premium_net_of_expenses",
                format!("{:.6}", self.premium_net_of_expenses),
            ),
            ("incurred_losses", format!("{:.6}", self.incurred_losses)),
            (
                "gross_incurred_losses",
                format!("{:.6}", self.gross_incurred_losses),
            ),
            ("ceded_premium", format!("{:.6}", self.ceded_premium)),
            (
                "reinsurance_recoveries",
                format!("{:.6}", self.reinsurance_recoveries),
            ),
            (
                "reinsurance_shortfall",
                format!("{:.6}", self.reinsurance_shortfall),
            ),
            ("cedents_short", self.cedents_short.to_string()),
            ("solvent_reinsurers", self.solvent_reinsurers.to_string()),
            ("yield_rate", format!("{:.6}", self.yield_rate)),
            (
                "investment_income",
                format!("{:.6}", self.investment_income),
            ),
            (
                "reserve_development",
                format!("{:.6}", self.reserve_development),
            ),
            (
                "outstanding_reserves",
                format!("{:.6}", self.outstanding_reserves),
            ),
            ("distributions", format!("{:.6}", self.distributions)),
            ("releases", format!("{:.6}", self.releases)),
            ("mean_hurdle_rate", format!("{:.6}", self.mean_hurdle_rate)),
            (
                "hurdle_rate_spread",
                format!("{:.6}", self.hurdle_rate_spread),
            ),
            (
                "mean_share_appetite",
                format!("{:.6}", self.mean_share_appetite),
            ),
            (
                "mean_reserving_bias",
                format!("{:.6}", self.mean_reserving_bias),
            ),
            (
                "mean_herding_susceptibility",
                format!("{:.6}", self.mean_herding_susceptibility),
            ),
            (
                "mean_release_level",
                format!("{:.6}", self.mean_release_level),
            ),
            ("tiv", format!("{:.6}", self.tiv)),
            ("written_premium", format!("{:.6}", self.written_premium)),
            ("cat_losses", format!("{:.6}", self.cat_losses)),
            (
                "attritional_losses",
                format!("{:.6}", self.attritional_losses),
            ),
            (
                "attritional_loss_ratio",
                format!("{:.6}", self.attritional_loss_ratio),
            ),
            (
                "renewal_retention",
                format!("{:.6}", self.renewal_retention),
            ),
            ("band_renewal", format!("{:.6}", self.band_renewal)),
            (
                "central_fund_balance",
                format!("{:.6}", self.central_fund_balance),
            ),
            (
                "central_fund_levy",
                format!("{:.6}", self.central_fund_levy),
            ),
            (
                "central_fund_payments",
                format!("{:.6}", self.central_fund_payments),
            ),
            (
                "central_fund_unpaid",
                format!("{:.6}", self.central_fund_unpaid),
            ),
            (
                "central_fund_releases",
                format!("{:.6}", self.central_fund_releases),
            ),
            (
                "net_earned_premium",
                format!("{:.6}", self.net_earned_premium),
            ),
            ("solvent_capital", format!("{:.6}", self.solvent_capital)),
            (
                "solvent_tail_loss",
                format!("{:.6}", self.solvent_tail_loss),
            ),
            (
                "solvent_requirement",
                format!("{:.6}", self.solvent_requirement),
            ),
            (
                "solvent_opening_capital",
                format!("{:.6}", self.solvent_opening_capital),
            ),
            (
                "solvent_opening_requirement",
                format!("{:.6}", self.solvent_opening_requirement),
            ),
            ("entrant_capital", format!("{:.6}", self.entrant_capital)),
        ]
    }

    /// One CSV row of the year's diagnostics (no charting — the row is the
    /// instrument reading a human reads the cycle's shape from).
    pub fn csv_row(&self) -> String {
        self.columns().map(|(_, v)| v).join(",")
    }
}

/// Render a run's per-year diagnostics as machine-readable CSV: the documented
/// [`YearReport::CSV_HEADER`] followed by one [`csv_row`](YearReport::csv_row)
/// per report, newline-separated and nothing else. This is the single emission
/// code path shared by the `cycle` CLI subcommand and the tests, so the binary's
/// output and the unit-tested string are byte-for-byte the same.
pub fn reports_to_csv(reports: &[YearReport]) -> String {
    let mut out = String::from(YearReport::CSV_HEADER);
    for r in reports {
        out.push('\n');
        out.push_str(&r.csv_row());
    }
    out
}

/// Render a run's per-year diagnostics as a JSON array of objects — one object
/// per year, keyed by the documented [`YearReport::CSV_HEADER`] columns. Every
/// value is a bare JSON number (the same formatted cell the CSV emits, via
/// [`YearReport::columns`]), so CSV and JSON never disagree. Hand-rolled to keep
/// the crate dependency-free; the columns are all numeric so no string escaping
/// is required.
pub fn reports_to_json(reports: &[YearReport]) -> String {
    let mut out = String::from("[");
    for (i, r) in reports.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('{');
        for (j, (key, value)) in r.columns().iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(key);
            out.push_str("\":");
            out.push_str(value);
        }
        out.push('}');
    }
    out.push(']');
    out
}

/// The reference market's **true catastrophe process**, the same in each of its
/// two territories, set from §6 (`docs/lloyds/README.md`):
///
/// - **Frequency** 0.85 events a year per territory: §6's mainland US hurricane
///   strikes, about 1.7 a year (NHC, 1901–2024), split across the market's two
///   territories.
/// - **Tail index** α = 2.0: §6's point estimate for US hurricane damage (a
///   generalised Pareto shape ξ = 0.512, Katz). Still an infinite-variance tail.
///   The heavier α = 1.35 it replaces could not hold C1 and C2 together: with a
///   damage fraction bounded at a total loss, a tail that heavy spreads the
///   year's loss above C2's line at any scale that puts the loss inside C1's band.
/// - **Scale** `x_m` = 0.25% of value: what puts the expected loss, at that
///   frequency and tail, near the middle of C1's band (§6's 0.16–0.69% for
///   Florida's commercial stock and 0.27–0.57% for coastal Texas). It is
///   calibration against C1, not a figure a source gives.
pub const REFERENCE_CAT_PERIL: CatastrophePeril = CatastrophePeril {
    annual_frequency: 0.85,
    min_damage_fraction: 0.0025,
    tail_alpha: 2.0,
};

/// The reference market's **expense ratio**: acquisition and management costs
/// over premium, 30%, the middle of Lloyd's property class's 26–34% of gross
/// premiums earned over 2005–2025 (§6, the Aggregate Accounts' segmental note).
pub const REFERENCE_EXPENSE_RATIO: f64 = 0.30;

/// The reference market's **central genome** — the mid-population syndicate the
/// demonstration market's founders and its entrants are both jittered around.
pub fn demonstration_genome() -> SyndicateGenome {
    SyndicateGenome {
        // The belief centre is the truth: a calibrated population, whose
        // variants offset belief from here (`CatBeliefPopulation`).
        cat_model: CatModel {
            annual_frequency: REFERENCE_CAT_PERIL.annual_frequency,
            min_damage_fraction: REFERENCE_CAT_PERIL.min_damage_fraction,
            tail_alpha: REFERENCE_CAT_PERIL.tail_alpha,
        },
        // The tail measure is an empirical order statistic, so its trial count has
        // to clear its own return period: at n trials a 1-in-200 read is the
        // `ceil(0.995·n)`-th of n, which is the sample MAXIMUM for every n below
        // 200, so a "1-in-200" read on fewer trials is the worst of the believed
        // years and biased low against the quantile it claims to be. 240 puts the
        // read a clear step inside the sample. Cost is paid for by the reusable
        // `TailSample` (drawn once per syndicate per year), not by the trial count.
        exposure: ExposurePolicy {
            return_period: 200.0,
            // The buffer's starting centre: 1.35 × 1.65 ≈ 2.23 × the 1-in-200,
            // which is where the solvency fraction it replaces (0.45, a writing
            // limit of 1 / 0.45 ≈ 2.22 × the 1-in-200) left the reference market
            // writing, and inside Lloyd's market-wide 144–207% of SCR plus C11's
            // allowance (§6). Calibration, not a domain figure.
            buffer: 1.65,
            line_fraction: 0.5,
            tail_trials: 240,
        },
        pricing: PricingParams {
            hurdle_rate: 0.09,
            credibility_k: 50.0,
            // One minus the expense ratio, the role the target loss ratio plays
            // in the technical price: the actuarial price funds the expenses and
            // the cost-of-capital loading is the margin over them.
            target_loss_ratio: 1.0 - REFERENCE_EXPENSE_RATIO,
            return_period: 200.0,
            tail_trials: 240,
        },
        avt: AvtParams {
            headroom_responsiveness: 0.70,
            feedback_responsiveness: 0.35,
            share_appetite: 0.5,
        },
        distribution: DistributionParams {
            payout_fraction: 0.5,
            // The release level's starting centre: keep about 20% above what
            // the book needs and release the rest. Calibration, not a domain
            // figure: Beazley's preferred range is 15–25% above its own
            // requirement, and Lloyd's 165% guidance, above which it expects a
            // member to release, is the upper reference (§6). Lloyd's own floor
            // is 100%, which is why no draw or mutation goes below 1.
            release_level: 1.2,
        },
        herding_susceptibility: 0.5,
        // A Lloyd's-scale follower line: the lead writes twice this (see
        // `lead_line`), so a fully placed layer carries a panel of many
        // subscribers rather than a lead and one follower.
        target_line: 0.10,
        reserving_bias: 0.0,
    }
}

/// A calibrated **reference market** for the multi-decade cycle demonstration (the
/// HITL run). A population of ten syndicates with heterogeneous share-appetites,
/// AvT responsiveness, and hurdle rates; three brokers with different relationship
/// portfolios; and two territories carrying their own heavy-tailed cat processes
/// and insured cohorts. Capital is deliberately scarce relative to the cat
/// exposure, so a shared shock collapses headroom and the hard phase emerges. The
/// specific constants are calibration in the code — the *forms* are the design.
pub fn demonstration_market(seed: u64) -> Market {
    let appetites = [0.35, 0.4, 0.45, 0.5, 0.5, 0.55, 0.6, 0.65, 0.45, 0.55];
    let genome_of = |i: usize, a: f64| -> SyndicateGenome {
        SyndicateGenome {
            pricing: PricingParams {
                hurdle_rate: 0.08 + 0.01 * (i % 4) as f64,
                ..demonstration_genome().pricing
            },
            avt: AvtParams {
                headroom_responsiveness: 0.55 + 0.15 * (i % 3) as f64,
                feedback_responsiveness: 0.35,
                share_appetite: a,
            },
            // Reserving bias is heterogeneous from the start and centred on zero:
            // the founders span optimists and conservatives, so development is
            // real for most of them without the population being systematically
            // wrong. Selection (P12) is what would move that centre.
            reserving_bias: -0.10 + 0.05 * (i % 5) as f64,
            ..demonstration_genome()
        }
    };
    let syndicates: Vec<SyndicateAgent> = appetites
        .iter()
        .enumerate()
        // Opening capital is set below, once the insured population the opening
        // book is written on has been drawn.
        .map(|(i, &a)| SyndicateAgent::new(0.0, genome_of(i, a)))
        .collect();
    let n = syndicates.len();
    let brokers = vec![
        Broker::new(vec![1.0; n], 0.85),
        Broker::new((0..n).map(|i| 1.0 - 0.05 * i as f64).collect(), 0.88),
        Broker::new((0..n).map(|i| 0.2 + 0.05 * i as f64).collect(), 0.82),
    ];
    let n_brokers = brokers.len();
    let territory = |t: u32, count: usize| TerritoryMarket {
        territory: Territory(t),
        peril: REFERENCE_CAT_PERIL,
        // The cohort is redrawn from the market's `InsuredPopulation` below; the
        // placeholder fixes only the cohort SIZE and the territory.
        insureds: (0..count)
            .map(|i| MarketInsured {
                asset: Asset::new(MEAN_SUM_INSURED, Territory(t)),
                risk_aversion: MEAN_RISK_AVERSION,
                broker: BrokerId(i % n_brokers),
                loss_record: LossRecord::UNRATED,
            })
            .collect(),
    };
    Market::new(
        syndicates,
        brokers,
        vec![territory(0, 16), territory(1, 14)],
        AttritionalPeril {
            occurrence_probability: 0.25,
            mean_damage_fraction: 0.06,
        },
        REFERENCE_EXPENSE_RATIO,
        // The broker's shortlist has to be long enough to fill a layer at
        // Lloyd's-scale lines and still leave slack for followers that decline on
        // their own exposure limits — but short of the whole market, so routing
        // stickiness (P5) still selects.
        14,
        Rng::seeded(seed),
    )
    .with_capital_supply(CapitalSupply {
        // Calibration, unsourced: no source gives a hurdle. Fresh capital commits
        // only on a return 4 points above the year's yield, and each further unit
        // demands more: a very good year pulls in a couple of syndicates, an
        // ordinary one none. The nearest figures sit above it: Lloyd's through-
        // cycle target above 12% against a notional return on FAL of about 6%
        // (2025), some 6 points, and a twenty-year return about 7.4 points above
        // the risk-free rate (domain §4.5). Those are what the market's capital
        // as a whole aims for or earned; the spread is where the *easiest*
        // capital first commits, the foot of the rising curve, so it sits below
        // them and the curve's slope carries the marginal unit up towards them.
        hurdle_spread: 0.04,
        marginal_return_slope: 0.0002,
        formation_lag: 3,
        // Set by the rule below: the central genome's opening requirement.
        entrant_capital: 0.0,
        // The fallback prior, used only when nothing in the market is making
        // money: the mid-population genome, jittered across the founders' spread.
        population: GenomePopulation::new(genome_of(1, 0.5), 0.25),
        // Selection over the genome (P12): entrants inherit from the incumbents
        // that are making money, with enough mutation to keep the population from
        // collapsing to clones. The strength is scaled to the return on capital a
        // syndicate actually earns (a few percent to a few tens of percent), so it
        // discriminates across that range rather than saturating on it.
        inheritance: Some(Inheritance {
            mutation_rate: 0.08,
            selection_strength: 8.0,
        }),
    })
    .with_yield_process(BASELINE_YIELD)
    // The insured population: the cohort above fixes only how many risks sit
    // in each territory — what they ARE is drawn here, dispersed in size, in
    // willingness-to-pay, and in the loss-proneness of the asset itself. The draw
    // runs on its own generator, so a spread sweep moves the risks and nothing
    // else, and at zero spread the market is a homogeneous cohort.
    .with_insured_population(reference_insured_population(seed))
    // Each founder opens at its requirement on its opening book, and entrants'
    // fresh capital follows the same rule (*Capital lifecycle*).
    .with_capital_at_opening_requirement()
}

/// The reference market's **insured population**: the population averages the
/// market is calibrated on, dispersed at [`INSURED_SPREAD`]. Its
/// generator is seeded off the market seed, so a fresh seed draws a fresh
/// population of risks as well as a fresh sequence of years.
pub fn reference_insured_population(seed: u64) -> InsuredPopulation {
    InsuredPopulation::homogeneous(MEAN_SUM_INSURED, MEAN_RISK_AVERSION)
        .dispersed(INSURED_SPREAD, seed ^ 0x1D_5E_A5_ED)
}

/// The reference population's mean sum insured — the average of a dispersed
/// population, and the value every insured carries at zero spread.
const MEAN_SUM_INSURED: f64 = 100.0;

/// The reference population's mean risk aversion: the WTP loading on expected loss.
const MEAN_RISK_AVERSION: f64 = 2.0;

/// The reference market's **population spread**: how widely the insureds
/// differ. Wide enough that a chronic loss-generator burns a multiple of what a
/// benign risk does — the signal experience rating has to find — and narrow enough
/// that the population still averages to the market attritional peril and every
/// insured is still a buyer of cover (risk aversion stays above 1). Calibration;
/// the *form* — a mean-preserving dispersion around a market-level average — is
/// the design.
pub const INSURED_SPREAD: f64 = 0.3;

/// The reference market's **baseline macro environment** (read by P1.3 and P1.4): a moderate,
/// persistent interest-rate regime. Persistence near 0.85 gives rate regimes that
/// last several years — the empirical interest-rate cycle the underwriting cycle's
/// period is documented to track. Like every other constant here it is calibration;
/// the *form* (exogenous AR(1)) is the design. A scenario overrides it with
/// [`Market::with_yield_process`].
pub const BASELINE_YIELD: YieldProcess = YieldProcess {
    mean: 0.045,
    persistence: 0.85,
    volatility: 0.012,
    initial: 0.045,
    seed: 0x59_49_45_4C_44,
};

/// The salt of the fork the year's believed attritional years are drawn off
/// (see [`Rng::fork`]).
const ATTRITIONAL_BELIEF_SALT: u64 = 0xA7_72_17_10_4A_15;

/// The seed of the believed years an [opening requirement](Market::opening_requirement)
/// is read off: fixed, so founding capital is a function of the genome and the
/// market alone.
const OPENING_BOOK_SEED: u64 = 0x0B_E2_B0_0C;

/// [`Market::opening_requirement`] on the market's `territories` and its
/// attritional `peril`.
fn opening_requirement_on(
    territories: &[TerritoryMarket],
    peril: &AttritionalPeril,
    genome: &SyndicateGenome,
) -> f64 {
    let book = opening_book_on(territories, genome);
    let assets: usize = territories.iter().map(|t| t.insureds.len()).sum();
    let mut rng = Rng::seeded(OPENING_BOOK_SEED);
    let sample = TailSample::draw_with_attritional(
        &genome.cat_model,
        &book.zones(),
        peril,
        assets,
        genome.exposure.tail_trials,
        &mut rng,
    );
    genome
        .exposure
        .capital_requirement_from(&book, &sample, None)
}

// ============================================================================
// The self-selection experiment (P9)
// ----------------------------------------------------------------------------
// The instrument the experience-rating diagnosis is read on. Each arm is the
// reference market with one or both of two knobs moved — how much of the loss
// cost is rateable at all, and how close price sits to what the pool will pay
// (the budget, which is what keeps the reference market from self-selecting,
// P9.1) — and each arm is run twice on the same seed: once rating the
// broker-presented loss records, once with credibility pinned so high that nothing
// is rated. Both runs see the same population, so the gap between the pools they
// take on is the rating and nothing else. Heterogeneity is excluded by
// construction, not by argument.
// ============================================================================

/// One **arm** of the self-selection experiment (P9): a regime the reference
/// market is moved into so the mechanism can be read where it should be loudest.
#[derive(Debug, Clone, PartialEq)]
pub struct SelfSelectionArm {
    /// The arm's label, carried through to the emitted row.
    pub name: String,
    /// Scaling on the **catastrophe regime** — the loss-cost composition. `1.0` is
    /// the reference market; `0.0` is an attritional-only class in which the whole
    /// loss cost is the component experience rating is allowed to rate.
    pub cat_frequency_scale: f64,
    /// The insured population's **mean risk aversion** — where price sits relative
    /// to willingness-to-pay. The reference population's mean leaves the market
    /// soft against WTP; nearer `1.0` there is no slack to climb through.
    pub mean_risk_aversion: f64,
}

impl SelfSelectionArm {
    /// The reference market, unmoved: the arm every other arm is read against.
    pub fn reference(name: &str) -> Self {
        Self {
            name: name.to_string(),
            cat_frequency_scale: 1.0,
            mean_risk_aversion: MEAN_RISK_AVERSION,
        }
    }

    /// The reference market with the catastrophe regime switched off: an
    /// attritional-only class, the whole loss cost rateable and nothing else moved.
    pub fn attritional_only(name: &str) -> Self {
        Self {
            cat_frequency_scale: 0.0,
            ..Self::reference(name)
        }
    }

    /// The reference market with the pool's willingness-to-pay pulled down onto the
    /// price: the budget's slack removed and nothing else moved.
    pub fn tight_budget(name: &str, mean_risk_aversion: f64) -> Self {
        Self {
            mean_risk_aversion,
            ..Self::reference(name)
        }
    }

    /// The market this arm runs in, before the rating control is applied.
    fn market(&self, seed: u64) -> Market {
        let population = InsuredPopulation::homogeneous(MEAN_SUM_INSURED, self.mean_risk_aversion)
            .dispersed(INSURED_SPREAD, seed ^ 0x1D_5E_A5_ED);
        demonstration_market(seed)
            .with_cat_frequency_scale(self.cat_frequency_scale)
            .with_insured_population(population)
    }
}

/// One emitted row: an arm run at one seed, rated against its own unrated control.
#[derive(Debug, Clone, PartialEq)]
pub struct SelfSelectionRow {
    pub arm: String,
    pub seed: u64,
    /// The mean burning cost of the pool the **rated** market took on: `1.0` is a
    /// market carrying exactly the population's average hazard, below it a market
    /// that has selected the better risks.
    pub rated_pool_burning_cost: f64,
    /// The same for the **unrated** control, which rates nothing and therefore
    /// carries whatever the population is.
    pub unrated_pool_burning_cost: f64,
    /// The **self-selection gap**: unrated less rated. Positive is rating leaving
    /// the worse risks behind; it is the effect size P9 is claimed on.
    pub selection_gap: f64,
    /// The share of the offered limit the rated market's pool kept — the
    /// **band-shedding** reading (`1.0` is a pool that bought everything).
    pub rated_limit_bound_share: f64,
    /// The same for the unrated control. Rated below unrated is rating shrinking
    /// towers, the response that never reaches `insured_declines`.
    pub unrated_limit_bound_share: f64,
    /// Mean insureds per year that bought **nothing at all** in the rated arm.
    pub rated_declines: f64,
    /// The same for the unrated control.
    pub unrated_declines: f64,
    /// The rated arm's mean **offered price over willingness-to-pay** — how much
    /// slack a surcharge has to climb through (cause 1).
    pub offered_price_to_wtp: f64,
    /// The rated arm's mean **attritional share of the loss cost** — the ceiling on
    /// how far a surcharge can move a price at all (cause 2).
    pub attritional_share: f64,
    /// The rated arm's mean **rate index** (AP/TP): how soft the market ran.
    pub rate_index: f64,
}

/// Run one arm of the self-selection experiment at one seed: the same market,
/// rated and unrated, for `years` years each.
pub fn run_self_selection_arm(arm: &SelfSelectionArm, seed: u64, years: usize) -> SelfSelectionRow {
    /// Credibility so high that no record earns any weight: the control arm rates
    /// nothing, on the same market with the same seed.
    const UNRATED_K: f64 = 1e12;
    let run = |market: Market| -> Vec<YearReport> {
        let mut market = market;
        (0..years).map(|_| market.step_year()).collect()
    };
    let rated = run(arm.market(seed));
    let unrated = run(arm.market(seed).with_credibility_k(UNRATED_K));
    // The pool reading is meaningless in a year that took on no attritional
    // exposure at all, so those years are not averaged in.
    let pool = |reports: &[YearReport]| {
        let live: Vec<f64> = reports
            .iter()
            .map(|r| r.pool_burning_cost)
            .filter(|&b| b > 0.0)
            .collect();
        if live.is_empty() {
            0.0
        } else {
            live.iter().sum::<f64>() / live.len() as f64
        }
    };
    let mean = |reports: &[YearReport], of: fn(&YearReport) -> f64| {
        if reports.is_empty() {
            0.0
        } else {
            reports.iter().map(of).sum::<f64>() / reports.len() as f64
        }
    };
    let rated_pool_burning_cost = pool(&rated);
    let unrated_pool_burning_cost = pool(&unrated);
    SelfSelectionRow {
        arm: arm.name.clone(),
        seed,
        rated_pool_burning_cost,
        unrated_pool_burning_cost,
        selection_gap: unrated_pool_burning_cost - rated_pool_burning_cost,
        rated_limit_bound_share: mean(&rated, |r| r.limit_bound_share()),
        unrated_limit_bound_share: mean(&unrated, |r| r.limit_bound_share()),
        rated_declines: mean(&rated, |r| r.insured_declines as f64),
        unrated_declines: mean(&unrated, |r| r.insured_declines as f64),
        offered_price_to_wtp: mean(&rated, |r| r.offered_price_to_wtp),
        attritional_share: mean(&rated, |r| r.attritional_share),
        rate_index: mean(&rated, |r| r.rate_index),
    }
}

// ============================================================================
// The cat-model homogeneity sweep (P14)
// ============================================================================

/// One **arm** of the homogeneity sweep: a setting of the two belief knobs, plus
/// an optional herding override that pins the price channel so the belief channel
/// can be read on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct HomogeneityArm {
    /// The arm's label, carried through to the emitted row.
    pub name: String,
    /// The population's heterogeneity spread — low is a homogeneous market.
    pub heterogeneity_spread: f64,
    /// The population's shared bias from the truth — negative is optimistic.
    pub shared_bias: f64,
    /// If set, every syndicate's herding susceptibility is pinned here. `None`
    /// leaves the reference market's own susceptibilities alone.
    pub herding: Option<f64>,
}

/// A **controlled experiment in the spread/bias knobs**: the same reference market,
/// the same seeds, the same everything, run once per arm. Only belief moves.
#[derive(Debug, Clone, PartialEq)]
pub struct HomogeneitySweep {
    pub years: usize,
    pub seeds: Vec<u64>,
    pub arms: Vec<HomogeneityArm>,
    /// A common scaling of the market's capital endowment, applied identically to
    /// every arm. `1.0` is the reference market. It is not part of the experiment —
    /// it sets how thickly capitalised the market the experiment runs in is.
    pub capital_scale: f64,
}

impl HomogeneitySweep {
    /// The **reference sweep**: the 2×2 of homogeneity against bias, so the
    /// systemic-risk claim is read off a contrast and not a single cell.
    /// Homogeneous-and-correct is the control that shows homogeneity alone is
    /// harmless; scattered-and-biased is the control that shows the same average
    /// error, diversified, is survivable.
    pub fn reference(
        years: usize,
        seeds: Vec<u64>,
        bias: f64,
        spread: f64,
        herding: Option<f64>,
        capital_scale: f64,
    ) -> Self {
        /// A homogeneous market is not *literally* identical — it is a market whose
        /// syndicates all but agree. Two per cent of dispersion is that.
        const TIGHT: f64 = 0.02;
        let wide = spread;
        let arm = |name: &str, spread: f64, shared_bias: f64| HomogeneityArm {
            name: name.to_string(),
            heterogeneity_spread: spread,
            shared_bias,
            herding,
        };
        Self {
            years,
            seeds,
            capital_scale,
            arms: vec![
                arm("homogeneous_biased", TIGHT, bias),
                arm("scattered_biased", wide, bias),
                arm("homogeneous_calibrated", TIGHT, 0.0),
                arm("scattered_calibrated", wide, 0.0),
            ],
        }
    }
}

/// One emitted row: an arm run at one seed, and what the market did.
#[derive(Debug, Clone, PartialEq)]
pub struct HomogeneityRow {
    pub arm: String,
    pub seed: u64,
    pub heterogeneity_spread: f64,
    pub shared_bias: f64,
    /// The mean herding susceptibility the arm actually ran at.
    pub herding: f64,
    /// The market's **mean believed cat load as a multiple of the true load** at
    /// formation. Below one is a market that underprices catastrophe; the distance
    /// from one is the mispricing the bias injects, before any loss arrives.
    pub belief_load_ratio: f64,
    /// The **dispersion** of that ratio across the founders — near zero is a market
    /// that agrees with itself, whether or not it is right.
    pub belief_dispersion: f64,
    /// Syndicates that hit the zero floor over the run.
    pub insolvencies: usize,
    /// The most failures in any single year — the clustering the phenomenon is about.
    pub peak_year_insolvencies: usize,
    /// The first year a syndicate failed, or `-1` if none ever did.
    pub first_insolvency_year: i64,
    /// Years in which at least one syndicate failed.
    pub insolvency_years: usize,
    /// Mean effective rate index over the run — below one is writing under the
    /// technical floor.
    pub mean_rate_index: f64,
    /// Mean combined ratio over the run.
    pub mean_combined_ratio: f64,
    /// The worst single year's combined ratio.
    pub worst_combined_ratio: f64,
    /// Capital standing at the end, summed over the roster.
    pub final_capital: f64,
    pub final_solvent: usize,
}

impl HomogeneityRow {
    /// The emitted columns, in order — the single source of truth both the CSV and
    /// the JSON render from, exactly as [`YearReport`] does.
    fn columns(&self) -> [(&'static str, String); 16] {
        [
            ("arm", self.arm.clone()),
            ("seed", self.seed.to_string()),
            (
                "heterogeneity_spread",
                format!("{:.4}", self.heterogeneity_spread),
            ),
            ("shared_bias", format!("{:.4}", self.shared_bias)),
            ("herding", format!("{:.4}", self.herding)),
            (
                "belief_load_ratio",
                format!("{:.6}", self.belief_load_ratio),
            ),
            (
                "belief_dispersion",
                format!("{:.6}", self.belief_dispersion),
            ),
            ("insolvencies", self.insolvencies.to_string()),
            (
                "peak_year_insolvencies",
                self.peak_year_insolvencies.to_string(),
            ),
            (
                "first_insolvency_year",
                self.first_insolvency_year.to_string(),
            ),
            ("insolvency_years", self.insolvency_years.to_string()),
            ("mean_rate_index", format!("{:.6}", self.mean_rate_index)),
            (
                "mean_combined_ratio",
                format!("{:.6}", self.mean_combined_ratio),
            ),
            (
                "worst_combined_ratio",
                format!("{:.6}", self.worst_combined_ratio),
            ),
            ("final_capital", format!("{:.2}", self.final_capital)),
            ("final_solvent", self.final_solvent.to_string()),
        ]
    }

    /// The sweep's CSV header, column for column with [`csv_row`](Self::csv_row).
    pub const CSV_HEADER: &'static str = "arm,seed,heterogeneity_spread,shared_bias,herding,belief_load_ratio,belief_dispersion,insolvencies,peak_year_insolvencies,first_insolvency_year,insolvency_years,mean_rate_index,mean_combined_ratio,worst_combined_ratio,final_capital,final_solvent";

    pub fn csv_row(&self) -> String {
        self.columns().map(|(_, v)| v).join(",")
    }
}

/// Run one arm of the sweep at one seed on the reference market.
///
/// The arm is applied to the market *before* it steps: the belief population
/// governs the founders on the roster and the entrant population alike, and the
/// optional herding pin is applied the same way. Nothing else differs between
/// arms — same seed, same insureds, same true cat process, same macro yield.
pub fn run_homogeneity_arm(
    arm: &HomogeneityArm,
    seed: u64,
    years: usize,
    capital_scale: f64,
) -> HomogeneityRow {
    let truth = demonstration_genome().cat_model;
    let mut market = homogeneity_market(arm, seed, capital_scale);

    let true_load = truth.believed_annual_load();
    let founders = market.roster_size();
    let ratios: Vec<f64> = (0..founders)
        .map(|i| market.cat_model(SyndicateId(i)).believed_annual_load() / true_load)
        .collect();
    let belief_load_ratio = ratios.iter().sum::<f64>() / ratios.len() as f64;
    let belief_dispersion = population_std(&ratios, belief_load_ratio);
    let herding = (0..founders)
        .map(|i| market.herding_susceptibility(SyndicateId(i)))
        .sum::<f64>()
        / founders as f64;

    let reports = market.run(years);
    let insolvencies: usize = reports.iter().map(|r| r.insolvencies).sum();
    let peak_year_insolvencies = reports.iter().map(|r| r.insolvencies).max().unwrap_or(0);
    let first_insolvency_year = reports
        .iter()
        .find(|r| r.insolvencies > 0)
        .map(|r| r.year as i64)
        .unwrap_or(-1);
    let insolvency_years = reports.iter().filter(|r| r.insolvencies > 0).count();
    let mean_rate_index = reports.iter().map(|r| r.rate_index).sum::<f64>() / reports.len() as f64;
    let mean_combined_ratio =
        reports.iter().map(|r| r.combined_ratio).sum::<f64>() / reports.len() as f64;
    let worst_combined_ratio = reports.iter().map(|r| r.combined_ratio).fold(0.0, f64::max);
    let final_capital = (0..market.roster_size())
        .map(|i| market.capital(SyndicateId(i)))
        .sum();

    HomogeneityRow {
        arm: arm.name.clone(),
        seed,
        heterogeneity_spread: arm.heterogeneity_spread,
        shared_bias: arm.shared_bias,
        herding,
        belief_load_ratio,
        belief_dispersion,
        insolvencies,
        peak_year_insolvencies,
        first_insolvency_year,
        insolvency_years,
        mean_rate_index,
        mean_combined_ratio,
        worst_combined_ratio,
        final_capital,
        final_solvent: reports.last().map(|r| r.solvent_count).unwrap_or(0),
    }
}

/// The market one arm of the sweep runs in at one seed, before it steps: the
/// reference market at `capital_scale`, with the arm's belief population and
/// optional herding pin applied. Shared with S10's slow re-read, which reads
/// the insolvency path in the biased arm's market because it reaches the floor.
pub fn homogeneity_market(arm: &HomogeneityArm, seed: u64, capital_scale: f64) -> Market {
    // The scenario centres belief on the true process and then offsets it by the
    // arm's bias. Reading the truth here is the *scenario author* calibrating an
    // experiment; no agent ever gets this number.
    let truth = demonstration_genome().cat_model;
    let beliefs = CatBeliefPopulation {
        centre: truth,
        heterogeneity_spread: arm.heterogeneity_spread,
        shared_bias: arm.shared_bias,
    };
    // Inheritance is switched OFF for the sweep, deliberately: P14 is a controlled
    // experiment in the belief knobs, and it needs the cat-belief population to
    // govern founders and entrants alike. With success-weighted inheritance live an
    // entrant's belief would come from whichever incumbent happened to prosper, so
    // the arm's spread and bias would no longer be the only things that differ.
    let mut market = demonstration_market(seed)
        .with_capital_scale(capital_scale)
        .with_inheritance(None)
        .with_cat_beliefs(beliefs);
    if let Some(h) = arm.herding {
        market = market.with_herding_susceptibility(h);
    }
    market
}

/// Run the whole sweep: every arm at every seed, in arm-major order. The multi-seed
/// shape is the point — a single seed cannot distinguish a systemic mechanism from
/// one unlucky draw.
pub fn run_homogeneity_sweep(sweep: &HomogeneitySweep) -> Vec<HomogeneityRow> {
    let mut rows = Vec::with_capacity(sweep.arms.len() * sweep.seeds.len());
    for arm in &sweep.arms {
        for &seed in &sweep.seeds {
            rows.push(run_homogeneity_arm(
                arm,
                seed,
                sweep.years,
                sweep.capital_scale,
            ));
        }
    }
    rows
}

/// Render the sweep as machine-readable CSV: the documented header then one row
/// per arm-seed, nothing else.
pub fn homogeneity_rows_to_csv(rows: &[HomogeneityRow]) -> String {
    let mut out = String::from(HomogeneityRow::CSV_HEADER);
    for row in rows {
        out.push('\n');
        out.push_str(&row.csv_row());
    }
    out
}

/// Render the sweep as a JSON array of objects, keyed by the same columns. The arm
/// name is the one string field, and arm names are plain identifiers, so the
/// hand-rolled quoting stays honest.
pub fn homogeneity_rows_to_json(rows: &[HomogeneityRow]) -> String {
    let mut out = String::from("[");
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('{');
        for (j, (key, value)) in row.columns().iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(key);
            out.push_str("\":");
            if key == &"arm" {
                out.push('"');
                out.push_str(value);
                out.push('"');
            } else {
                out.push_str(value);
            }
        }
        out.push('}');
    }
    out.push(']');
    out
}

/// A line written on a band of one insured's tower: a `share` of the band's
/// limit exposed to the zone's catastrophes, the `net_premium` it brought in, and
/// the same share of the band over the asset for its attritional strikes, at the
/// syndicate's own view of the risk (`scale`, see [`attritional_scale`]).
fn written_line(
    territory: Territory,
    asset: usize,
    sum_insured: f64,
    band: Layer,
    share: f64,
    net_premium: f64,
    scale: f64,
) -> NetLine {
    NetLine::new(territory, share * band.limit)
        .with_premium(net_premium)
        .with_attritional(AttritionalLine {
            asset,
            sum_insured,
            layer: band,
            share,
            scale,
        })
}

/// Where each territory's insureds start among the market's assets: an insured's
/// asset index is its territory's offset plus its place in the cohort, the index
/// the believed attritional draws are addressed by.
fn asset_offsets(territories: &[TerritoryMarket]) -> Vec<usize> {
    territories
        .iter()
        .scan(0usize, |next, tm| {
            let offset = *next;
            *next += tm.insureds.len();
            Some(offset)
        })
        .collect()
}

/// A genome's **opening book** on the market's territories: its target line on
/// every risk in them, each over the whole of the asset's tower, at the market's
/// view of the risk (a founder has no experience) and with no premium (none has
/// been written). See [`Market::opening_book`].
fn opening_book_on(territories: &[TerritoryMarket], genome: &SyndicateGenome) -> NetBook {
    let offsets = asset_offsets(territories);
    NetBook {
        lines: territories
            .iter()
            .zip(offsets)
            .flat_map(|(tm, offset)| {
                tm.insureds.iter().enumerate().map(move |(i, insured)| {
                    let si = insured.asset.sum_insured;
                    written_line(
                        tm.territory,
                        offset + i,
                        si,
                        Layer::full_value(si),
                        genome.target_line,
                        0.0,
                        1.0,
                    )
                })
            })
            .collect(),
    }
}

/// Place every solvent primary's **outward reinsurance programme** for the year.
///
/// Each primary buys one layer on its own aggregate portfolio loss, sized off its
/// *current* capital, from a panel drawn out of the shared reinsurer pool; the
/// ceded premium leaves its capital and its net earned premium and arrives as the
/// reinsurers' own income; and each reinsurer books its share of the treaty limit
/// into its net book, zone by zone, so its portfolio tail measure sees the same
/// accumulation the primaries do.
///
/// Everything here is existing machinery pointed at portfolio loss: [`Layer`],
/// [`Panel`], [`technical_premium`], the syndicate capital balance. There is no
/// reinsurer-specific pricing, capital, or settlement code anywhere.
#[allow(clippy::too_many_arguments)]
fn place_outward_programmes(
    programme: &ReinsuranceProgramme,
    agents: &mut [SyndicateAgent],
    capitals: &mut [Syndicate],
    reinsurers: &mut [SyndicateAgent],
    reinsurer_capitals: &mut [Syndicate],
    prior_books: &[NetBook],
    reinsurer_beliefs: &[YearBeliefs],
) {
    let solvent_reinsurers: Vec<usize> = reinsurer_capitals
        .iter()
        .enumerate()
        .filter(|(_, c)| c.is_solvent())
        .map(|(i, _)| i)
        .collect();
    for i in 0..agents.len() {
        agents[i].treaty = None;
        let capital = capitals[i].capital();
        if capital <= 0.0 || solvent_reinsurers.is_empty() || programme.panel_size == 0 {
            continue;
        }
        let layer = Layer {
            attachment: programme.retention_fraction * capital,
            limit: programme.limit_fraction * capital,
        };
        if layer.limit <= 0.0 {
            continue;
        }
        // The panel: a rotating window over the shared pool, so consecutive
        // primaries' panels overlap rather than partition it.
        let panel_ids: Vec<SyndicateId> = (0..programme.panel_size.min(solvent_reinsurers.len()))
            .map(|k| SyndicateId(solvent_reinsurers[(i + k) % solvent_reinsurers.len()]))
            .collect();
        let panel = Panel::subscribe(
            &panel_ids,
            programme.reinsurer_line * panel_ids.len() as f64,
        );

        // The primary's aggregate exposure the treaty sits over, and how it
        // splits across zones — the reinsurer books its share of the limit
        // zone by zone, so its own portfolio tail measure sees the same
        // accumulation the primaries do.
        let zones = prior_books[i].zones();
        let total_exposure: f64 = zones.iter().map(|&z| prior_books[i].zone_exposure(z)).sum();
        let exposure = if total_exposure > 0.0 {
            total_exposure
        } else {
            layer.attachment + layer.limit
        };

        // The lead reinsurer quotes TP-style off ITS OWN cat model, book and
        // hurdle rate — the identical pricing path a primary uses on an
        // inwards layer, pointed at portfolio loss instead of an asset.
        let lead = &reinsurers[panel_ids[0].0];
        let risk = LayerExposure {
            layer,
            exposure,
            territory: zones.first().copied().unwrap_or(Territory(0)),
            reinstatement: ReinstatementTerms::none(),
            // A treaty's subject is a portfolio, not an insured asset: there is no
            // broker-presented loss record to rate it by.
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let experience = AttritionalExperience {
            own_burning_cost: 0.0,
            benchmark: 0.0,
            volume: 10.0,
        };
        let tp = technical_premium_from(
            &risk,
            &lead.book,
            &reinsurer_beliefs[panel_ids[0].0].pricing,
            &experience,
            &lead.genome.pricing,
        )
        .technical_premium;
        let ceded = tp * lead.avt * panel.placed_portion();

        // Ceded premium is an explicit deduction in the gross-to-net
        // statement: it leaves the primary's capital and its NEP, and
        // arrives as the reinsurers' own premium income.
        capitals[i].settle(ceded);
        agents[i].ceded_premium = ceded;
        agents[i].premium -= ceded;
        for entry in &panel.entries {
            let share = if panel.placed_portion() > 0.0 {
                entry.share / panel.placed_portion()
            } else {
                0.0
            };
            reinsurer_capitals[entry.syndicate.0].credit(share * ceded);
            reinsurers[entry.syndicate.0].premium += share * ceded;
            // The reinsurer's share of the limit, spread across the primary's
            // zones in proportion to where that exposure actually sits.
            if total_exposure > 0.0 {
                for &z in &zones {
                    let weight = prior_books[i].zone_exposure(z) / total_exposure;
                    reinsurers[entry.syndicate.0]
                        .book
                        .lines
                        .push(NetLine::new(z, entry.share * layer.limit * weight));
                }
            }
        }
        agents[i].treaty = Some(ReinsuranceTreaty { layer, panel });
    }
}

/// Attribute a panel's settlements back to the agents' loss/premium tallies. The
/// substrate guarantees the loss-settlement invariants on the settlements; this
/// re-checks them as the engine's hard gate (no claim above its share, no negative
/// settlement or shortfall) so a violation anywhere in a run panics loudly.
fn attribute(settlements: &[EventSettlement], panel: &Panel, agents: &mut [SyndicateAgent]) {
    for es in settlements {
        for (entry, settled) in panel.entries.iter().zip(&es.claim) {
            assert!(
                settled.settled >= 0.0 && settled.shortfall >= 0.0,
                "settlement is non-negative"
            );
            agents[entry.syndicate.0].gross_losses += settled.settled;
        }
        for (entry, credit) in panel.entries.iter().zip(&es.reinstatement_credits) {
            agents[entry.syndicate.0].premium += credit;
        }
    }
}

/// The reinstatement premium across a layer's settlements that members on the
/// zero floor could not keep: each member's share of it less what it was
/// credited. It is their release, and goes to the Central Fund.
fn reinstatement_release(settlements: &[EventSettlement], panel: &Panel) -> f64 {
    settlements
        .iter()
        .flat_map(|es| {
            panel
                .entries
                .iter()
                .zip(&es.reinstatement_credits)
                .map(|(entry, credited)| entry.share * es.reinstatement_premium - credited)
        })
        .sum()
}

/// Keep each subscriber's part of what the Central Fund `payment` met on a
/// layer's settlements, and of what it left unpaid, on that subscriber's own
/// tally: a cedent's floor is tested net of its recoveries at year-end, and a
/// recovery that meets those claims repays exactly these amounts. The fund meets
/// the layer's shortfall as one sum, so each subscriber's part is pro rata.
fn attribute_shortfall(
    settlements: &[EventSettlement],
    panel: &Panel,
    payment: FundPayment,
    agents: &mut [SyndicateAgent],
) {
    let total = payment.paid + payment.unpaid;
    if total <= 0.0 {
        return;
    }
    let paid_fraction = payment.paid / total;
    for es in settlements {
        for (entry, settled) in panel.entries.iter().zip(&es.claim) {
            let agent = &mut agents[entry.syndicate.0];
            agent.fund_advanced += paid_fraction * settled.shortfall;
            agent.fund_unpaid += (1.0 - paid_fraction) * settled.shortfall;
        }
    }
}

/// The claim shortfall across a layer's settlements: the shares its insolvent
/// subscribers could not pay, which go to the Central Fund.
fn shortfall_of(settlements: &[EventSettlement]) -> f64 {
    settlements
        .iter()
        .flat_map(|es| es.claim.iter())
        .map(|s| s.shortfall)
        .sum()
}

/// Apply a signed reserve movement to capital: a positive amount is a debit
/// (adverse development or a conservative booking), a negative one a credit
/// (favourable development or an optimistic booking). Debits go through
/// [`Syndicate::settle`], so the **hard zero floor** binds on development exactly
/// as it does on a claim — an exhausted syndicate cannot pay adverse development
/// either, and the shortfall is unrecovered. Credits go through
/// [`Syndicate::credit`], so the floor is absorbing: returns the release a
/// syndicate on the floor cannot keep (zero otherwise).
fn apply_to_capital(syndicate: &mut Syndicate, movement: f64) -> f64 {
    if movement > 0.0 {
        syndicate.settle(movement);
        0.0
    } else if movement < 0.0 {
        credit_or_release(syndicate, -movement)
    } else {
        0.0
    }
}

/// Credit `amount` to a syndicate and return its **release**: the part a
/// syndicate on the zero floor cannot keep, which the engine sends to the
/// Central Fund.
fn credit_or_release(syndicate: &mut Syndicate, amount: f64) -> f64 {
    amount.max(0.0) - syndicate.credit(amount)
}

/// Where a cedent's reinsurance recovery went once it netted against the year's
/// claims (see [`recover_net`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetRecovery {
    /// Credited to the cedent's capital.
    pub kept: f64,
    /// Returned to the Central Fund: what it advanced this year on the claims
    /// the cedent could not pay, now met by the recovery.
    pub repaid_to_fund: f64,
    /// Paid on this year's claims the fund had left unpaid.
    pub unpaid_met: f64,
    /// The cedent's **release** to the fund: the recovery of a syndicate that
    /// is on the floor net of it.
    pub release: f64,
}

/// Credit a cedent's reinsurance `recovery` with the floor tested **net** of it
/// (#145): at Lloyd's a member's solvency is tested against its claims less the
/// recoveries due on them (domain §2 *Capital & solvency framework*).
///
/// The engine settles gross claims through the year and the treaty at year-end,
/// so a cedent can reach the floor on gross claims its recovery would have met.
/// If it `opened_solvent` this year and the recovery exceeds what it could not
/// pay (`advanced` by the Central Fund, and `unpaid` where the fund was dry), it
/// never failed: the recovery meets those claims and the rest is its capital. A
/// cedent on the floor net of its recovery, or since an earlier year, keeps
/// nothing, and the recovery is its release.
pub fn recover_net(
    syndicate: &mut Syndicate,
    opened_solvent: bool,
    recovery: f64,
    advanced: f64,
    unpaid: f64,
) -> NetRecovery {
    let recovery = recovery.max(0.0);
    if !syndicate.is_solvent() && opened_solvent && recovery > advanced + unpaid {
        let kept = recovery - advanced - unpaid;
        syndicate.capital = kept;
        return NetRecovery {
            kept,
            repaid_to_fund: advanced,
            unpaid_met: unpaid,
            release: 0.0,
        };
    }
    let kept = syndicate.credit(recovery);
    NetRecovery {
        kept,
        repaid_to_fund: 0.0,
        unpaid_met: 0.0,
        release: recovery - kept,
    }
}

/// Population standard deviation about a supplied `mean` (zero for fewer than two
/// samples).
fn population_std(values: &[f64], mean: f64) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
    variance.sqrt()
}

#[cfg(test)]
/// The suite runs in **two lanes**, mirroring the two tiers of behaviour the
/// model is built on (see `docs/system-design/README.md`).
///
/// * **Fast lane** — `cargo test -- --skip slow_`. Unit tests and diagnostic
///   invariants: exact instrument readings that must be instant, so they can be
///   run continuously.
/// * **Slow lane** — `cargo test slow_`. The multi-decade phenomenon
///   experiments, read over seed panels. A plain `cargo test` runs both lanes.
///   Each stores its reading of the hypotheses it tests ([`readings`]) and
///   reports the phenomenon rather than asserting on it: it fails only on a
///   broken run or an exact (`E`) counterexample.
///
/// The classification rule: does the test step a market for years and assert on
/// *emergent statistics*? Slow lane. Does it call a function and check its
/// output — or step a market and check an invariant that must hold in every year
/// regardless? Fast lane. Slow-lane tests carry a `slow_` name prefix, and no
/// fast-lane test does. The slow lane is deferred, never skipped.
mod tests {
    use super::*;
    use crate::readings::{Reader, Rule, Sign};

    #[test]
    fn bühlmann_straub_credibility_rises_with_information_content() {
        // Z = n / (n + k): credibility as a function of the VOLUME of own
        // experience n against the per-syndicate parameter k. With no own data
        // Z is 0 (lean entirely on the benchmark); as n grows past k, Z passes a
        // half and climbs toward 1 (trust own experience); it never reaches 1.
        let k = 10.0;
        assert_eq!(credibility(0.0, k), 0.0);
        assert!((credibility(10.0, k) - 0.5).abs() < 1e-12); // n == k → exactly a half
        assert!(credibility(90.0, k) > 0.89 && credibility(90.0, k) < 1.0);
        // Strictly increasing in n.
        assert!(credibility(5.0, k) < credibility(50.0, k));
    }

    #[test]
    fn attritional_elf_blends_own_burning_cost_and_benchmark_by_credibility() {
        // The attritional ELF is experience-updated: Z·own + (1−Z)·benchmark.
        // At full credibility (Z→1) it equals own burning cost; at zero
        // credibility (n = 0) it equals the benchmark; in between it interpolates.
        let own = 120.0;
        let benchmark = 80.0;
        let k = 10.0;

        // No own experience → lean entirely on the benchmark.
        assert!((attritional_elf(own, benchmark, 0.0, k) - benchmark).abs() < 1e-9);
        // n == k → Z = 0.5 → the midpoint of own and benchmark.
        assert!((attritional_elf(own, benchmark, 10.0, k) - 100.0).abs() < 1e-9);
        // Dense own experience → close to own burning cost.
        let dense = attritional_elf(own, benchmark, 1_000.0, k);
        assert!(dense > 119.0 && dense < own);
    }

    #[test]
    fn credibility_differs_between_a_dense_specialist_and_a_thin_generalist() {
        // Specialist/generalist divergence (P4) is straight from information
        // content: a narrow specialist with dense, low-variance data in its line
        // earns a high Z and trusts its own burning cost; a thin generalist earns
        // a low Z and leans on the industry benchmark — over the SAME own/benchmark
        // gap, so the only thing differing is the volume of own experience (and the
        // per-syndicate k).
        let own = 150.0; // both have observed the same own burning cost
        let benchmark = 100.0;

        // Dense specialist: many exposure-years of own data, tight k.
        let specialist_n = 200.0;
        let specialist_k = 8.0;
        let z_specialist = credibility(specialist_n, specialist_k);
        let elf_specialist = attritional_elf(own, benchmark, specialist_n, specialist_k);

        // Thin generalist: little own data, looser k.
        let generalist_n = 3.0;
        let generalist_k = 20.0;
        let z_generalist = credibility(generalist_n, generalist_k);
        let elf_generalist = attritional_elf(own, benchmark, generalist_n, generalist_k);

        // The specialist trusts itself far more than the generalist.
        assert!(
            z_specialist > 0.9,
            "specialist Z {z_specialist} should be near 1"
        );
        assert!(
            z_generalist < 0.2,
            "generalist Z {z_generalist} should be near 0"
        );
        assert!(z_specialist > z_generalist);

        // So the specialist's ELF sits close to its own burning cost, while the
        // generalist's is pulled toward the benchmark.
        assert!((elf_specialist - own).abs() < (elf_generalist - own).abs());
        assert!(elf_specialist > 145.0);
        assert!(elf_generalist < 110.0);
    }

    #[test]
    fn catastrophe_elf_is_layer_aware_and_falls_as_attachment_rises() {
        // The catastrophe ELF is the model-anchored expected annual cat loss to a
        // layer over its underlying exposure: derived from the syndicate's own
        // CatModel by flowing each believed event's damage up the layer. Because a
        // higher layer is reached only by larger events, the cat ELF falls sharply
        // as attachment rises (the loss-cost half of the layer-position gradient).
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let exposure = 1_000.0;
        let limit = 100.0;

        let working = Layer {
            attachment: 0.0,
            limit,
        };
        let upper = Layer {
            attachment: 400.0,
            limit,
        };

        let mut rng = Rng::seeded(2024);
        let elf_working = catastrophe_elf(&working, exposure, &model, 8_000, &mut rng);
        let mut rng = Rng::seeded(2024);
        let elf_upper = catastrophe_elf(&upper, exposure, &model, 8_000, &mut rng);

        assert!(
            elf_working > 0.0,
            "a cat-exposed working layer has positive ELF"
        );
        assert!(elf_upper > 0.0, "a reachable upper layer has positive ELF");
        assert!(
            elf_upper < elf_working,
            "upper-layer cat ELF {elf_upper} should be far below working {elf_working}"
        );
    }

    #[test]
    fn catastrophe_elf_is_model_anchored_and_unmoved_by_benign_experience() {
        // Cat ELF comes from the CatModel belief and is NEVER pulled down by a run
        // of loss-free years. We compute it, then "live through" a decade of benign
        // (zero realised loss) cat experience, and recompute: it is identical,
        // because catastrophe_elf consumes only the model — there is no experience
        // input to it (the truth/belief separation enforced by the type signature).
        let model = CatModel {
            annual_frequency: 0.5,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let exposure = 1_000.0;

        let mut rng = Rng::seeded(7);
        let elf_before = catastrophe_elf(&layer, exposure, &model, 8_000, &mut rng);

        // A decade of benign experience: realised cat losses are all zero. This is
        // a benign SAMPLE, not evidence the hazard fell — and it cannot touch the
        // model-anchored estimate.
        let benign_realised_losses = [0.0_f64; 10];
        assert!(benign_realised_losses.iter().all(|&l| l == 0.0));

        let mut rng = Rng::seeded(7);
        let elf_after = catastrophe_elf(&layer, exposure, &model, 8_000, &mut rng);

        assert_eq!(
            elf_before, elf_after,
            "benign experience must not move the model-anchored cat ELF"
        );
        // Contrast: were the cat ELF experience-updated like the attritional one,
        // the benign zero burning cost observed at high credibility (own = 0)
        // would collapse it toward zero against the model as benchmark — the
        // soft-market rate-erosion miscalibration the cat ELF is built to avoid.
        let experience_updated = attritional_elf(0.0, elf_before, 1_000.0, 10.0);
        assert!(experience_updated < 0.5 * elf_before);
    }

    #[test]
    fn the_actuarial_technical_price_loads_loss_cost_multiplicatively() {
        // ATP = loss_cost / target_loss_ratio. Dividing by a target loss ratio
        // below 1 is a MULTIPLICATIVE loading (× 1/target_LR > 1), the form that
        // self-funds the loading — additive loading systematically underprices.
        let loss_cost = 60.0;
        let target_loss_ratio = 0.6;
        let atp = actuarial_technical_price(loss_cost, target_loss_ratio);

        // The defining identity.
        assert!((atp - 100.0).abs() < 1e-9);
        // Multiplicative: the loaded price is a constant factor 1/target_LR above
        // loss cost, so doubling loss cost doubles ATP (a fixed factor, not a fixed
        // additive margin).
        assert!((atp / loss_cost - 1.0 / target_loss_ratio).abs() < 1e-12);
        let doubled = actuarial_technical_price(2.0 * loss_cost, target_loss_ratio);
        assert!((doubled - 2.0 * atp).abs() < 1e-9);
        // Equivalent to the multiplicative expense form gross = pure/(1−expense)
        // when the target loss ratio plays the role of (1 − expense_ratio).
        let expense_ratio = 1.0 - target_loss_ratio;
        assert!((atp - loss_cost / (1.0 - expense_ratio)).abs() < 1e-9);
        // The loading genuinely lifts the price above the pure loss cost.
        assert!(atp > loss_cost);
    }

    #[test]
    fn marginal_capital_is_the_layers_contribution_to_the_portfolio_tail_measure() {
        // marginal_capital(layer) = portfolio tail measure WITH the layer minus
        // WITHOUT it, over the syndicate's own book and cat-model belief. On an
        // empty book it is the standalone return-period loss the layer adds; it is
        // non-negative (a layer can only add exposure) and deterministic.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let empty = NetBook { lines: vec![] };
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let exposure = 1_000.0;
        let t0 = Territory(0);

        let risk = LayerExposure {
            layer,
            exposure,
            territory: t0,
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let mut rng = Rng::seeded(2024);
        let mc = marginal_capital(&empty, &risk, &model, 200.0, 8_000, &mut rng);
        assert!(
            mc > 0.0,
            "a cat-exposed working layer consumes tail capital"
        );

        // Deterministic given a seed.
        let mut rng = Rng::seeded(2024);
        let mc_again = marginal_capital(&empty, &risk, &model, 200.0, 8_000, &mut rng);
        assert_eq!(mc, mc_again);

        // Adding the layer to an existing book never lowers the tail (marginal ≥ 0).
        let book = NetBook {
            lines: vec![NetLine::new(t0, 500.0)],
        };
        let mut rng = Rng::seeded(11);
        let mc_on_book = marginal_capital(&book, &risk, &model, 200.0, 8_000, &mut rng);
        assert!(mc_on_book >= 0.0);
    }

    #[test]
    fn marginal_capital_is_layer_aware_so_an_unreachable_upper_layer_consumes_almost_none() {
        // The measure is layer-aware, not a flat limit charge: a layer attaching
        // far above any believable event almost never penetrates, so it adds
        // essentially nothing to the return-period loss — it consumes negligible
        // tail capital, while a working layer over the same exposure consumes much.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let empty = NetBook { lines: vec![] };
        let exposure = 1_000.0;
        let t0 = Territory(0);

        let working = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        // Attaches at 980 over exposure 1000: needs a damage fraction above 0.98,
        // far into the believed tail, so the 1-in-200 barely reaches it.
        let remote = Layer {
            attachment: 980.0,
            limit: 20.0,
        };

        let working_risk = LayerExposure {
            layer: working,
            exposure,
            territory: t0,
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let remote_risk = LayerExposure {
            layer: remote,
            exposure,
            territory: t0,
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let mut rng = Rng::seeded(2024);
        let mc_working = marginal_capital(&empty, &working_risk, &model, 200.0, 8_000, &mut rng);
        let mut rng = Rng::seeded(2024);
        let mc_remote = marginal_capital(&empty, &remote_risk, &model, 200.0, 8_000, &mut rng);

        assert!(mc_working > 0.0);
        // Per unit of limit the remote layer consumes far less tail capital.
        assert!(
            mc_remote / remote.limit < 0.2 * (mc_working / working.limit),
            "remote/limit {} not far below working/limit {}",
            mc_remote / remote.limit,
            mc_working / working.limit
        );
    }

    fn cat_model() -> CatModel {
        CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        }
    }

    #[test]
    fn the_technical_premium_is_the_actuarial_price_plus_a_cost_of_capital_loading() {
        // TP = ATP + hurdle_rate × marginal_capital(layer). The breakdown is
        // internally consistent: loss cost is attritional ELF + catastrophe ELF,
        // ATP loads it by the target loss ratio, and the cost-of-capital loading is
        // the per-syndicate hurdle rate on the marginal tail capital the layer
        // consumes.
        let model = cat_model();
        let book = NetBook { lines: vec![] };
        let risk = LayerExposure {
            layer: Layer {
                attachment: 0.0,
                limit: 100.0,
            },
            exposure: 1_000.0,
            territory: Territory(0),
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let experience = AttritionalExperience {
            own_burning_cost: 30.0,
            benchmark: 25.0,
            volume: 50.0,
        };
        let params = PricingParams {
            hurdle_rate: 0.15,
            credibility_k: 10.0,
            target_loss_ratio: 0.6,
            return_period: 200.0,
            tail_trials: 8_000,
        };

        let mut rng = Rng::seeded(2024);
        let tp = technical_premium(&risk, &book, &model, &experience, &params, &mut rng);

        // Components reconcile.
        assert!((tp.loss_cost - (tp.attritional_elf + tp.catastrophe_elf)).abs() < 1e-9);
        assert!(
            (tp.actuarial_technical_price - tp.loss_cost / params.target_loss_ratio).abs() < 1e-9
        );
        assert!((tp.cost_of_capital - params.hurdle_rate * tp.marginal_capital).abs() < 1e-9);
        assert!(
            (tp.technical_premium - (tp.actuarial_technical_price + tp.cost_of_capital)).abs()
                < 1e-9
        );

        // Both halves of loss cost are present and positive for a cat-exposed
        // working layer with attritional experience.
        assert!(tp.attritional_elf > 0.0 && tp.catastrophe_elf > 0.0);
        assert!(tp.cost_of_capital > 0.0);

        // A higher hurdle rate raises the technical premium through the loading
        // alone; a zero hurdle collapses TP onto the actuarial technical price.
        let greedier = PricingParams {
            hurdle_rate: 0.30,
            ..params
        };
        let mut rng = Rng::seeded(2024);
        let tp_greedier = technical_premium(&risk, &book, &model, &experience, &greedier, &mut rng);
        assert!(tp_greedier.technical_premium > tp.technical_premium);

        let no_hurdle = PricingParams {
            hurdle_rate: 0.0,
            ..params
        };
        let mut rng = Rng::seeded(2024);
        let tp_floor = technical_premium(&risk, &book, &model, &experience, &no_hurdle, &mut rng);
        assert!((tp_floor.technical_premium - tp_floor.actuarial_technical_price).abs() < 1e-9);
    }

    #[test]
    fn the_risks_loss_record_rates_the_attritional_loss_cost_and_never_the_cat_elf() {
        // Experience rating (P9) at quote time: the broker-presented loss record
        // travelling with the submission scales the ATTRITIONAL half of the loss
        // cost and nothing else. The catastrophe ELF is model-anchored — a benign
        // sample says nothing about a heavy tail — so it is byte-identical however
        // the risk has burnt.
        let model = cat_model();
        let book = NetBook { lines: vec![] };
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let experience = AttritionalExperience {
            own_burning_cost: 30.0,
            benchmark: 25.0,
            volume: 50.0,
        };
        let params = PricingParams {
            hurdle_rate: 0.15,
            credibility_k: 10.0,
            target_loss_ratio: 0.6,
            return_period: 200.0,
            tail_trials: 2_000,
        };

        let risk_of = |record: LossRecord| LayerExposure {
            layer,
            exposure: 1_000.0,
            territory: Territory(0),
            reinstatement: ReinstatementTerms::none(),
            loss_record: record,
            asset: None,
        };
        let price = |record: LossRecord| {
            let mut rng = Rng::seeded(2024);
            technical_premium(
                &risk_of(record),
                &book,
                &model,
                &experience,
                &params,
                &mut rng,
            )
        };

        let mut chronic = LossRecord::UNRATED;
        let mut clean = LossRecord::UNRATED;
        for _ in 0..40 {
            chronic.observe_year(3.0, 1.0);
            clean.observe_year(0.2, 1.0);
        }

        let unrated = price(LossRecord::UNRATED);
        let surcharged = price(chronic);
        let credited = price(clean);

        // The never-seen risk is unrated: its attritional ELF is the raw blend.
        assert!(
            (unrated.attritional_elf - attritional_elf(30.0, 25.0, 50.0, params.credibility_k))
                .abs()
                < 1e-9,
            "an unrated risk should price off the unmodified attritional ELF"
        );
        // A chronic record surcharges, a clean one credits, and both move the
        // technical premium in the same direction.
        assert!(surcharged.attritional_elf > unrated.attritional_elf);
        assert!(credited.attritional_elf < unrated.attritional_elf);
        assert!(surcharged.technical_premium > unrated.technical_premium);
        assert!(credited.technical_premium < unrated.technical_premium);

        // The cat ELF is untouched by every one of them.
        assert_eq!(surcharged.catastrophe_elf, unrated.catastrophe_elf);
        assert_eq!(credited.catastrophe_elf, unrated.catastrophe_elf);
    }

    #[test]
    fn the_layer_position_premium_gradient_emerges_up_a_tower() {
        // Layer-position premium gradient (P10), derived — never scheduled. Pricing
        // a vertical tower of equal-limit catastrophe layers over one exposure:
        //
        //   * rate-on-line (TP per unit limit) FALLS as attachment rises — the
        //     loss cost collapses because higher layers are reached only by rarer,
        //     larger events;
        //   * the cost-of-capital SHARE of the premium RISES as attachment rises —
        //     working/primary layers are loss-cost-dominated, while upper,
        //     cat-exposed layers are capital-dominated: almost all of their thin
        //     premium is the required return on the tail capital they consume.
        //
        // Both fall out of capital consumption and the model-anchored cat ELF, not
        // a hardcoded per-layer schedule.
        let model = cat_model();
        let book = NetBook { lines: vec![] };
        let exposure = 1_000.0;
        let limit = 100.0;
        // Pure catastrophe layers (no attritional component), to read the cat-driven
        // vertical gradient cleanly.
        let no_attritional = AttritionalExperience {
            own_burning_cost: 0.0,
            benchmark: 0.0,
            volume: 0.0,
        };
        let params = PricingParams {
            hurdle_rate: 0.15,
            credibility_k: 10.0,
            target_loss_ratio: 0.6,
            return_period: 200.0,
            tail_trials: 8_000,
        };

        let attachments = [0.0, 100.0, 200.0, 400.0];
        let priced: Vec<TechnicalPremium> = attachments
            .iter()
            .map(|&attachment| {
                let risk = LayerExposure {
                    layer: Layer { attachment, limit },
                    exposure,
                    territory: Territory(0),
                    reinstatement: ReinstatementTerms::none(),
                    loss_record: LossRecord::UNRATED,
                    asset: None,
                };
                // Common random numbers across layers: same seed isolates the
                // layer-position effect from Monte-Carlo noise.
                let mut rng = Rng::seeded(2024);
                technical_premium(&risk, &book, &model, &no_attritional, &params, &mut rng)
            })
            .collect();

        let rate_on_line: Vec<f64> = priced.iter().map(|p| p.technical_premium / limit).collect();
        let coc_share: Vec<f64> = priced
            .iter()
            .map(|p| p.cost_of_capital / p.technical_premium)
            .collect();

        // Rate-on-line strictly falls as attachment rises.
        for window in rate_on_line.windows(2) {
            assert!(
                window[1] < window[0],
                "rate-on-line did not fall with attachment: {rate_on_line:?}"
            );
        }
        // Cost-of-capital share strictly rises as attachment rises.
        for window in coc_share.windows(2) {
            assert!(
                window[1] > window[0],
                "cost-of-capital share did not rise with attachment: {coc_share:?}"
            );
        }

        // The working (primary) layer is loss-cost-dominated; the top layer is
        // capital-dominated — the two faces of the gradient.
        let working = priced.first().unwrap();
        let top = priced.last().unwrap();
        assert!(working.actuarial_technical_price > working.cost_of_capital);
        assert!(top.cost_of_capital > top.actuarial_technical_price);
    }

    #[test]
    fn the_reference_market_resolves_the_return_period_its_limits_bind_on() {
        // The reference market's exposure limits and its cost-of-capital
        // loading both bind on a 1-in-200. A Monte-Carlo estimate of that quantile
        // needs at least as many believed years as the return period, or the rank
        // it reads saturates on the sample maximum and the market is running on a
        // 1-in-n it has mislabelled (see the test above). This is a calibration
        // floor, not a taste: below it the reference market is not measuring what
        // its own documentation says it measures.
        let genome = demonstration_genome();
        assert!(
            genome.exposure.tail_trials as f64 >= genome.exposure.return_period,
            "the exposure policy reads a 1-in-{} on {} believed years",
            genome.exposure.return_period,
            genome.exposure.tail_trials
        );
        assert!(
            genome.pricing.tail_trials as f64 >= genome.pricing.return_period,
            "pricing reads a 1-in-{} on {} believed years",
            genome.pricing.return_period,
            genome.pricing.tail_trials
        );
    }

    #[test]
    fn a_tail_measure_read_on_fewer_trials_than_its_return_period_is_only_the_sample_maximum() {
        // The tail measure is an empirical order statistic: at return period
        // R over n believed years it reads rank `ceil(n·(1 − 1/R))`. That rank is
        // the LAST one — the sample maximum — for every n below R, so a measure
        // read on fewer trials than its own return period is not a 1-in-R at all.
        // It is the worst of n believed years, wherever that happens to fall, and
        // it is biased low against the quantile it claims to be.
        //
        // The countable trace: below R trials, a 1-in-200 read and a 1-in-10,000
        // read off the same draws are the SAME NUMBER. Above R they part company.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 16.0)],
        };

        let read_at = |return_period: f64, trials: usize| {
            let mut rng = Rng::seeded(11);
            portfolio_tail_loss(&book, &model, return_period, trials, &mut rng)
        };

        for starved in [48, 120, 199] {
            assert_eq!(
                read_at(200.0, starved),
                read_at(10_000.0, starved),
                "at {starved} trials the 1-in-200 is only the sample maximum, so it cannot be told from a 1-in-10,000"
            );
        }
        // At the return period itself the rank finally moves off the maximum, and
        // the two return periods separate.
        assert!(
            read_at(200.0, 2_000) < read_at(10_000.0, 2_000),
            "with the return period resolved, a 1-in-200 sits below a 1-in-10,000"
        );
    }

    #[test]
    fn a_tail_sample_holds_the_same_believed_years_the_inline_measure_draws() {
        // The tail sample is the substrate under every model-anchored Monte-Carlo
        // read: drawing the believed years once and reading a measure off them is
        // the same computation, draw for draw, as drawing them inline. That is
        // what makes reuse across a year's quotes a cost change and not a
        // modelling change.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let book = NetBook {
            lines: vec![
                NetLine::new(Territory(0), 9.0),
                NetLine::new(Territory(1), 5.0),
            ],
        };
        let mut inline_rng = Rng::seeded(31);
        let inline = portfolio_tail_loss(&book, &model, 200.0, 2_000, &mut inline_rng);

        let mut sample_rng = Rng::seeded(31);
        let sample = TailSample::draw(&model, &book.zones(), 2_000, &mut sample_rng);
        assert_eq!(sample.net_portfolio_tail_loss(&book, None, 200.0), inline);
        // And the stream is left in the same place, so nothing downstream of a
        // measure shifts because the draw moved behind a sample.
        assert_eq!(sample_rng.next_u64(), inline_rng.next_u64());
    }

    #[test]
    fn one_tail_sample_prices_a_whole_year_of_quotes_off_the_same_believed_futures() {
        // Common random numbers. The quantity that matters to the market is not a
        // quote's absolute tail estimate but the COMPARISON between the quotes
        // competing for the same band. Read off one sample, two candidate lines
        // are compared on the same simulated futures — so the bigger line consumes
        // the larger marginal capital every time, at any trial count. Read off
        // independent draws, that ordering is at the mercy of the noise.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 8.0)],
        };
        let risk = |limit: f64| LayerExposure {
            layer: Layer {
                attachment: 10.0,
                limit,
            },
            exposure: 100.0,
            territory: Territory(0),
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };

        let mut rng = Rng::seeded(5);
        let sample = TailSample::draw(&model, &[Territory(0)], 400, &mut rng);
        let small = sample.marginal_capital(&book, &risk(4.0), 1.0, 200.0);
        let large = sample.marginal_capital(&book, &risk(12.0), 1.0, 200.0);
        assert!(
            large > small,
            "on shared believed years the larger line consumes the larger marginal capital: {large} vs {small}"
        );
    }

    #[test]
    fn an_empty_net_book_has_zero_portfolio_tail_loss() {
        // Tracer: a syndicate's cat MODEL (its belief, distinct from the
        // substrate's true cat process) drives the portfolio tail measure over
        // its net book. With nothing on the book there is no exposure, so the
        // return-period net loss is zero regardless of the belief.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let book = NetBook { lines: vec![] };
        let mut rng = Rng::seeded(2024);
        let tail = portfolio_tail_loss(&book, &model, 200.0, 2_000, &mut rng);
        assert_eq!(tail, 0.0);
    }

    #[test]
    fn the_portfolio_tail_measure_diversifies_when_exposure_is_spread_across_zones() {
        // The portfolio tail measure accounts for zone correlation: the SAME
        // total net exposure concentrated in one zone (one shared occurrence)
        // produces a far heavier 1-in-200 net loss than the same exposure spread
        // across uncorrelated zones, whose independent cat processes diversify.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let total = 16.0;
        let return_period = 200.0;
        let trials = 8_000;

        let concentrated = NetBook {
            lines: vec![NetLine::new(Territory(0), total)],
        };
        let spread = NetBook {
            lines: (0..16)
                .map(|z| NetLine::new(Territory(z), total / 16.0))
                .collect(),
        };

        let mut rng = Rng::seeded(7);
        let tail_concentrated =
            portfolio_tail_loss(&concentrated, &model, return_period, trials, &mut rng);
        let mut rng = Rng::seeded(7);
        let tail_spread = portfolio_tail_loss(&spread, &model, return_period, trials, &mut rng);

        assert!(
            tail_concentrated > 0.0,
            "concentrated tail should be positive"
        );
        // Diversification is real and material: spreading the book sharply cuts
        // the return-period loss.
        assert!(
            tail_spread < 0.6 * tail_concentrated,
            "spread tail {tail_spread} not materially below concentrated {tail_concentrated}"
        );
        // The within-zone loss cannot exceed the zone aggregate per event; with a
        // single dominant event the concentrated 1-in-200 stays within total TIV.
        assert!(
            tail_concentrated <= total,
            "concentrated tail {tail_concentrated} exceeded total exposure"
        );
    }

    fn lenient_policy() -> ExposurePolicy {
        // A policy with effectively non-binding cat aggregate, to isolate the
        // per-risk line limit.
        ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0, // with lines this small against capital, the requirement never binds here
            line_fraction: 0.1,
            tail_trials: 2_000,
        }
    }

    #[test]
    fn a_net_line_above_the_per_risk_line_limit_is_declined() {
        // The per-risk line limit is recomputed from CURRENT capital at quote
        // time: net line ≤ line_fraction × capital. A line above it declines; a
        // line at or below it is accepted (cat aggregate left non-binding here).
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let policy = lenient_policy();
        let syndicate = Syndicate::with_capital(1_000.0); // line cap = 0.1 × 1000 = 100
        let book = NetBook { lines: vec![] };
        let mut rng = Rng::seeded(1);

        let too_big = NetLine::new(Territory(0), 150.0);
        assert_eq!(
            policy.assess(&syndicate, &book, &model, too_big, &mut rng),
            UnderwritingDecision::Decline(DeclineReason::PerRiskLine)
        );

        let within = NetLine::new(Territory(0), 80.0);
        assert_eq!(
            policy.assess(&syndicate, &book, &model, within, &mut rng),
            UnderwritingDecision::Accept
        );
    }

    /// A cat model that never strikes: a book read under it carries no
    /// catastrophe loss, so whatever its tail shows is attritional.
    fn no_cat() -> CatModel {
        CatModel {
            annual_frequency: 0.0,
            min_damage_fraction: 0.01,
            tail_alpha: 2.0,
        }
    }

    /// The reference market's attritional peril, the shape the believed
    /// attritional draws follow.
    const PREMIUM_RISK_PERIL: AttritionalPeril = AttritionalPeril {
        occurrence_probability: 0.25,
        mean_damage_fraction: 0.06,
    };

    /// A full share of the primary band `[0, si/2]` over asset `asset`, at the
    /// market's own view of it, with no premium.
    fn primary_line(asset: usize, sum_insured: f64) -> NetLine {
        NetLine::new(Territory(0), sum_insured / 2.0).with_attritional(AttritionalLine {
            asset,
            sum_insured,
            layer: Layer {
                attachment: 0.0,
                limit: sum_insured / 2.0,
            },
            share: 1.0,
            scale: 1.0,
        })
    }

    #[test]
    fn a_large_single_loss_counts_in_the_requirement_on_a_book_with_no_cat_exposure() {
        // Premium risk carries attritional losses with the cat tail: a large
        // single loss is an attritional strike on one big asset. On a book no
        // catastrophe can reach, the requirement is still there, and it grows
        // with the largest line on the book.
        let mut rng = Rng::seeded(11);
        let sample = TailSample::draw_with_attritional(
            &no_cat(),
            &[Territory(0)],
            &PREMIUM_RISK_PERIL,
            4,
            2_000,
            &mut rng,
        );
        let policy = lenient_policy();
        let small: Vec<NetLine> = (0..4).map(|a| primary_line(a, 100.0)).collect();
        let mut large = small.clone();
        large[3] = primary_line(3, 400.0);
        let requirement = |lines: Vec<NetLine>| {
            policy.capital_requirement_from(&NetBook { lines }, &sample, None)
        };
        let on_small = requirement(small);
        let on_large = requirement(large);
        assert!(
            on_small > 0.0,
            "no cat, and still a requirement: {on_small}"
        );
        assert!(
            on_large > on_small,
            "a larger single line needs more: {on_large} against {on_small}"
        );
    }

    #[test]
    fn what_the_book_needs_is_the_larger_of_its_requirement_and_its_largest_line_over_its_line_fraction()
     {
        // Both writing limits must let the syndicate renew what it carries: the
        // cat aggregate needs the requirement, the per-risk line limit needs the
        // largest net line over the line fraction.
        let mut rng = Rng::seeded(11);
        let sample = TailSample::draw_with_attritional(
            &no_cat(),
            &[Territory(0)],
            &PREMIUM_RISK_PERIL,
            4,
            2_000,
            &mut rng,
        );
        let lines: Vec<NetLine> = (0..4)
            .map(|a| primary_line(a, 100.0 * (a + 1) as f64))
            .collect();
        let book = NetBook { lines };
        let largest_line = 200.0; // half of the largest asset's 400

        // A tight line fraction: the per-risk limit needs more than the requirement.
        let tight = lenient_policy();
        let requirement = tight.capital_requirement_from(&book, &sample, None);
        assert!(largest_line / tight.line_fraction > requirement);
        let needs = tight.what_the_book_needs_from(&book, &sample, None);
        assert!((needs - largest_line / tight.line_fraction).abs() < 1e-9);

        // A generous one: the requirement binds and the line term never does.
        let generous = ExposurePolicy {
            line_fraction: 100.0,
            ..tight
        };
        let requirement = generous.capital_requirement_from(&book, &sample, None);
        assert!(requirement > largest_line / generous.line_fraction);
        let needs = generous.what_the_book_needs_from(&book, &sample, None);
        assert!((needs - requirement).abs() < 1e-9);
    }

    #[test]
    fn premium_pays_claims_before_capital_so_it_is_netted_off_the_requirement() {
        // The requirement is the tail of loss BEYOND premium: the same book with
        // a risk's premium on it, and its losses unchanged, needs less.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let mut rng = Rng::seeded(5);
        let sample = TailSample::draw_with_attritional(
            &model,
            &[Territory(0)],
            &PREMIUM_RISK_PERIL,
            3,
            2_000,
            &mut rng,
        );
        let policy = lenient_policy();
        let unpaid: Vec<NetLine> = (0..3).map(|a| primary_line(a, 100.0)).collect();
        let mut paid = unpaid.clone();
        paid[1] = paid[1].with_premium(4.0);
        let requirement = |lines: Vec<NetLine>| {
            policy.capital_requirement_from(&NetBook { lines }, &sample, None)
        };
        let without = requirement(unpaid);
        let with = requirement(paid);
        assert!(
            with < without,
            "premium netted off: {with} against {without}"
        );
        assert!(
            (without - with - LLOYDS_UPLIFT * policy.buffer * 4.0).abs() < 1e-9,
            "by exactly the premium, while the tail sits above it"
        );
    }

    #[test]
    fn the_one_in_two_hundred_is_of_each_years_combined_loss_not_a_sum_of_tails() {
        // Ten believed years read at a 1-in-10, so the read is the second worst.
        // The two worst catastrophe years (0 and 1) and the two worst
        // attritional years (2 and 3) differ: read jointly the book's worst
        // years are each bad in one peril only, so the requirement on the whole
        // book sits below the cat part's plus the attritional part's.
        let peril = AttritionalPeril {
            occurrence_probability: 0.5,
            mean_damage_fraction: 0.25,
        };
        let cat_years: Vec<Vec<Vec<f64>>> = (0..10)
            .map(|t| vec![if t < 2 { vec![0.5] } else { vec![] }])
            .collect();
        // Struck (occurrence 0) at full severity in years 2 and 3, missed
        // (occurrence 1) in every other year.
        let attritional_years: Vec<Vec<(f64, f64)>> = (0..10)
            .map(|t| {
                vec![if t == 2 || t == 3 {
                    (0.0, 1.0)
                } else {
                    (1.0, 0.0)
                }]
            })
            .collect();
        let sample = TailSample::from_years(&[Territory(0)], cat_years, &peril, attritional_years);
        let policy = ExposurePolicy {
            return_period: 10.0,
            ..lenient_policy()
        };
        let cat = NetLine::new(Territory(0), 100.0);
        let attritional = NetLine::new(Territory(0), 0.0).with_attritional(AttritionalLine {
            asset: 0,
            sum_insured: 100.0,
            layer: Layer::full_value(100.0),
            share: 1.0,
            scale: 1.0,
        });
        let requirement = |lines: Vec<NetLine>| {
            policy.capital_requirement_from(&NetBook { lines }, &sample, None)
        };
        let cat_part = requirement(vec![cat]);
        let attritional_part = requirement(vec![attritional]);
        let whole = requirement(vec![cat, attritional]);
        let uplift = LLOYDS_UPLIFT * policy.buffer;
        assert!((cat_part - uplift * 50.0).abs() < 1e-9, "{cat_part}");
        assert!(
            (attritional_part - uplift * 50.0).abs() < 1e-9,
            "{attritional_part}"
        );
        assert!(
            whole < cat_part + attritional_part,
            "{whole} against {cat_part} + {attritional_part}"
        );
        assert!((whole - uplift * 50.0).abs() < 1e-9, "{whole}");
    }

    #[test]
    fn the_attritional_draws_are_the_assets_not_the_books() {
        // The believed attritional years are drawn once per syndicate-year with
        // no book in view, so a line reads its own asset's draws whatever else
        // the book holds: in every believed year, two books' losses together are
        // the loss of the book holding both.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let mut rng = Rng::seeded(9);
        let sample = TailSample::draw_with_attritional(
            &model,
            &[Territory(0), Territory(1)],
            &PREMIUM_RISK_PERIL,
            4,
            500,
            &mut rng,
        );
        let a = NetBook {
            lines: vec![primary_line(0, 100.0), primary_line(2, 150.0)],
        };
        let mut b_line = primary_line(3, 80.0);
        b_line.territory = Territory(1);
        let b = NetBook {
            lines: vec![b_line, primary_line(2, 60.0)],
        };
        let both = NetBook {
            lines: a.lines.iter().chain(&b.lines).copied().collect(),
        };
        let mut struck = 0;
        for t in 0..sample.trials() {
            let (on_a, on_b) = (sample.believed_loss(&a, t), sample.believed_loss(&b, t));
            assert!((sample.believed_loss(&both, t) - (on_a + on_b)).abs() < 1e-9);
            if on_a > 0.0 {
                struck += 1;
            }
        }
        assert!(
            struck > 0,
            "the draws strike the book in some believed years"
        );
    }

    #[test]
    fn the_marginal_capital_a_band_consumes_carries_its_attritional_tail() {
        // The cost-of-capital loading reads the same premium-risk measure the
        // requirement does: a primary band no catastrophe can reach still
        // consumes capital for the large single loss it can take, and more the
        // worse the syndicate believes the risk.
        let mut rng = Rng::seeded(21);
        let sample = TailSample::draw_with_attritional(
            &no_cat(),
            &[Territory(0)],
            &PREMIUM_RISK_PERIL,
            2,
            2_000,
            &mut rng,
        );
        let band = LayerExposure {
            layer: Layer {
                attachment: 0.0,
                limit: 50.0,
            },
            exposure: 100.0,
            territory: Territory(0),
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: Some(1),
        };
        let empty = NetBook { lines: vec![] };
        let at_market = sample.marginal_capital(&empty, &band, 1.0, 200.0);
        let surcharged = sample.marginal_capital(&empty, &band, 2.0, 200.0);
        assert!(at_market > 0.0, "{at_market}");
        assert!(surcharged > at_market, "{surcharged} against {at_market}");
        let unknown = LayerExposure {
            asset: None,
            ..band
        };
        assert_eq!(sample.marginal_capital(&empty, &unknown, 1.0, 200.0), 0.0);
    }

    #[test]
    fn a_syndicate_writes_only_while_capital_covers_its_capital_requirement() {
        // The writing limit is Lloyd's rule times the syndicate's own buffer: a
        // risk is accepted only if capital still covers 1.35 × buffer × the
        // post-addition 1-in-200 net loss. A buffer of 1 writes exactly to
        // Lloyd's 1.35; a larger buffer declines what the rule alone would allow.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let book = NetBook { lines: vec![] };
        let candidate = NetLine::new(Territory(0), 50.0);
        let mut rng = Rng::seeded(3);
        let sample = TailSample::draw(&model, &[Territory(0)], 2_000, &mut rng);
        let tail = sample.net_portfolio_tail_loss_with(&book, candidate, None, 200.0);
        assert!(tail > 0.0, "the candidate carries a tail");
        let policy = |buffer: f64| ExposurePolicy {
            return_period: 200.0,
            buffer,
            line_fraction: 100.0, // the per-risk line never binds here
            tail_trials: 2_000,
        };
        let decide = |buffer: f64, capital: f64| {
            policy(buffer).assess_from(
                &Syndicate::with_capital(capital),
                &book,
                &sample,
                None,
                candidate,
            )
        };
        assert_eq!(LLOYDS_UPLIFT, 1.35);
        // A buffer of 1: exactly Lloyd's 1.35.
        assert_eq!(
            decide(1.0, 1.35 * tail * 1.001),
            UnderwritingDecision::Accept
        );
        assert_eq!(
            decide(1.0, 1.35 * tail * 0.999),
            UnderwritingDecision::Decline(DeclineReason::CatAggregate)
        );
        // A buffer of 1.5 takes the requirement to 1.35 × 1.5 × the tail.
        assert_eq!(
            decide(1.5, 1.35 * tail * 1.2),
            UnderwritingDecision::Decline(DeclineReason::CatAggregate),
            "the buffer declines a risk the rule alone would allow"
        );
        assert_eq!(
            decide(1.5, 1.35 * 1.5 * tail * 1.001),
            UnderwritingDecision::Accept
        );
        // The requirement itself is the figure the limit reads.
        assert!((policy(1.5).capital_requirement(tail) - 1.35 * 1.5 * tail).abs() < 1e-9);
    }

    #[test]
    fn an_insolvent_syndicate_declines_every_risk() {
        // An insolvent syndicate is in runoff: it writes no new business, so any
        // candidate declines with Insolvent — even a trivially small line that
        // would clear both limits for a solvent syndicate.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let policy = lenient_policy();
        let syndicate = Syndicate::with_capital(0.0); // in runoff
        let book = NetBook { lines: vec![] };
        let mut rng = Rng::seeded(1);

        let tiny = NetLine::new(Territory(0), 0.001);
        assert_eq!(
            policy.assess(&syndicate, &book, &model, tiny, &mut rng),
            UnderwritingDecision::Decline(DeclineReason::Insolvent)
        );
    }

    #[test]
    fn writing_into_one_zone_trips_the_cat_aggregate_while_a_spread_book_does_not() {
        // Geographic accumulation pressure (P8) emerges from the cat-aggregate
        // limit, not a hardcoded goal. Repeatedly writing comparable lines into
        // ONE zone accumulates one shared occurrence, driving the return-period
        // net loss up until further risks there are declined; spreading the same
        // lines across many uncorrelated zones diversifies, so the same total
        // exposure stays under the limit and keeps clearing.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0 / (LLOYDS_UPLIFT * 0.5),
            line_fraction: 0.5, // generous per-risk cap, so the cat aggregate binds first
            tail_trials: 4_000,
        };
        let syndicate = Syndicate::with_capital(100.0); // cat budget = 0.5 × 100 = 50
        let line_size = 1.0;
        let max_lines = 300;

        // --- Concentrated: everything into Territory(0) ---
        let mut book = NetBook { lines: vec![] };
        let mut declined_at: Option<usize> = None;
        for i in 0..max_lines {
            let mut rng = Rng::seeded(100 + i as u64);
            let candidate = NetLine::new(Territory(0), line_size);
            match policy.assess(&syndicate, &book, &model, candidate, &mut rng) {
                UnderwritingDecision::Accept => book.lines.push(candidate),
                UnderwritingDecision::Decline(DeclineReason::CatAggregate) => {
                    declined_at = Some(i);
                    break;
                }
                other => panic!("unexpected decline while concentrating: {other:?}"),
            }
        }
        let concentrated_written = book.lines.len();
        assert!(
            declined_at.is_some(),
            "concentrating in one zone never tripped the cat aggregate in {max_lines} lines"
        );

        // --- Spread: the SAME number of lines round-robined across 20 zones ---
        let zones = 20u32;
        let mut spread = NetBook { lines: vec![] };
        for i in 0..concentrated_written {
            let mut rng = Rng::seeded(100 + i as u64);
            let candidate = NetLine::new(Territory(i as u32 % zones), line_size);
            let decision = policy.assess(&syndicate, &spread, &model, candidate, &mut rng);
            assert_eq!(
                decision,
                UnderwritingDecision::Accept,
                "spread book declined at line {i} (total exposure {}) — diversification should keep it under the limit",
                spread.lines.len() as f64 * line_size
            );
            spread.lines.push(candidate);
        }
        // The spread book carries the full comparable total exposure with no
        // cat-aggregate breach.
        assert_eq!(spread.lines.len(), concentrated_written);
    }

    #[test]
    fn the_tail_measure_reads_the_syndicates_cat_model_belief_not_the_true_process() {
        // Truth/belief separation: the portfolio tail measure is computed from a
        // CatModel (the syndicate's belief), never from the substrate's true
        // CatastrophePeril. The substrate's true process below is constructed to
        // be wildly more severe than either belief, yet there is NO API to feed
        // it to the measure — the type system forbids it (portfolio_tail_loss
        // takes &CatModel). The measure therefore tracks belief alone: an
        // optimistic belief yields a lower tail than a pessimistic one over the
        // same book.
        let _true_process = CatastrophePeril {
            annual_frequency: 50.0, // catastrophically worse than any belief
            min_damage_fraction: 0.5,
            tail_alpha: 1.1,
        };

        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 10.0)],
        };
        let optimistic = CatModel {
            annual_frequency: 0.3,
            min_damage_fraction: 0.02,
            tail_alpha: 1.6,
        };
        let pessimistic = CatModel {
            annual_frequency: 1.2,
            min_damage_fraction: 0.05,
            tail_alpha: 1.2,
        };

        let mut rng = Rng::seeded(2024);
        let tail_optimistic = portfolio_tail_loss(&book, &optimistic, 200.0, 8_000, &mut rng);
        let mut rng = Rng::seeded(2024);
        let tail_pessimistic = portfolio_tail_loss(&book, &pessimistic, 200.0, 8_000, &mut rng);

        // The belief drives the measure: a heavier-tailed, more frequent belief
        // estimates a larger return-period loss than an optimistic one.
        assert!(
            tail_pessimistic > tail_optimistic,
            "pessimistic belief {tail_pessimistic} should exceed optimistic {tail_optimistic}"
        );
        // Both are finite, bounded by the zone exposure per dominant event, and
        // entirely independent of the (far worse) true process, which could not
        // even be passed in.
        assert!(tail_optimistic > 0.0);
    }

    #[test]
    fn ground_up_loss_is_damage_fraction_times_sum_insured() {
        assert_eq!(ground_up_loss(0.25, 1_000.0), 250.0);
    }

    #[test]
    fn ground_up_loss_never_exceeds_sum_insured() {
        // Even a damage fraction beyond 1.0 cannot inflict more than the
        // asset's full replacement value.
        assert_eq!(ground_up_loss(1.5, 1_000.0), 1_000.0);
        assert_eq!(s1_ground_up(1_000.0, ground_up_loss(1.5, 1_000.0)), None);
    }

    #[test]
    fn an_assets_loss_proneness_scales_its_attritional_burning_cost() {
        // Loss-proneness is the asset's OWN hazard, dispersion around the market
        // attritional peril: a proneness of 1.0 is exactly the market peril, and a
        // more loss-prone asset burns proportionately more over many years.
        let peril = AttritionalPeril {
            occurrence_probability: 0.2,
            mean_damage_fraction: 0.1,
        };
        let burning_cost = |proneness: f64| {
            let asset = Asset {
                sum_insured: 1_000.0,
                territory: Territory(0),
                loss_proneness: proneness,
            };
            let mut rng = Rng::seeded(7);
            let years = 20_000;
            (0..years)
                .map(|_| peril.strike(&asset, &mut rng))
                .sum::<f64>()
                / years as f64
        };
        // The market mean: p x mean damage fraction x SI = 0.2 x 0.1 x 1000 = 20.
        let average = burning_cost(1.0);
        assert!(
            (average - 20.0).abs() < 1.0,
            "average asset burning cost {average} off the market peril"
        );
        // A doubly loss-prone asset burns about twice as much; a half-prone one, half.
        let prone = burning_cost(2.0);
        let benign = burning_cost(0.5);
        assert!(
            (prone / average - 2.0).abs() < 0.1,
            "prone/average {}",
            prone / average
        );
        assert!(
            (benign / average - 0.5).abs() < 0.1,
            "benign/average {}",
            benign / average
        );
    }

    #[test]
    fn full_value_layer_settles_the_entire_ground_up_loss() {
        let layer = Layer::full_value(1_000.0);
        assert_eq!(layer.insured_loss(250.0), 250.0);
    }

    #[test]
    fn layer_never_pays_above_its_limit() {
        let layer = Layer {
            attachment: 0.0,
            limit: 600.0,
        };
        assert_eq!(layer.insured_loss(1_000.0), 600.0);
        assert_eq!(s3_layer(layer, layer.insured_loss(1_000.0)), None);
    }

    #[test]
    fn no_claim_arises_below_attachment() {
        let layer = Layer {
            attachment: 300.0,
            limit: 700.0,
        };
        assert_eq!(layer.insured_loss(200.0), 0.0);
        // A loss above attachment pays only the excess over attachment.
        assert_eq!(layer.insured_loss(500.0), 200.0);
        for gul in [200.0, 300.0, 500.0] {
            assert_eq!(s2_attachment(layer, gul, layer.insured_loss(gul)), None);
        }
    }

    #[test]
    fn settling_a_claim_debits_capital_by_the_settled_amount() {
        let mut syndicate = Syndicate::with_capital(1_000.0);
        let settlement = syndicate.settle(250.0);
        // The settled amount equals the insured loss; capital is debited by it.
        assert_eq!(settlement.settled, 250.0);
        assert_eq!(settlement.shortfall, 0.0);
        assert_eq!(syndicate.capital(), 750.0);
    }

    #[test]
    fn a_full_value_loss_flows_to_a_panel_of_one_and_debits_capital() {
        // End-to-end attritional settlement cascade for a panel of one:
        // occurrence → GUL → full-value layer → settled amount → capital debit.
        let sum_insured = 1_000.0;
        let mut syndicate = Syndicate::with_capital(5_000.0);
        let layer = Layer::full_value(sum_insured);

        let gul = ground_up_loss(0.4, sum_insured);
        let insured_loss = layer.insured_loss(gul);
        let settlement = syndicate.settle(insured_loss);

        assert_eq!(gul, 400.0);
        assert_eq!(insured_loss, gul); // full-value layer: settled == insured loss == GUL
        assert_eq!(settlement.settled, insured_loss);
        assert_eq!(syndicate.capital(), 4_600.0);
    }

    #[test]
    fn coefficient_of_variation_of_a_constant_sample_is_zero() {
        assert_eq!(coefficient_of_variation(&[5.0, 5.0, 5.0]), 0.0);
    }

    #[test]
    fn aggregate_attritional_cv_falls_as_one_over_sqrt_n() {
        // The central risk-pooling diagnostic invariant: as the pool grows, the
        // CV of the insurer's aggregate attritional loss falls as ~1/√N — so
        // quadrupling N roughly halves the CV. We assert the *trend* with a
        // tolerance, not exact values. Pool sizes quadruple each step (50 to
        // 3,200), so the CV should roughly halve each step and fall ~8-fold
        // (√64) end to end. The line is shared with S7's slow re-read.
        let cvs = s7_identical_pool_cvs(&mut Rng::seeded(2024));
        assert_line(&s7_line(S7_IDENTICAL, &cvs, S7_IDENTICAL_COMPRESSION));
    }

    #[test]
    fn aggregate_attritional_cv_falls_as_one_over_sqrt_n_on_a_heterogeneous_pool() {
        // The same risk-pooling invariant, read on the harder instrument: a pool
        // of assets that differ in size AND in their own loss-proneness. Pooling
        // is a property of independence, not of uniformity, so dispersion must not
        // stop the aggregate CV falling as ~1/√N — it only slows the fall a little,
        // because a pool of unequal exposures pools slightly less efficiently than
        // a pool of equal ones. 16x the pool (50 → 800) cuts the CV ~4-fold
        // (√16). The line is shared with S7's slow re-read.
        let (cvs, heterogeneous) = s7_heterogeneous_pool_cvs(77, &mut Rng::seeded(2024));
        assert_line(&heterogeneous);
        assert_line(&s7_line(
            S7_HETEROGENEOUS,
            &cvs,
            S7_HETEROGENEOUS_COMPRESSION,
        ));
    }

    fn uniform_pool(n: usize, sum_insured: f64) -> Vec<Asset> {
        (0..n)
            .map(|_| Asset::new(sum_insured, Territory(0)))
            .collect()
    }

    #[test]
    fn capital_persists_across_years_with_no_re_endowment() {
        let peril = AttritionalPeril {
            occurrence_probability: 0.2,
            mean_damage_fraction: 0.1,
        };
        let assets = uniform_pool(200, 1_000.0);
        let initial = 1_000_000.0;
        let mut syndicate = Syndicate::with_capital(initial);

        let mut rng = Rng::seeded(99);
        let trajectory = run_attritional_horizon(&mut syndicate, &assets, &peril, 5, &mut rng);

        assert_eq!(trajectory.len(), 5);
        // Capital is drawn down each year (losses occur) and never re-endowed,
        // so the balance is monotonically non-increasing and ends below where
        // it started.
        for window in trajectory.windows(2) {
            assert!(
                window[1] <= window[0],
                "capital rose between years: {window:?}"
            );
        }
        assert!(*trajectory.last().unwrap() < initial);

        // No re-endowment: ending capital equals initial minus the total settled.
        let total_settled = initial - syndicate.capital();
        assert!(total_settled > 0.0);
        assert!((syndicate.capital() - trajectory[4]).abs() < 1e-9);
    }

    #[test]
    fn attritional_occurrences_are_drawn_independently_per_asset() {
        // Independence shows up as a *spread* of per-asset outcomes within one
        // period: some assets are struck, some are not. (A catastrophe, by
        // contrast, is a single shared occurrence striking all or none.)
        let peril = AttritionalPeril {
            occurrence_probability: 0.3,
            mean_damage_fraction: 0.1,
        };
        let territory = Territory(0);
        let assets: Vec<Asset> = (0..1_000).map(|_| Asset::new(1_000.0, territory)).collect();

        let mut rng = Rng::seeded(123);
        let losses: Vec<f64> = assets.iter().map(|a| peril.strike(a, &mut rng)).collect();

        let struck = losses.iter().filter(|&&l| l > 0.0).count();
        let unstruck = losses.len() - struck;
        assert!(struck > 0, "expected some assets to be struck");
        assert!(unstruck > 0, "expected some assets to be spared");
        // Roughly the occurrence probability, not 0% or 100% (which a shared
        // occurrence would produce).
        let hit_rate = struck as f64 / losses.len() as f64;
        assert!(
            (0.25..0.35).contains(&hit_rate),
            "hit rate {hit_rate} not near 0.3"
        );
    }

    #[test]
    fn a_catastrophe_event_is_a_single_shared_occurrence_across_the_territory() {
        // The defining contrast with attritional: one cat event applies the SAME
        // damage fraction to every exposed asset in the struck territory at once.
        // A panel of assets with heterogeneous sums insured each lose that one
        // fraction of their own value — perfectly correlated, not independent.
        let event = CatastropheEvent {
            time: 0.5,
            damage_fraction: 0.3,
        };
        let assets = [
            Asset::new(1_000.0, Territory(0)),
            Asset::new(4_000.0, Territory(0)),
        ];
        // Each asset loses 0.3 of its own sum insured: 300 + 1200 = 1500.
        let loss = territory_catastrophe_loss(&assets, &[event]);
        assert_eq!(loss, 0.3 * (1_000.0 + 4_000.0));
    }

    #[test]
    fn catastrophe_loss_never_exceeds_total_sum_insured() {
        // The physical cap survives the shared occurrence: even a degenerate
        // damage fraction beyond 1.0 cannot inflict more than each asset's full
        // replacement value (GUL ≤ sum insured, per asset).
        let event = CatastropheEvent {
            time: 0.1,
            damage_fraction: 1.5,
        };
        let assets = [
            Asset::new(1_000.0, Territory(0)),
            Asset::new(2_000.0, Territory(0)),
        ];
        let loss = territory_catastrophe_loss(&assets, &[event]);
        assert_eq!(loss, 3_000.0);
        assert_eq!(s1_catastrophe(3_000.0, 1, loss), None);
    }

    #[test]
    fn catastrophe_severity_is_heavy_tailed_and_bounded_to_the_unit_interval() {
        // A Pareto-style severity: a heavy *body* (most events mild, occasional
        // extreme) with *bounded support* — the damage fraction is clamped into
        // [0, 1], the first of the two stacked domain caps. Heavy-tailed shows up
        // as a mean well below the midpoint yet a tail that reaches the cap.
        let peril = CatastrophePeril {
            annual_frequency: 0.5,
            tail_alpha: 1.4,
            min_damage_fraction: 0.02,
        };
        let mut rng = Rng::seeded(2024);
        let draws: Vec<f64> = (0..50_000)
            .map(|_| peril.draw_damage_fraction(&mut rng))
            .collect();

        // Bounded support: every draw lies in [0, 1].
        for d in &draws {
            assert!(
                (0.0..=1.0).contains(d),
                "damage fraction {d} outside [0, 1]"
            );
        }

        // Heavy-tailed body: the bulk of events are mild (median well below the
        // mean), yet the tail occasionally reaches the [0,1] cap.
        let mean = draws.iter().sum::<f64>() / draws.len() as f64;
        let small = draws.iter().filter(|&&d| d < 0.1).count() as f64 / draws.len() as f64;
        let capped = draws.iter().filter(|&&d| d >= 1.0).count();
        assert!(mean < 0.25, "mean {mean} too high for a heavy-tailed body");
        assert!(
            small > 0.5,
            "expected most events mild; only {small} below 0.1"
        );
        assert!(
            capped > 0,
            "expected a tail reaching the [0,1] cap; none did"
        );
    }

    #[test]
    fn catastrophe_events_fall_on_a_within_year_time_axis_with_multiple_per_year_possible() {
        // Events arrive on a within-year axis (times in [0, 1), chronological),
        // and the Poisson count means a year can carry zero, one, or several
        // events — the precondition for clustered-event within-year hardening.
        let peril = CatastrophePeril {
            annual_frequency: 1.5,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let mut rng = Rng::seeded(7);

        let mut counts = Vec::new();
        for _ in 0..5_000 {
            let events = peril.annual_events(&mut rng);
            // Times lie within the year and are in chronological order.
            for window in events.windows(2) {
                assert!(window[0].time <= window[1].time, "events not chronological");
            }
            for e in &events {
                assert!(
                    (0.0..1.0).contains(&e.time),
                    "time {} outside [0, 1)",
                    e.time
                );
                assert!((0.0..=1.0).contains(&e.damage_fraction));
            }
            counts.push(events.len());
        }

        // Some years are quiet, some carry multiple events.
        let quiet = counts.iter().filter(|&&c| c == 0).count();
        let multi = counts.iter().filter(|&&c| c >= 2).count();
        assert!(quiet > 0, "expected some catastrophe-free years");
        assert!(multi > 0, "expected some years with multiple events");

        // The mean event count tracks the configured annual frequency.
        let mean = counts.iter().sum::<usize>() as f64 / counts.len() as f64;
        assert!(
            (1.35..1.65).contains(&mean),
            "mean event count {mean} off 1.5"
        );
    }

    #[test]
    fn catastrophe_cv_is_flat_in_pool_size_but_falls_when_spread_across_territories() {
        // The catastrophe half of the risk-pooling diagnostic invariant, the
        // structural mirror of the attritional 1/√N law:
        //
        //   * Within ONE territory the cat draw is shared, so growing the pool
        //     scales the loss but cannot diversify the event severity — the
        //     catastrophe-component CV is ~flat in pool size.
        //   * Spreading the SAME total exposure across more *uncorrelated*
        //     territories does diversify (independent cat processes), so the CV
        //     falls ~1/√T. This is the only thing that reduces cat variance.
        //
        // Flatness is exact (the pool size cancels in the CV), so modest pools
        // (50 to 800) demonstrate it; the spread holds total assets at 1,024
        // across 1, 4, 16 and 64 territories. The line is shared with S8's slow
        // re-read.
        let (by_pool, by_spread) = s8_cvs(&mut Rng::seeded(2024));
        assert_line(&s8_line(&by_pool, &by_spread));
    }

    #[test]
    fn catastrophe_losses_settle_against_capital_within_the_zero_floor() {
        // A correlated cat loss flows through the same settlement cascade as any
        // other loss: it debits capital, never takes a syndicate below zero, and
        // any uncovered remainder is recorded as a shortfall. The shared
        // occurrence is exactly what makes a cat able to exhaust capital where a
        // diversified attritional book would not.
        let peril = CatastrophePeril {
            annual_frequency: 5.0, // forced busy so a loss is essentially certain
            min_damage_fraction: 0.2,
            tail_alpha: 1.4,
        };
        let assets: Vec<Asset> = (0..500)
            .map(|_| Asset::new(1_000.0, Territory(0)))
            .collect();

        let mut rng = Rng::seeded(2024);
        let events = peril.annual_events(&mut rng);
        let loss = territory_catastrophe_loss(&assets, &events);
        assert!(loss > 0.0, "expected a catastrophe loss in a busy year");

        // Undercapitalised relative to the loss: settlement floors at zero.
        let mut syndicate = Syndicate::with_capital(loss / 2.0);
        let settlement = syndicate.settle(loss);
        assert_eq!(
            s6_settle(loss / 2.0, loss, settlement, syndicate.capital()),
            None
        );

        assert_eq!(settlement.settled, loss / 2.0);
        assert!((settlement.shortfall - loss / 2.0).abs() < 1e-9);
        assert_eq!(syndicate.capital(), 0.0);
        assert!(!syndicate.is_solvent());

        // The cat loss respects the physical cap: it cannot exceed total TIV.
        let total_tiv: f64 = assets.iter().map(|a| a.sum_insured).sum();
        assert!(loss <= total_tiv * events.len() as f64);
    }

    #[test]
    fn rng_is_reproducible_from_a_seed() {
        let mut a = Rng::seeded(42);
        let mut b = Rng::seeded(42);
        let seq_a: Vec<f64> = (0..5).map(|_| a.uniform()).collect();
        let seq_b: Vec<f64> = (0..5).map(|_| b.uniform()).collect();
        assert_eq!(seq_a, seq_b);
    }

    #[test]
    fn rng_uniform_draws_lie_in_the_unit_interval() {
        let mut rng = Rng::seeded(7);
        for _ in 0..10_000 {
            let u = rng.uniform();
            assert!((0.0..1.0).contains(&u), "draw {u} outside [0, 1)");
        }
    }

    #[test]
    fn capital_payments_never_take_a_syndicate_below_zero() {
        let mut syndicate = Syndicate::with_capital(100.0);
        let settlement = syndicate.settle(250.0);
        assert_eq!(
            s6_settle(100.0, 250.0, settlement, syndicate.capital()),
            None
        );
        assert_eq!(settlement.settled, 100.0);
        assert_eq!(settlement.shortfall, 150.0);
        assert_eq!(syndicate.capital(), 0.0);
        assert!(!syndicate.is_solvent());
    }

    #[test]
    fn the_full_cascade_settles_a_multi_layer_tower_on_multi_member_panels() {
        // End-to-end settlement invariant: a GUL flows up a placed tower whose
        // layers sit on multi-member panels; each penetrated, in-force layer's
        // settled amounts sum to its insured loss, and the tower's total payout
        // never exceeds the GUL.
        let tower = vec![
            PlacedLayer {
                layer: Layer {
                    attachment: 0.0,
                    limit: 100.0,
                },
                panel: Panel::subscribe(&[SyndicateId(0), SyndicateId(1)], 1.0),
                inception: 0.0,
                expiry: 1.0,
            },
            PlacedLayer {
                layer: Layer {
                    attachment: 100.0,
                    limit: 300.0,
                },
                panel: Panel::subscribe(&[SyndicateId(1), SyndicateId(2), SyndicateId(0)], 1.0),
                inception: 0.0,
                expiry: 1.0,
            },
        ];
        let gul = 250.0; // fills layer 0 (100), penetrates layer 1 by 150
        let mut syndicates = vec![
            Syndicate::with_capital(1_000.0),
            Syndicate::with_capital(1_000.0),
            Syndicate::with_capital(1_000.0),
        ];

        let settlements = settle_placed_tower(&tower, gul, 0.5, &mut syndicates);

        // Per-layer panel sizes: 2 + 3 entries all in force.
        assert_eq!(settlements.len(), 5);
        // Each layer's panel accounts for its insured loss.
        let mut at = 0;
        for placed in &tower {
            let n = placed.panel.entries.len();
            assert_eq!(
                s4_panel(
                    placed.layer.insured_loss(gul),
                    placed.panel.placed_portion(),
                    &settlements[at..at + n]
                ),
                None
            );
            at += n;
        }
        // Settled amounts across the whole tower sum to the tower's aggregate
        // insured loss (fully placed, all solvent), which is min(GUL, top) = 250.
        let total_settled: f64 = settlements.iter().map(|s| s.settled).sum();
        let aggregate =
            Tower::new(tower.iter().map(|p| p.layer).collect()).aggregate_insured_loss(gul);
        assert!((total_settled - aggregate).abs() < 1e-9);
        assert!((total_settled - 250.0).abs() < 1e-9);
        // The tower never pays more than the ground-up loss.
        assert!(total_settled <= gul + 1e-9);
        // No shortfalls while every member is well capitalised.
        assert!(settlements.iter().all(|s| s.shortfall == 0.0));
    }

    #[test]
    fn ground_up_loss_flows_up_a_tower_of_consecutive_layers() {
        // A tower is a stack of independent layers over the same ground-up loss.
        // Bands [0, 100], [100, 400], [400, 1000]: a GUL of 600 fills the first
        // two layers and penetrates the third by 200.
        let tower = Tower::new(vec![
            Layer {
                attachment: 0.0,
                limit: 100.0,
            },
            Layer {
                attachment: 100.0,
                limit: 300.0,
            },
            Layer {
                attachment: 400.0,
                limit: 600.0,
            },
        ]);
        let losses = tower.insured_losses(600.0);
        assert_eq!(losses, vec![100.0, 300.0, 200.0]);
        // The tower's aggregate payout equals min(GUL, top of tower) and so never
        // exceeds the ground-up loss.
        assert_eq!(tower.aggregate_insured_loss(600.0), 600.0);
    }

    #[test]
    fn a_panel_subscribes_equal_shares_summing_to_the_placed_portion() {
        // The trivial deterministic placement rule: the broker assembles a panel
        // of equal shares over the shortlisted syndicates, summing to the placed
        // portion, with the first designated lead and the rest followers.
        let panel = Panel::subscribe(&[SyndicateId(2), SyndicateId(0), SyndicateId(1)], 1.0);
        // Shares sum to the placed portion (fully placed here).
        assert!((panel.placed_portion() - 1.0).abs() < 1e-12);
        // Equal shares.
        for entry in &panel.entries {
            assert!((entry.share - 1.0 / 3.0).abs() < 1e-12);
        }
        // First is lead, the rest are followers, preserving the shortlist order.
        assert_eq!(panel.lead().syndicate, SyndicateId(2));
        let followers: Vec<SyndicateId> = panel.followers().iter().map(|e| e.syndicate).collect();
        assert_eq!(followers, vec![SyndicateId(0), SyndicateId(1)]);
    }

    #[test]
    fn a_panel_of_one_is_a_lead_with_no_followers() {
        // Single-syndicate placement is a panel of one, not a separate mode.
        let panel = Panel::subscribe(&[SyndicateId(7)], 0.8);
        assert_eq!(panel.lead().syndicate, SyndicateId(7));
        assert!((panel.lead().share - 0.8).abs() < 1e-12);
        assert!(panel.followers().is_empty());
        assert!((panel.placed_portion() - 0.8).abs() < 1e-12);
    }

    #[test]
    fn settlement_pro_rates_a_layer_loss_across_the_panel_by_share() {
        // A penetrated layer's net insured loss is pro-rated across its panel by
        // share; each syndicate's capital is debited its share, and the settled
        // amounts sum to the layer's insured loss (a fully placed panel).
        let panel = Panel::subscribe(&[SyndicateId(0), SyndicateId(1), SyndicateId(2)], 1.0);
        let mut syndicates = vec![
            Syndicate::with_capital(10_000.0),
            Syndicate::with_capital(10_000.0),
            Syndicate::with_capital(10_000.0),
        ];
        let insured_loss = 900.0;
        let settlements = panel.settle(insured_loss, &mut syndicates);
        assert_eq!(
            s4_panel(insured_loss, panel.placed_portion(), &settlements),
            None
        );

        // Each member pays its share of the loss.
        for s in &settlements {
            assert!((s.settled - 300.0).abs() < 1e-9);
            assert_eq!(s.shortfall, 0.0);
        }
        // The settled amounts sum to the layer's insured loss.
        let total: f64 = settlements.iter().map(|s| s.settled).sum();
        assert!((total - insured_loss).abs() < 1e-9);
        // Capital is debited by each member's share.
        for s in &syndicates {
            assert!((s.capital() - 9_700.0).abs() < 1e-9);
        }
    }

    #[test]
    fn several_liability_leaves_an_insolvent_members_shortfall_to_the_central_fund() {
        // Zero-floor partial settlement under several liability: an insolvent
        // member pays min(share·loss, capital); the remainder is its shortfall,
        // NEVER redistributed to co-subscribers. The Central Fund meets it, so
        // the insured is made whole (§6 *Insolvency and capital calls*).
        let panel = Panel::subscribe(&[SyndicateId(0), SyndicateId(1), SyndicateId(2)], 1.0);
        let mut syndicates = vec![
            Syndicate::with_capital(10_000.0), // solvent co-subscriber
            Syndicate::with_capital(100.0),    // undercapitalised: share is 300
            Syndicate::with_capital(10_000.0), // solvent co-subscriber
        ];
        let insured_loss = 900.0; // each share = 300

        let before = syndicates.clone();
        let settlements = panel.settle(insured_loss, &mut syndicates);
        for (i, entry) in panel.entries.iter().enumerate() {
            let m = entry.syndicate.0;
            assert_eq!(
                s6_settle(
                    before[m].capital(),
                    entry.share * insured_loss,
                    settlements[i],
                    syndicates[m].capital()
                ),
                None
            );
        }

        // The insolvent member pays only what it has; the rest is its shortfall.
        assert_eq!(settlements[1].settled, 100.0);
        assert!((settlements[1].shortfall - 200.0).abs() < 1e-9);
        assert_eq!(syndicates[1].capital(), 0.0);
        assert!(!syndicates[1].is_solvent());

        // Co-subscribers pay exactly their own share — the shortfall is NOT
        // redistributed onto them.
        assert!((settlements[0].settled - 300.0).abs() < 1e-9);
        assert!((settlements[2].settled - 300.0).abs() < 1e-9);
        assert_eq!(settlements[0].shortfall, 0.0);
        assert_eq!(settlements[2].shortfall, 0.0);
        assert!((syndicates[0].capital() - 9_700.0).abs() < 1e-9);
        assert!((syndicates[2].capital() - 9_700.0).abs() < 1e-9);

        // Settled + shortfall reconstruct the loss.
        let settled: f64 = settlements.iter().map(|s| s.settled).sum();
        let shortfall: f64 = settlements.iter().map(|s| s.shortfall).sum();
        assert!((settled - 700.0).abs() < 1e-9);
        assert!((shortfall - 200.0).abs() < 1e-9);
        assert!((settled + shortfall - insured_loss).abs() < 1e-9);

        // The Central Fund pays the failed member's share, so the insured
        // receives the whole loss; the co-subscribers' capital is untouched by it.
        let mut fund = CentralFund::with_balance(1_000.0);
        let payment = fund.meet(shortfall);
        assert_eq!(s6_fund(1_000.0, shortfall, payment, fund.balance()), None);
        assert!((payment.paid - 200.0).abs() < 1e-9);
        assert_eq!(payment.unpaid, 0.0);
        assert!((settled + payment.paid - insured_loss).abs() < 1e-9);
        assert!((fund.balance() - 800.0).abs() < 1e-9);
        assert!((syndicates[0].capital() - 9_700.0).abs() < 1e-9);
    }

    #[test]
    fn the_central_fund_pays_up_to_its_balance_and_reports_the_unpaid_remainder() {
        // A fund that runs dry pays what it holds and no more; the rest is
        // reported as unpaid, and the balance never goes below zero.
        let mut fund = CentralFund::with_balance(150.0);
        let payment = fund.meet(200.0);
        assert_eq!(s6_fund(150.0, 200.0, payment, fund.balance()), None);
        assert!((payment.paid - 150.0).abs() < 1e-9);
        assert!((payment.unpaid - 50.0).abs() < 1e-9);
        assert_eq!(fund.balance(), 0.0);

        let empty = fund.meet(30.0);
        assert_eq!(empty.paid, 0.0);
        assert!((empty.unpaid - 30.0).abs() < 1e-9);
        assert_eq!(fund.meet(0.0).paid, 0.0);
    }

    #[test]
    fn the_central_fund_levy_is_its_rate_on_gross_written_premium() {
        // Each syndicate contributes a fixed rate of its gross written premium
        // (§6 *Expense structure*: Central Fund income about 0.38% of GWP, 2024).
        assert!((CENTRAL_FUND_RATE - 0.0038).abs() < 1e-12);
        let mut fund = CentralFund::with_balance(0.0);
        let levy = fund.levy(10_000.0, CENTRAL_FUND_RATE);
        assert!((levy - 38.0).abs() < 1e-9);
        assert!((fund.balance() - 38.0).abs() < 1e-9);
        assert_eq!(
            fund.levy(-5.0, CENTRAL_FUND_RATE),
            0.0,
            "no premium, no levy"
        );
    }

    #[test]
    fn a_placed_layer_is_in_force_only_between_inception_and_expiry() {
        let placed = PlacedLayer {
            layer: Layer {
                attachment: 0.0,
                limit: 100.0,
            },
            panel: Panel::subscribe(&[SyndicateId(0)], 1.0),
            inception: 0.25,
            expiry: 0.75,
        };
        assert!(!placed.is_in_force(0.1)); // before inception
        assert!(placed.is_in_force(0.25)); // at inception
        assert!(placed.is_in_force(0.5)); // mid-term
        assert!(!placed.is_in_force(0.75)); // at expiry (exclusive)
        assert!(!placed.is_in_force(0.9)); // after expiry
    }

    #[test]
    fn the_cascade_settles_in_force_layers_and_expired_layers_generate_no_claims() {
        // The settlement cascade flows a GUL up a placed tower at a date: in-force
        // layers settle on their panels; expired layers generate no claims.
        let tower = vec![
            PlacedLayer {
                layer: Layer {
                    attachment: 0.0,
                    limit: 100.0,
                },
                panel: Panel::subscribe(&[SyndicateId(0)], 1.0),
                inception: 0.0,
                expiry: 1.0, // in force at the settlement date
            },
            PlacedLayer {
                layer: Layer {
                    attachment: 100.0,
                    limit: 300.0,
                },
                panel: Panel::subscribe(&[SyndicateId(1)], 1.0),
                inception: 0.0,
                expiry: 0.5, // already expired at the settlement date
            },
        ];
        let mut syndicates = vec![
            Syndicate::with_capital(10_000.0),
            Syndicate::with_capital(10_000.0),
        ];

        // GUL of 600 would fill layer 0 (100) and penetrate layer 1 (300).
        let before = syndicates.clone();
        let settlements = settle_placed_tower(&tower, 600.0, 0.7, &mut syndicates);
        assert_eq!(
            s5_expired(&tower, 0.7, settlements.len(), &before, &syndicates),
            None
        );

        // Only the in-force layer settles.
        assert_eq!(settlements.len(), 1);
        assert!((settlements[0].settled - 100.0).abs() < 1e-9);
        // Layer 0's panel member is debited; the expired layer's member is not.
        assert!((syndicates[0].capital() - 9_900.0).abs() < 1e-9);
        assert_eq!(syndicates[1].capital(), 10_000.0);
    }

    #[test]
    fn an_insolvent_syndicate_in_runoff_writes_no_new_business() {
        // Insolvency triggers runoff: the syndicate is no longer available for new
        // placements, so panel formation draws only from the solvent roster.
        let syndicates = vec![
            Syndicate::with_capital(10_000.0),
            Syndicate::with_capital(0.0), // insolvent → in runoff
            Syndicate::with_capital(10_000.0),
        ];
        let available = available_for_new_business(&syndicates);
        assert_eq!(available, vec![SyndicateId(0), SyndicateId(2)]);

        // A new panel formed from the available roster excludes the runoff member.
        let panel = Panel::subscribe(&available, 1.0);
        assert!(panel.entries.iter().all(|e| e.syndicate != SyndicateId(1)));
    }

    #[test]
    fn a_syndicate_on_the_floor_keeps_no_credit_and_writes_nothing() {
        // The floor is absorbing: a syndicate in runoff keeps nothing of a
        // favourable reserve development or of investment income, so it is
        // never counted solvent again and never writes again.
        let mut released = Syndicate::with_capital(0.0);
        apply_to_capital(&mut released, -250.0); // favourable development
        assert_eq!(
            released.capital(),
            0.0,
            "a favourable development leaves it on the floor"
        );

        let mut earning = Syndicate::with_capital(0.0);
        earning.credit(40.0); // investment income on its float
        assert_eq!(
            earning.capital(),
            0.0,
            "investment income leaves it on the floor"
        );

        let roster = vec![Syndicate::with_capital(1_000.0), released, earning];
        assert_eq!(
            available_for_new_business(&roster),
            vec![SyndicateId(0)],
            "neither writes again"
        );
    }

    #[test]
    fn a_syndicate_in_runoff_settles_in_force_layers_until_they_expire() {
        // Runoff is a gradual withdrawal: an insolvent syndicate still settles its
        // in-force layers (against the zero floor) until they expire; expired
        // layers generate no claims. Here the syndicate is already exhausted, so
        // the in-force layer is still processed but pays nothing — the shortfall
        // goes to the Central Fund — while the expired layer is skipped entirely.
        let tower = vec![
            PlacedLayer {
                layer: Layer {
                    attachment: 0.0,
                    limit: 100.0,
                },
                panel: Panel::subscribe(&[SyndicateId(0)], 1.0),
                inception: 0.0,
                expiry: 1.0, // still in force
            },
            PlacedLayer {
                layer: Layer {
                    attachment: 100.0,
                    limit: 300.0,
                },
                panel: Panel::subscribe(&[SyndicateId(0)], 1.0),
                inception: 0.0,
                expiry: 0.5, // already expired
            },
        ];
        let mut syndicates = vec![Syndicate::with_capital(0.0)]; // in runoff
        assert!(!syndicates[0].is_solvent());

        let settlements = settle_placed_tower(&tower, 600.0, 0.7, &mut syndicates);

        // The in-force layer is still settled (the obligation survives runoff),
        // paying nothing with the whole loss recorded as an unrecovered shortfall.
        assert_eq!(settlements.len(), 1);
        assert_eq!(settlements[0].settled, 0.0);
        assert!((settlements[0].shortfall - 100.0).abs() < 1e-9);
        // The expired layer generated no claim at all.
    }

    #[test]
    fn a_broker_holds_a_relationship_score_per_syndicate() {
        // A broker is a stateful agent: it carries a relationship score per
        // syndicate (indexed by SyndicateId) and a broker-level update inertia.
        // Syndicates the broker has never dealt with score zero (the new-entrant
        // starting point — relationships are earned, not given).
        let broker = Broker::new(vec![0.8, 0.2, 0.0], 0.9);
        assert_eq!(broker.relationship(SyndicateId(0)), 0.8);
        assert_eq!(broker.relationship(SyndicateId(1)), 0.2);
        assert_eq!(broker.relationship(SyndicateId(2)), 0.0);
        // A syndicate beyond the known roster is an unknown — score zero.
        assert_eq!(broker.relationship(SyndicateId(9)), 0.0);
        assert_eq!(broker.inertia, 0.9);
    }

    #[test]
    fn the_broker_shortlists_by_relationship_and_leads_the_strongest_not_the_cheapest() {
        // Routing is relationship-driven, never price-driven: shortlist() takes no
        // prices at all. With one dominant relationship and two weak ones, the
        // broker shortlists the strong syndicate almost always and designates it
        // lead (the strongest relationship is first). A would-be cheaper rival has
        // no way to buy its way onto the lead slot — price is simply not an input.
        let broker = Broker::new(vec![10.0, 0.1, 0.1], 0.9);
        let capable = [SyndicateId(0), SyndicateId(1), SyndicateId(2)];

        let mut led_by_strong = 0;
        let mut shortlisted_strong = 0;
        let trials = 2_000;
        for s in 0..trials {
            let mut rng = Rng::seeded(1_000 + s as u64);
            let shortlist = broker.shortlist(&capable, 2, &mut rng);
            assert_eq!(shortlist.len(), 2, "shortlist of the requested size");
            // The lead is always the strongest relationship on the shortlist.
            let lead = shortlist[0];
            let lead_rel = broker.relationship(lead);
            for &member in &shortlist[1..] {
                assert!(
                    broker.relationship(member) <= lead_rel,
                    "lead is not the strongest"
                );
            }
            if lead == SyndicateId(0) {
                led_by_strong += 1;
            }
            if shortlist.contains(&SyndicateId(0)) {
                shortlisted_strong += 1;
            }
        }
        // The strong relationship dominates both shortlisting and the lead slot.
        assert!(
            shortlisted_strong > 1_950,
            "strong syndicate shortlisted only {shortlisted_strong}/{trials}"
        );
        assert!(
            led_by_strong > 1_950,
            "strong syndicate led only {led_by_strong}/{trials}"
        );
    }

    #[test]
    fn several_brokers_have_heterogeneous_portfolios_and_lead_different_syndicates() {
        // The market has SEVERAL brokers with heterogeneous relationship
        // portfolios — different brokers favour different syndicates, and that
        // heterogeneity is the network topology herding (P3) and the entry lag (P6)
        // ride on. Two brokers over the SAME capable roster lead different
        // syndicates, purely from their own relationship books (and they differ in
        // loyalty via inertia).
        let alpha = Broker::new(vec![9.0, 0.1, 0.1], 0.95); // loyal to syndicate 0
        let beta = Broker::new(vec![0.1, 0.1, 9.0], 0.5); // loyal to syndicate 2
        assert_ne!(alpha.inertia, beta.inertia, "brokers differ in loyalty");
        let capable = [SyndicateId(0), SyndicateId(1), SyndicateId(2)];

        let mut alpha_leads_0 = 0;
        let mut beta_leads_2 = 0;
        let trials = 1_000;
        for s in 0..trials {
            let mut ra = Rng::seeded(20_000 + s as u64);
            let mut rb = Rng::seeded(20_000 + s as u64);
            if alpha.shortlist(&capable, 2, &mut ra)[0] == SyndicateId(0) {
                alpha_leads_0 += 1;
            }
            if beta.shortlist(&capable, 2, &mut rb)[0] == SyndicateId(2) {
                beta_leads_2 += 1;
            }
        }
        assert!(
            alpha_leads_0 > 950,
            "broker alpha did not consistently lead its favourite"
        );
        assert!(
            beta_leads_2 > 950,
            "broker beta did not consistently lead its favourite"
        );
    }

    #[test]
    fn a_new_entrant_is_occasionally_shortlisted_so_relationships_can_be_built() {
        // New entrants start at zero everywhere, yet must be able to win a little
        // business to build relationships over years (the relational half of the
        // entry lag, P6). So a zero-relationship syndicate is shortlisted rarely
        // but not never, against an incumbent — weighting, not exclusion.
        let broker = Broker::new(vec![5.0, 0.0], 0.9);
        let capable = [SyndicateId(0), SyndicateId(1)];
        let mut entrant_shortlisted = 0;
        let trials = 4_000;
        for s in 0..trials {
            let mut rng = Rng::seeded(7_000 + s as u64);
            if broker
                .shortlist(&capable, 1, &mut rng)
                .contains(&SyndicateId(1))
            {
                entrant_shortlisted += 1;
            }
        }
        assert!(entrant_shortlisted > 0, "new entrant never gets a chance");
        assert!(
            entrant_shortlisted < trials / 2,
            "new entrant not rare against an incumbent"
        );
    }

    #[test]
    fn a_syndicate_quotes_blind_from_its_own_technical_premium() {
        // The lead quotes BLIND: its price is its own technical premium scaled by
        // its ask multiplier (AvT; 1.0 until the cycle layer sets it), computed
        // from its own TP alone — blind_quote takes no other quote, so seeing no
        // rival is structural, not a convention. At AvT 1.0 the quote IS the TP;
        // the ask multiplier is the (future) competitive lever around it.
        let model = cat_model();
        let book = NetBook { lines: vec![] };
        let risk = LayerExposure {
            layer: Layer {
                attachment: 0.0,
                limit: 100.0,
            },
            exposure: 1_000.0,
            territory: Territory(0),
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let experience = AttritionalExperience {
            own_burning_cost: 30.0,
            benchmark: 25.0,
            volume: 50.0,
        };
        let params = PricingParams {
            hurdle_rate: 0.15,
            credibility_k: 10.0,
            target_loss_ratio: 0.6,
            return_period: 200.0,
            tail_trials: 4_000,
        };
        let mut rng = Rng::seeded(2024);
        let tp = technical_premium(&risk, &book, &model, &experience, &params, &mut rng)
            .technical_premium;

        let blind = blind_quote(SyndicateId(0), tp, 1.0);
        assert_eq!(blind.syndicate, SyndicateId(0));
        assert_eq!(blind.price, tp);

        // The ask multiplier scales the TP — the lever the competitive AvT channel
        // will eventually move; at 1.2 the lead holds out 20% above its floor.
        let firmer = blind_quote(SyndicateId(0), tp, 1.2);
        assert!((firmer.price - tp * 1.2).abs() < 1e-9);
    }

    #[test]
    fn the_follower_weight_is_derived_from_confidence_reputation_and_susceptibility() {
        // The herding weight w is DERIVED, never a fixed constant (a fixed weight
        // would make P3 tautological). It rises when the follower's OWN estimate
        // is low-confidence (thin own data leaning on the lead, the same
        // information-content logic as credibility) and when the LEAD is more
        // reputable, and it is scaled by the follower's per-syndicate herding
        // susceptibility (a genome parameter). It always lands in [0, 1].

        // Rises as own confidence falls (more willing to lean on the lead).
        let low_conf = follower_weight(0.1, 0.8, 1.0);
        let high_conf = follower_weight(0.9, 0.8, 1.0);
        assert!(
            low_conf > high_conf,
            "w should rise as own confidence falls"
        );

        // Rises as lead reputation rises.
        let rep_lead = follower_weight(0.5, 0.9, 1.0);
        let unknown_lead = follower_weight(0.5, 0.1, 1.0);
        assert!(
            rep_lead > unknown_lead,
            "w should rise with lead reputation"
        );

        // Scales with herding susceptibility: a more susceptible follower herds
        // harder on identical information.
        let susceptible = follower_weight(0.4, 0.7, 1.5);
        let stubborn = follower_weight(0.4, 0.7, 0.3);
        assert!(
            susceptible > stubborn,
            "w should scale with herding susceptibility"
        );

        // Boundary behaviour: a fully confident follower ignores the lead (w = 0);
        // a zero-susceptibility follower never herds (w = 0); w stays in [0, 1]
        // even when the raw product would exceed 1.
        assert_eq!(follower_weight(1.0, 1.0, 2.0), 0.0);
        assert_eq!(follower_weight(0.0, 1.0, 0.0), 0.0);
        let saturated = follower_weight(0.0, 1.0, 5.0);
        assert!((0.0..=1.0).contains(&saturated) && saturated == 1.0);
    }

    #[test]
    fn a_follower_anchors_its_price_toward_the_lead_without_touching_its_belief() {
        // A follower anchors its QUOTE toward the lead's, not its beliefs:
        //   follower_quote = (1 − w)·own + w·lead.
        // At w = 0 it quotes its own blind price; at w = 1 it fully matches the
        // lead; in between it interpolates and moves toward the lead as w rises.
        let own = 100.0;
        let lead = 60.0;
        assert!((anchored_quote(own, lead, 0.0) - own).abs() < 1e-12);
        assert!((anchored_quote(own, lead, 1.0) - lead).abs() < 1e-12);
        let half = anchored_quote(own, lead, 0.5);
        assert!((half - 80.0).abs() < 1e-12);
        // Strictly toward the lead as w grows.
        assert!(anchored_quote(own, lead, 0.7) < anchored_quote(own, lead, 0.3));

        // Belief is NOT overwritten — only the price moves. A follower prices off
        // its OWN cat model, anchors its quote toward a lead, then re-prices: its
        // technical premium is byte-identical, because anchoring touched price
        // alone (this keeps pricing herding P3 orthogonal to model homogeneity
        // P14). anchored_quote cannot even see the model — it takes only prices.
        let model = cat_model();
        let book = NetBook { lines: vec![] };
        let risk = LayerExposure {
            layer: Layer {
                attachment: 0.0,
                limit: 100.0,
            },
            exposure: 1_000.0,
            territory: Territory(0),
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let experience = AttritionalExperience {
            own_burning_cost: 30.0,
            benchmark: 25.0,
            volume: 50.0,
        };
        let params = PricingParams {
            hurdle_rate: 0.15,
            credibility_k: 10.0,
            target_loss_ratio: 0.6,
            return_period: 200.0,
            tail_trials: 4_000,
        };

        let mut rng = Rng::seeded(2024);
        let before = technical_premium(&risk, &book, &model, &experience, &params, &mut rng)
            .technical_premium;
        // Anchor hard toward a very different lead quote.
        let _ = anchored_quote(before, before * 0.3, 0.9);
        let mut rng = Rng::seeded(2024);
        let after = technical_premium(&risk, &book, &model, &experience, &params, &mut rng)
            .technical_premium;
        assert_eq!(
            before, after,
            "anchoring a price must not move the follower's belief-driven TP"
        );
    }

    #[test]
    fn a_follower_declines_on_its_own_exposure_limits_regardless_of_the_lead() {
        // Herding moves price, never capacity discipline: a follower applies its
        // OWN exposure limits (its ExposurePolicy) and may decline regardless of
        // how attractive the lead quote is. Here a follower already loaded up in a
        // zone trips its cat aggregate, so it declines even though anchoring to the
        // cheap, reputable lead would otherwise be irresistible.
        let model = cat_model();
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0 / (LLOYDS_UPLIFT * 0.5),
            line_fraction: 0.9,
            tail_trials: 4_000,
        };
        let syndicate = Syndicate::with_capital(100.0);
        // A book already heavy in Territory(0): one more line trips the aggregate.
        let loaded = NetBook {
            lines: (0..60).map(|_| NetLine::new(Territory(0), 1.0)).collect(),
        };
        let candidate = NetLine::new(Territory(0), 1.0);
        let mut rng = Rng::seeded(5);
        let decision = policy.assess(&syndicate, &loaded, &model, candidate, &mut rng);
        assert!(
            matches!(
                decision,
                UnderwritingDecision::Decline(DeclineReason::CatAggregate)
            ),
            "setup: follower should be over-exposed"
        );

        // A cheap, fully-herdable lead quote (w = 1) cannot drag a declined
        // follower onto the panel.
        let response = follower_response(SyndicateId(1), 100.0, 10.0, 1.0, decision);
        assert_eq!(
            response,
            FollowerResponse::Decline(DeclineReason::CatAggregate)
        );

        // With headroom the same follower accepts and quotes — anchored toward the
        // lead by w (here pulled fully onto the lead's 10.0).
        let mut rng = Rng::seeded(5);
        let ok = policy.assess(
            &syndicate,
            &NetBook { lines: vec![] },
            &model,
            candidate,
            &mut rng,
        );
        assert_eq!(ok, UnderwritingDecision::Accept);
        let response = follower_response(SyndicateId(1), 100.0, 10.0, 1.0, ok);
        assert_eq!(
            response,
            FollowerResponse::Quote(Quote {
                syndicate: SyndicateId(1),
                price: 10.0
            })
        );
    }

    #[test]
    fn the_insured_clears_on_the_cheapest_acceptable_quote_within_willingness_to_pay() {
        // An insured's willingness-to-pay is its expected loss scaled by a private
        // risk-aversion loading (> 1). It clears on the CHEAPEST quote at or below
        // WTP — and clearing is a demand-side decision separate from routing, so
        // the relationship-designated lead need not win: a cheaper follower takes
        // the placement.
        let insured = Insured {
            risk_aversion: 1.4,
            expected_loss: 100.0,
        };
        assert!((insured.willingness_to_pay() - 140.0).abs() < 1e-9);

        // Lead (by relationship) quotes 150 — above WTP; two followers quote 120
        // and 135. The cheapest acceptable (≤ 140) is the 120 follower.
        let quotes = [
            Quote {
                syndicate: SyndicateId(0),
                price: 150.0,
            }, // the relationship lead
            Quote {
                syndicate: SyndicateId(1),
                price: 135.0,
            },
            Quote {
                syndicate: SyndicateId(2),
                price: 120.0,
            },
        ];
        let cleared = clear_cheapest(&quotes, insured.willingness_to_pay());
        assert_eq!(
            cleared,
            Some(Quote {
                syndicate: SyndicateId(2),
                price: 120.0
            })
        );

        // When every quote exceeds WTP the insured declines (no acceptable cover).
        let dear = [
            Quote {
                syndicate: SyndicateId(0),
                price: 200.0,
            },
            Quote {
                syndicate: SyndicateId(1),
                price: 160.0,
            },
        ];
        assert_eq!(clear_cheapest(&dear, insured.willingness_to_pay()), None);
    }

    #[test]
    fn a_priced_out_insured_restructures_its_tower_or_declines() {
        // Demand is price-elastic in QUANTITY (the cycle damper, P1). Facing the
        // cleared price per band, the insured buys the whole tower when it fits its
        // WTP budget; when priced out it drops the worst value-for-money band first
        // (raising retention / lowering limit / self-insuring a tranche); and when
        // even the single most affordable band exceeds WTP it declines entirely.
        let offers = [
            // working/primary: heavily loaded (price/expected = 2.5)
            TowerLayerOffer {
                layer: Layer {
                    attachment: 0.0,
                    limit: 100.0,
                },
                expected_loss: 60.0,
                price: 150.0,
            },
            TowerLayerOffer {
                layer: Layer {
                    attachment: 100.0,
                    limit: 100.0,
                },
                expected_loss: 20.0,
                price: 30.0,
            },
            TowerLayerOffer {
                layer: Layer {
                    attachment: 200.0,
                    limit: 100.0,
                },
                expected_loss: 5.0,
                price: 7.0,
            },
        ];

        // Generous budget: buy the whole tower.
        match restructure_tower(&offers, 200.0) {
            TowerPurchase::Bound {
                layers,
                total_price,
            } => {
                assert_eq!(
                    layers.len(),
                    3,
                    "full tower should bind within a generous WTP"
                );
                assert!((total_price - 187.0).abs() < 1e-9);
            }
            other => panic!("expected the full tower to bind, got {other:?}"),
        }

        // Priced out at WTP 50: the primary band (worst loading) is dropped —
        // retention rises to 100 — and the upper bands bind within budget.
        match restructure_tower(&offers, 50.0) {
            TowerPurchase::Bound {
                layers,
                total_price,
            } => {
                assert_eq!(layers.len(), 2, "should restructure to a smaller tower");
                assert!(
                    layers.iter().all(|l| l.attachment >= 100.0),
                    "primary band should be dropped, raising retention"
                );
                assert!(
                    total_price <= 50.0,
                    "restructured price {total_price} must fit WTP"
                );
            }
            other => panic!("expected a restructured tower, got {other:?}"),
        }

        // WTP below even the cheapest single band: no acceptable cover → decline.
        assert_eq!(restructure_tower(&offers, 5.0), TowerPurchase::Declined);
    }

    #[test]
    fn a_loss_record_accumulates_realised_attritional_losses_and_rates_the_risk() {
        // The **loss record** is the risk's own history of realised attritional
        // losses, presented by the broker with the submission. It accumulates one
        // exposure-year at a time — what the asset actually burnt, against the
        // market-mean expectation for an asset of its size — and hands a quoting
        // syndicate the experience modifier for its own credibility `k`.
        let k = 20.0;

        // A risk the market has never seen is UNRATED, whatever k is.
        assert!((LossRecord::UNRATED.modifier(k) - 1.0).abs() < 1e-12);
        assert_eq!(LossRecord::UNRATED.years(), 0.0);

        // A chronic loss-generator: 3x the expectation, year after year.
        let mut chronic = LossRecord::UNRATED;
        for _ in 0..40 {
            chronic.observe_year(3.0, 1.0);
        }
        assert_eq!(chronic.years(), 40.0);
        assert!(
            chronic.modifier(k) > 1.0,
            "a chronic record should be surcharged"
        );

        // A long clean record: a fifth of the expectation.
        let mut clean = LossRecord::UNRATED;
        for _ in 0..40 {
            clean.observe_year(0.2, 1.0);
        }
        assert!(
            clean.modifier(k) < 1.0,
            "a long clean record should earn a credit"
        );
        assert!(clean.modifier(k) < chronic.modifier(k));

        // The record is a property of the RISK, not of the quoting syndicate: the
        // same record hands a more credulous syndicate (smaller k, so a higher Z)
        // a sharper surcharge off the very same data.
        assert!(chronic.modifier(5.0) > chronic.modifier(200.0));

        // Volume matters: a one-year record of the same relativity is barely
        // rated at all next to a forty-year one.
        let mut thin = LossRecord::UNRATED;
        thin.observe_year(3.0, 1.0);
        assert!(thin.modifier(k) < chronic.modifier(k));
    }

    #[test]
    fn experience_rating_surcharges_chronic_loss_generators_so_the_pool_self_selects() {
        // Experience rating (P9) is supply-side pricing on a demand-side attribute:
        // a syndicate scales its loss-cost estimate for a SPECIFIC risk by that
        // insured's own loss history, credibility-weighted. A clean history earns a
        // credit (modifier < 1), a chronic one a surcharge (modifier > 1), and an
        // insured with no own history is unrated (modifier = 1).
        let k = 10.0;
        let n = 20.0; // Z = 20/30 ≈ 0.667
        assert!(
            experience_modifier(40.0, 100.0, n, k) < 1.0,
            "a clean history should earn a credit"
        );
        assert!(
            experience_modifier(250.0, 100.0, n, k) > 1.0,
            "a chronic history should be surcharged"
        );
        assert!(
            (experience_modifier(123.0, 100.0, 0.0, k) - 1.0).abs() < 1e-12,
            "no own history → unrated"
        );

        // Self-selection emerges where per-risk rating meets the WTP exit. The same
        // syndicate prices a base loss cost of 60 (loaded ÷ 0.6 TLR = 100) for
        // three insureds differing only in loss history; each clears against its
        // own WTP (130). The chronic loss-generator is surcharged beyond WTP and
        // declines out of the pool, while clean and neutral risks bind — no cull.
        let base_loss_cost = 60.0;
        let tlr = 0.6;
        let histories = [("clean", 30.0), ("neutral", 100.0), ("chronic", 300.0)];
        let mut bound = Vec::new();
        for (label, own_losses) in histories {
            let insured = Insured {
                risk_aversion: 1.3,
                expected_loss: 100.0,
            }; // WTP = 130
            let modifier = experience_modifier(own_losses, 100.0, n, k);
            let price = actuarial_technical_price(base_loss_cost, tlr) * modifier;
            let quote = Quote {
                syndicate: SyndicateId(0),
                price,
            };
            if clear_cheapest(&[quote], insured.willingness_to_pay()).is_some() {
                bound.push(label);
            }
        }
        assert!(bound.contains(&"clean"), "the clean risk should clear");
        assert!(bound.contains(&"neutral"), "the neutral risk should clear");
        assert!(
            !bound.contains(&"chronic"),
            "the chronic loss-generator should be priced out of the pool"
        );
    }

    #[test]
    fn relationship_scores_update_slowly_with_broker_inertia_so_renewals_stay_sticky() {
        // Relationship scores update slowly at year-end with broker-level inertia:
        //   new = inertia·old + (1 − inertia)·signal.
        // A single good year barely moves the score (the lag), and that lag is
        // where renewal stickiness (P5) emerges — it is not a hardcoded stickiness
        // factor.
        let mut broker = Broker::new(vec![0.5], 0.9);
        broker.update_relationship(
            SyndicateId(0),
            RelationshipOutcome {
                quoted: true,
                won: true,
                solvent: true,
            },
        );
        let after_one_win = broker.relationship(SyndicateId(0));
        // Winning pushes the score up, but only a little — slow, not a jump to the
        // signal.
        assert!(after_one_win > 0.5, "a winning year should raise the score");
        assert!(
            after_one_win < 0.56,
            "the update is slow under high inertia, not a jump: {after_one_win}"
        );

        // Stickiness across renewals: a well-established incumbent keeps being the
        // strongest relationship (and so the lead) for years even as a brand-new
        // challenger wins business every year — relationships trail the competitive
        // landscape. The incumbent merely quotes and loses; the challenger wins.
        let mut broker = Broker::new(vec![0.8, 0.0], 0.9);
        let incumbent = SyndicateId(0);
        let challenger = SyndicateId(1);
        let mut incumbent_led_for = 0;
        for year in 0..30 {
            if broker.relationship(incumbent) >= broker.relationship(challenger) {
                incumbent_led_for = year;
            } else {
                break;
            }
            // The challenger wins; the incumbent quotes competitively but loses.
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
        assert!(
            incumbent_led_for >= 5,
            "incumbent lost the lead after only {incumbent_led_for} renewals — not sticky enough"
        );
        // But stickiness is a lag, not a lock: the persistently winning challenger
        // does eventually overtake — share adjusts slowly, it does adjust.
        assert!(
            incumbent_led_for < 30,
            "challenger never overtook — that would be a hardcoded lock, not a lag"
        );

        // Insolvency is the strongest erosion signal — it drives the score toward
        // zero faster than a mere decline.
        let mut broker = Broker::new(vec![0.9], 0.9);
        broker.update_relationship(
            SyndicateId(0),
            RelationshipOutcome {
                quoted: false,
                won: false,
                solvent: false,
            },
        );
        let after_insolvency = broker.relationship(SyndicateId(0));
        broker = Broker::new(vec![0.9], 0.9);
        broker.update_relationship(
            SyndicateId(0),
            RelationshipOutcome {
                quoted: true,
                won: false,
                solvent: true,
            },
        );
        let after_decline = broker.relationship(SyndicateId(0));
        assert!(
            after_insolvency < after_decline,
            "insolvency should erode trust faster than a decline"
        );
    }

    #[test]
    fn herding_emerges_as_quote_clustering_behind_a_reputable_lead() {
        // The P3 emergent test, composing the derived weight and the price anchor:
        // followers with dispersed own beliefs but POOR own info, facing a
        // REPUTABLE lead, derive a high w and cluster their quotes tightly around
        // the lead. The SAME followers, confident in their own estimates (or facing
        // an unknown lead), derive w ≈ 0 and stay dispersed. The clustering is not
        // imposed — it falls out of follower_weight × anchored_quote.
        let own_prices = [80.0, 100.0, 120.0, 140.0]; // heterogeneous beliefs
        let lead_quote = 100.0;
        let susceptibility = 1.0;

        // Low own-confidence + reputable lead → high w → clustering.
        let w_herd = follower_weight(0.1, 0.9, susceptibility);
        let clustered: Vec<f64> = own_prices
            .iter()
            .map(|&p| anchored_quote(p, lead_quote, w_herd))
            .collect();

        // High own-confidence → w ≈ 0 → quotes stay near own beliefs (dispersed).
        let w_indep = follower_weight(0.95, 0.9, susceptibility);
        let dispersed: Vec<f64> = own_prices
            .iter()
            .map(|&p| anchored_quote(p, lead_quote, w_indep))
            .collect();

        let spread_clustered = coefficient_of_variation(&clustered);
        let spread_dispersed = coefficient_of_variation(&dispersed);

        // Herding sharply compresses the spread of quotes.
        assert!(
            spread_clustered < 0.3 * spread_dispersed,
            "clustered spread {spread_clustered} not far below dispersed {spread_dispersed}"
        );
        // And the clustered quotes sit tightly around the reputable lead.
        for q in &clustered {
            assert!(
                (q - lead_quote).abs() < 0.25 * lead_quote,
                "quote {q} did not cluster near the lead {lead_quote}"
            );
        }
        // A facsimile of P14-orthogonality: clustering is on PRICE; the dispersion
        // of underlying beliefs (own_prices) is untouched by the blend.
        assert!(coefficient_of_variation(&own_prices) > spread_clustered);
    }

    #[test]
    fn a_tower_never_pays_more_in_aggregate_than_the_ground_up_loss() {
        // Even a GUL beyond the top of the tower is capped at the tower's limit,
        // which is below the GUL — the aggregate can never exceed the GUL.
        let tower = Tower::new(vec![
            Layer {
                attachment: 0.0,
                limit: 100.0,
            },
            Layer {
                attachment: 100.0,
                limit: 300.0,
            },
        ]);
        for &gul in &[0.0, 50.0, 250.0, 400.0, 1_000.0] {
            assert!(tower.aggregate_insured_loss(gul) <= gul);
            assert_eq!(s3_tower(gul, tower.aggregate_insured_loss(gul)), None);
        }
        // A GUL above the tower top (400) is capped at 400.
        assert_eq!(tower.aggregate_insured_loss(1_000.0), 400.0);
    }

    #[test]
    fn a_single_event_settles_on_the_original_limit_with_no_reinstatement_premium() {
        // A cat XoL layer carries reinstatement terms (count + factor). The
        // original limit is "free": a single event drawing within it settles its
        // claim across the panel and triggers no reinstatement premium, so the
        // panel's capital is debited the claim and credited nothing.
        let layer = Layer {
            attachment: 100.0,
            limit: 200.0,
        };
        let panel = Panel::subscribe(&[SyndicateId(0), SyndicateId(1)], 1.0);
        let terms = ReinstatementTerms {
            count: 1,
            factor: 1.0,
        };
        let mut placed = ReinstatementLayer::new(layer, panel, terms, 50.0, 0.0, 1.0);

        let mut syndicates = vec![
            Syndicate::with_capital(10_000.0),
            Syndicate::with_capital(10_000.0),
        ];
        // GUL 250 → layer loss = clamp(250 − 100, 0, 200) = 150, within the limit.
        let outcome = placed.absorb_event(250.0, 0.5, &mut syndicates);

        let settled: f64 = outcome.claim.iter().map(|s| s.settled).sum();
        assert!((settled - 150.0).abs() < 1e-9);
        assert_eq!(
            outcome.reinstatement_premium, 0.0,
            "the free original limit triggers no reinstatement"
        );
        assert_eq!(outcome.uncovered, 0.0);
        // Each member pays its 0.5 share of the 150 claim; nothing credited back.
        assert!((syndicates[0].capital() - 9_925.0).abs() < 1e-9);
        assert!((syndicates[1].capital() - 9_925.0).abs() < 1e-9);
    }

    #[test]
    fn a_second_event_triggers_a_reinstatement_premium_crediting_the_panel_in_the_same_year() {
        // Once the original limit is eroded, a later event draws on a reinstatement:
        // the layer pays the claim AND charges a reinstatement premium pro-rated to
        // the fraction of limit reinstated (factor × premium × reinstated/limit).
        // That income credits the panel's capital by share, in the same year as the
        // loss — the mirror of the settlement cascade.
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let panel = Panel::subscribe(&[SyndicateId(0), SyndicateId(1)], 1.0);
        let terms = ReinstatementTerms {
            count: 1,
            factor: 1.0,
        };
        let premium = 40.0;
        let mut placed = ReinstatementLayer::new(layer, panel, terms, premium, 0.0, 1.0);

        let mut syndicates = vec![
            Syndicate::with_capital(10_000.0),
            Syndicate::with_capital(10_000.0),
        ];

        // Event 1 (early) erodes the full original limit: claim 100, no reinstatement.
        let first = placed.absorb_event(100.0, 0.2, &mut syndicates);
        assert_eq!(first.reinstatement_premium, 0.0);

        // Event 2 (later) erodes the full limit again — entirely above the original
        // limit, so it consumes one full reinstatement: premium = 1.0 × 40 × 1.0.
        let second = placed.absorb_event(100.0, 0.6, &mut syndicates);
        let claim: f64 = second.claim.iter().map(|s| s.settled).sum();
        assert!(
            (claim - 100.0).abs() < 1e-9,
            "the reinstated limit pays the second claim in full"
        );
        assert!(
            (second.reinstatement_premium - 40.0).abs() < 1e-9,
            "a full reinstatement at 100% of premium"
        );
        assert_eq!(second.uncovered, 0.0);

        // The reinstatement income is credited pro-rata by share (0.5 each = 20).
        assert_eq!(second.reinstatement_credits.len(), 2);
        for c in &second.reinstatement_credits {
            assert!((c - 20.0).abs() < 1e-9);
        }
        // Net capital per member over the year: −50 (two 50-share claims) + 20 credit.
        for s in &syndicates {
            assert!((s.capital() - (10_000.0 - 100.0 + 20.0)).abs() < 1e-9);
        }
    }

    #[test]
    fn reinstatements_are_finite_so_an_exhausted_layer_stays_eroded() {
        // Reinstatements are finite: with count = 1 the aggregate cover is
        // (1 + 1) × limit = two full limits. A third full-limit event finds the
        // aggregate exhausted — no further reinstatement, no claim paid, and the
        // whole loss is uncovered. The layer stays eroded for the rest of the term.
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let panel = Panel::subscribe(&[SyndicateId(0)], 1.0);
        let terms = ReinstatementTerms {
            count: 1,
            factor: 1.0,
        };
        let mut placed = ReinstatementLayer::new(layer, panel, terms, 30.0, 0.0, 1.0);
        assert!((placed.aggregate_limit() - 200.0).abs() < 1e-9);

        let mut syndicates = vec![Syndicate::with_capital(10_000.0)];

        placed.absorb_event(100.0, 0.1, &mut syndicates); // uses original limit
        placed.absorb_event(100.0, 0.4, &mut syndicates); // uses the one reinstatement
        assert_eq!(placed.remaining_limit(), 0.0, "both limits consumed");

        // Third event: nothing left to pay, no reinstatement to charge, all uncovered.
        let third = placed.absorb_event(100.0, 0.8, &mut syndicates);
        let claim: f64 = third.claim.iter().map(|s| s.settled).sum();
        assert_eq!(claim, 0.0, "an exhausted layer pays no further claim");
        assert_eq!(
            third.reinstatement_premium, 0.0,
            "no reinstatement remains to charge"
        );
        assert!(
            (third.uncovered - 100.0).abs() < 1e-9,
            "the whole loss is uncovered"
        );
    }

    #[test]
    fn a_year_of_events_is_absorbed_chronologically_with_out_of_force_events_skipped() {
        // The within-year time axis drives reinstatement: a layer absorbs a year's
        // events over its exposure in the chronological order they arrive. Each
        // shared occurrence strikes the whole exposure (gul = damage_fraction ×
        // exposure); the first in-force event uses the original limit, a later one
        // triggers a reinstatement, and events outside the cover window generate
        // nothing.
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let panel = Panel::subscribe(&[SyndicateId(0)], 1.0);
        let terms = ReinstatementTerms {
            count: 1,
            factor: 1.0,
        };
        let mut placed = ReinstatementLayer::new(layer, panel, terms, 20.0, 0.25, 0.75);
        let exposure = 100.0;

        // Chronological events (as annual_events returns them). The 0.1 event is
        // before inception and the 0.9 event after expiry — both skipped.
        let events = [
            CatastropheEvent {
                time: 0.1,
                damage_fraction: 1.0,
            }, // pre-inception
            CatastropheEvent {
                time: 0.3,
                damage_fraction: 1.0,
            }, // in force: original limit
            CatastropheEvent {
                time: 0.6,
                damage_fraction: 1.0,
            }, // in force: reinstatement
            CatastropheEvent {
                time: 0.9,
                damage_fraction: 1.0,
            }, // post-expiry
        ];

        let mut syndicates = vec![Syndicate::with_capital(10_000.0)];
        let settlements = placed.absorb_year(&events, exposure, &mut syndicates);

        assert_eq!(settlements.len(), 4, "one settlement per event, in order");
        // Out-of-force events generate nothing.
        for skipped in [0usize, 3] {
            assert!(settlements[skipped].claim.is_empty());
            assert_eq!(settlements[skipped].reinstatement_premium, 0.0);
            assert_eq!(settlements[skipped].uncovered, 0.0);
        }
        // The first in-force event uses the free original limit; the second triggers
        // the reinstatement (charged 1.0 × 20 × 1.0 = 20).
        assert_eq!(settlements[1].reinstatement_premium, 0.0);
        assert!((settlements[2].reinstatement_premium - 20.0).abs() < 1e-9);
        // Only the two in-force claims (100 each) were settled; one reinstatement
        // credited 20 back.
        assert!((syndicates[0].capital() - (10_000.0 - 200.0 + 20.0)).abs() < 1e-9);
    }

    #[test]
    fn the_quoted_premium_incorporates_the_expected_reinstatement_cost() {
        // The quoted technical premium folds in the layer's reinstatement terms.
        // Reinstatement premiums are extra income the layer collects when losses
        // recur within the year, so a cat XoL layer carrying reinstatements quotes
        // BELOW an otherwise-identical layer with none — the expected
        // reinstatement-premium income credits the base price. The credit is
        // model-anchored (read off the cat model, like the cat ELF) and wired into
        // the same technical_premium path.
        let model = cat_model();
        let book = NetBook { lines: vec![] };
        let exposure = 1_000.0;
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let experience = AttritionalExperience {
            own_burning_cost: 30.0,
            benchmark: 25.0,
            volume: 50.0,
        };
        let params = PricingParams {
            hurdle_rate: 0.15,
            credibility_k: 10.0,
            target_loss_ratio: 0.6,
            return_period: 200.0,
            tail_trials: 8_000,
        };

        let bare = LayerExposure {
            layer,
            exposure,
            territory: Territory(0),
            reinstatement: ReinstatementTerms::none(),
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let with_reinstatement = LayerExposure {
            layer,
            exposure,
            territory: Territory(0),
            reinstatement: ReinstatementTerms {
                count: 1,
                factor: 1.0,
            },
            loss_record: LossRecord::UNRATED,
            asset: None,
        };

        let mut rng = Rng::seeded(2024);
        let tp_bare = technical_premium(&bare, &book, &model, &experience, &params, &mut rng);
        let mut rng = Rng::seeded(2024);
        let tp_reinst = technical_premium(
            &with_reinstatement,
            &book,
            &model,
            &experience,
            &params,
            &mut rng,
        );

        // The bare layer carries no reinstatement credit and prices exactly as the
        // pre-reinstatement TP (ATP + cost of capital).
        assert_eq!(tp_bare.expected_reinstatement_credit, 0.0);
        assert!(
            (tp_bare.technical_premium
                - (tp_bare.actuarial_technical_price + tp_bare.cost_of_capital))
                .abs()
                < 1e-9
        );

        // The reinstatement-bearing layer earns a positive expected credit, so it
        // quotes strictly below the bare layer — the terms are reflected in price.
        assert!(
            tp_reinst.expected_reinstatement_credit > 0.0,
            "a cat-exposed layer with reinstatements should expect reinstatement income"
        );
        assert!(
            tp_reinst.technical_premium < tp_bare.technical_premium,
            "reinstatement income should credit the quote: {} !< {}",
            tp_reinst.technical_premium,
            tp_bare.technical_premium
        );
        // The breakdown reconciles: TP = ATP + cost of capital − reinstatement credit.
        assert!(
            (tp_reinst.technical_premium
                - (tp_reinst.actuarial_technical_price + tp_reinst.cost_of_capital
                    - tp_reinst.expected_reinstatement_credit))
                .abs()
                < 1e-9
        );

        // The credit grows with the reinstatement factor (richer reinstatement
        // terms move more income into the quote).
        let dearer_reinstatement = LayerExposure {
            layer,
            exposure,
            territory: Territory(0),
            reinstatement: ReinstatementTerms {
                count: 1,
                factor: 2.0,
            },
            loss_record: LossRecord::UNRATED,
            asset: None,
        };
        let mut rng = Rng::seeded(2024);
        let tp_dearer = technical_premium(
            &dearer_reinstatement,
            &book,
            &model,
            &experience,
            &params,
            &mut rng,
        );
        assert!(tp_dearer.expected_reinstatement_credit > tp_reinst.expected_reinstatement_credit);
    }

    #[test]
    fn a_clustered_second_event_costs_the_insured_more_than_twice_a_single_event_year() {
        // Within-year hardening — the non-linear cat-frequency penalty. The insured
        // cost a reinstatement layer imposes is the reinstatement premiums it pays
        // plus any loss left uncovered once cover is exhausted. The first event of a
        // year sits within the free original limit (no reinstatement, fully
        // covered), so a single-event year imposes NO such cost. A clustered SECOND
        // event in the same year both draws a claim AND triggers a reinstatement
        // premium — so a two-event year costs materially more than twice a
        // single-event year. Spread one-per-year, those same events would each enjoy
        // a fresh free limit and never harden the cover; clustering within the year
        // is what bites.
        let layer = Layer {
            attachment: 0.0,
            limit: 100.0,
        };
        let terms = ReinstatementTerms {
            count: 1,
            factor: 1.0,
        };
        let premium = 40.0;
        let exposure = 100.0; // a damage fraction of 1.0 erodes the full limit
        let panel = Panel::subscribe(&[SyndicateId(0)], 1.0);

        // Insured cost of a profile of within-year events = reinstatement premiums
        // paid + loss left uncovered. (Claims recovered are the cover working, not a
        // cost to the insured.)
        let insured_cost = |events: &[CatastropheEvent]| -> f64 {
            let mut placed =
                ReinstatementLayer::new(layer, panel.clone(), terms, premium, 0.0, 1.0);
            let mut syndicates = vec![Syndicate::with_capital(1_000_000.0)];
            placed
                .absorb_year(events, exposure, &mut syndicates)
                .iter()
                .map(|s| s.reinstatement_premium + s.uncovered)
                .sum()
        };

        let one_event = [CatastropheEvent {
            time: 0.3,
            damage_fraction: 1.0,
        }];
        let two_events = [
            CatastropheEvent {
                time: 0.3,
                damage_fraction: 1.0,
            },
            CatastropheEvent {
                time: 0.6,
                damage_fraction: 1.0,
            },
        ];
        let three_events = [
            CatastropheEvent {
                time: 0.2,
                damage_fraction: 1.0,
            },
            CatastropheEvent {
                time: 0.5,
                damage_fraction: 1.0,
            },
            CatastropheEvent {
                time: 0.8,
                damage_fraction: 1.0,
            },
        ];

        let single_cost = insured_cost(&one_event);
        let clustered_cost = insured_cost(&two_events);
        let triple_cost = insured_cost(&three_events);

        // A single-event year imposes no reinstatement cost — the free original
        // limit absorbs it.
        assert_eq!(
            single_cost, 0.0,
            "one event sits within the free original limit"
        );
        // The clustered second event triggers a full reinstatement premium (100% of
        // the original premium), a material cost a single-event year never pays.
        assert!((clustered_cost - premium).abs() < 1e-9);
        // The headline: a clustered two-event year costs materially more than twice
        // a single-event year (within-year hardening).
        assert!(
            clustered_cost > 2.0 * single_cost,
            "clustered two-event cost {clustered_cost} should exceed twice the single-event cost {single_cost}"
        );

        // Erosion compounds: a third clustered event finds the finite reinstatement
        // exhausted, so on top of the reinstatement premium the insured retains a
        // full uncovered limit — the cost escalates super-linearly with frequency,
        // far beyond three times a single-event year.
        assert!((triple_cost - (premium + layer.limit)).abs() < 1e-9);
        assert!(triple_cost > 3.0 * single_cost + layer.limit);
        assert!(
            triple_cost > 2.0 * clustered_cost,
            "the third event escalates the cost again"
        );
    }

    fn neutral_avt_params() -> AvtParams {
        AvtParams {
            headroom_responsiveness: 0.25,
            feedback_responsiveness: 0.25,
            share_appetite: 0.5,
        }
    }

    #[test]
    fn avt_relaxes_slowly_toward_the_headroom_implied_target() {
        // At normal headroom the headroom-implied target is exactly 1 (price at the
        // TP floor), and with the win-rate sitting on the syndicate's share-appetite
        // the feedback channel is silent. A syndicate currently asking above the floor
        // therefore relaxes DOWN toward 1 — but slowly, not in a single jump.
        let params = neutral_avt_params();
        let next = updated_avt(1.5, NORMAL_HEADROOM, params.share_appetite, &params);

        // It moved toward 1 from 1.5 ...
        assert!(next < 1.5, "AvT relaxes down toward the floor, got {next}");
        // ... but did not snap to it: the multiplier is slow-moving.
        assert!(
            next > 1.0,
            "AvT does not jump to the target in one year, got {next}"
        );
        // The relaxation is exactly the responsiveness fraction of the gap to target.
        assert!(
            (next - 1.375).abs() < 1e-9,
            "expected 1.5 + 0.25*(1.0-1.5) = 1.375, got {next}"
        );
    }

    #[test]
    fn the_placement_feedback_channel_homeostatically_chases_the_share_appetite() {
        // Hold AvT on the floor at normal headroom so the headroom channel is silent
        // (target 1, current 1, gap 0) and only the feedback channel moves the ask.
        let params = neutral_avt_params(); // share_appetite = 0.5
        let on_floor = 1.0;

        // Winning MORE than appetite lifts AvT to give margin back ...
        let winning = updated_avt(on_floor, NORMAL_HEADROOM, 0.9, &params);
        assert!(
            winning > on_floor,
            "over-winning lifts the ask, got {winning}"
        );
        assert!((winning - (1.0 + 0.25 * (0.9 - 0.5))).abs() < 1e-9);

        // ... winning LESS than appetite cuts it to compete ...
        let losing = updated_avt(on_floor, NORMAL_HEADROOM, 0.1, &params);
        assert!(
            losing < on_floor,
            "under-winning cuts the ask, got {losing}"
        );

        // ... and sitting exactly on appetite leaves the floor untouched.
        let neutral = updated_avt(on_floor, NORMAL_HEADROOM, params.share_appetite, &params);
        assert!(
            (neutral - on_floor).abs() < 1e-9,
            "on-appetite is a rest point, got {neutral}"
        );
    }

    #[test]
    fn the_headroom_target_anchors_at_the_floor_and_hardens_as_capacity_tightens() {
        // Normal capacity utilisation targets exactly the TP floor.
        assert!((headroom_target(NORMAL_HEADROOM) - 1.0).abs() < 1e-9);
        // Abundant headroom (idle capital) targets BELOW 1 — undercut to win business.
        assert!(
            headroom_target(0.9) < 1.0,
            "abundant headroom softens the ask"
        );
        // Scarce headroom (a full book) targets ABOVE 1 — hold out for rate.
        assert!(
            headroom_target(0.1) > 1.0,
            "scarce headroom hardens the ask"
        );
        // Monotone decreasing: the tighter the capacity, the higher the target.
        assert!(headroom_target(0.1) > headroom_target(0.5));
        assert!(headroom_target(0.5) > headroom_target(0.9));
    }

    #[test]
    fn the_two_avt_channels_combine_additively() {
        // With both inputs off their rest points, the year's increment is exactly the
        // sum of the independent channels — they are separate reads (own capital state
        // vs own price discovery), so summing double-counts nothing.
        let params = neutral_avt_params();
        let current = 1.2;
        let headroom = 0.2; // scarce → headroom target above 1
        let win_rate = 0.8; // above appetite → feedback positive

        let headroom_channel =
            params.headroom_responsiveness * (headroom_target(headroom) - current);
        let feedback_channel = params.feedback_responsiveness * (win_rate - params.share_appetite);
        let expected = current + headroom_channel + feedback_channel;

        let next = updated_avt(current, headroom, win_rate, &params);
        assert!(
            (next - expected).abs() < 1e-9,
            "channels must sum, got {next} vs {expected}"
        );
    }

    #[test]
    fn avt_is_floored_at_zero_so_the_ask_never_goes_negative() {
        // A syndicate already on the floor, drowning in idle capacity and losing every
        // placement, would be driven below zero by an unclamped update — a negative
        // price is nonsense, so the multiplier floors at zero.
        let aggressive = AvtParams {
            headroom_responsiveness: 2.0,
            feedback_responsiveness: 2.0,
            share_appetite: 0.9,
        };
        let next = updated_avt(0.05, 1.0, 0.0, &aggressive);
        assert!(next >= 0.0, "AvT never goes negative, got {next}");
    }

    #[test]
    fn an_empty_book_has_full_capacity_headroom() {
        // Headroom is the free cat-aggregate budget as a fraction of the whole
        // budget. An idle syndicate with no book has consumed none of it, so its
        // headroom is 1 — maximally abundant capital, the soft end of the cycle.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0 / (LLOYDS_UPLIFT * 0.5),
            line_fraction: 0.5,
            tail_trials: 4_000,
        };
        let syndicate = Syndicate::with_capital(100.0); // cat budget = 0.5 × 100 = 50
        let book = NetBook { lines: vec![] };
        let mut rng = Rng::seeded(7);

        let headroom = policy.capacity_headroom(&syndicate, &book, &model, &mut rng);
        assert!(
            (headroom - 1.0).abs() < 1e-9,
            "an empty book is all free budget, got {headroom}"
        );
    }

    #[test]
    fn a_capital_drawdown_collapses_capacity_headroom() {
        // The budget scales with current capital, so holding the book fixed and
        // depleting capital eats the free headroom — the structural channel by which
        // a catastrophe hardens an exposed syndicate. Insolvency leaves none at all.
        let model = CatModel {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0 / (LLOYDS_UPLIFT * 0.5),
            line_fraction: 0.5,
            tail_trials: 4_000,
        };
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 40.0)],
        };
        let headroom_at = |capital: f64| {
            let mut rng = Rng::seeded(11);
            policy.capacity_headroom(&Syndicate::with_capital(capital), &book, &model, &mut rng)
        };

        let healthy = headroom_at(100.0);
        let depleted = headroom_at(50.0);
        let insolvent = headroom_at(0.0);

        assert!(
            healthy > depleted,
            "a drawdown must shrink headroom: {healthy} !> {depleted}"
        );
        assert!(
            depleted > insolvent,
            "deeper depletion shrinks it further: {depleted} !> {insolvent}"
        );
        assert_eq!(
            insolvent, 0.0,
            "an insolvent syndicate has no capacity headroom"
        );
    }

    fn offer(id: usize, quote: f64, share: f64) -> SubscriptionOffer {
        SubscriptionOffer {
            syndicate: SyndicateId(id),
            quote,
            reservation_price: quote,
            decision: UnderwritingDecision::Accept,
            offered_share: share,
        }
    }

    #[test]
    fn a_panel_filled_up_to_rounding_takes_no_dust_line_from_the_next_follower() {
        // Ten lines of 0.1 sum to 0.9999999999999999 in floating point. The layer
        // is full: an eleventh follower writes nothing, not a line of 1e-16. A
        // dust line is no business, but a book of them needs no capital, and
        // the year-end release would return everything the syndicate holds.
        let lead = offer(0, 100.0, 0.1);
        let followers: Vec<SubscriptionOffer> = (1..=10).map(|id| offer(id, 100.0, 0.1)).collect();
        let panel = form_panel(lead, &followers);
        assert_eq!(panel.entries.len(), 10, "{:?}", panel.entries);
        assert!(panel.entries.iter().all(|e| e.share > 1e-9));
    }

    #[test]
    fn a_follower_subscribes_to_the_firm_order_only_at_or_below_it() {
        // The lead's quote is the layer's firm order — the single price the insured
        // pays. A follower subscribes when its anchored quote sits at or below that
        // firm order (it will write at the lead's terms); a follower whose anchored
        // quote exceeds the firm order will not write that cheap, and drops off.
        let lead = offer(0, 100.0, 0.3); // firm order = 100
        let followers = [
            offer(1, 90.0, 0.3),  // below firm order → subscribes
            offer(2, 100.0, 0.2), // exactly at firm order → subscribes
            offer(3, 110.0, 0.3), // above firm order → does not subscribe
        ];

        let panel = form_panel(lead, &followers);
        let members: Vec<usize> = panel.entries.iter().map(|e| e.syndicate.0).collect();

        assert_eq!(
            members,
            vec![0, 1, 2],
            "only the lead and the at/below-firm followers subscribe"
        );
    }

    #[test]
    fn the_acceptance_threshold_falls_with_the_herding_weight_and_never_below_zero() {
        // The reservation price a follower will write at: its own price at w = 0
        // (strict independent underwriting), monotonically lower as the weight
        // rises, and bounded by the calibration constant at full weight.
        let own = 100.0;
        assert!(
            (acceptance_threshold(own, 0.0, HERDING_CONCESSION) - own).abs() < 1e-12,
            "w = 0 is the syndicate's own view"
        );
        assert!(
            acceptance_threshold(own, 0.7, HERDING_CONCESSION)
                < acceptance_threshold(own, 0.2, HERDING_CONCESSION),
            "a heavier weight concedes further"
        );
        let full = acceptance_threshold(own, 1.0, HERDING_CONCESSION);
        assert!(
            (full - own * (1.0 - HERDING_CONCESSION)).abs() < 1e-12,
            "the concession is capped by the constant, got {full}"
        );
        assert!(
            full > 0.0 && full < own,
            "even a fully herded follower has a floor under it"
        );
        assert_eq!(
            acceptance_threshold(own, 1.0, 5.0),
            0.0,
            "the threshold never goes negative"
        );
    }

    #[test]
    fn a_mispricing_lead_propagates_its_price_to_the_followers_that_herd() {
        // The propagation path (P3). The lead underprices — its firm order is 80
        // where the followers' own technical view is 100. Independent followers
        // will not write it: the layer is left short at the lead's own share.
        // Followers that herd take the lead's terms, so the layer fills at a price
        // their own view says is unprofitable, and the panel's implied loss ratio is
        // worse than their own prices would have carried.
        let expected_loss = 90.0; // what the layer actually costs
        let firm_order = 80.0; // the lead's mispriced terms
        let own_price = 100.0; // what the followers would have charged
        let lead = offer(0, firm_order, 0.4);
        let follower = |id: usize, w: f64| SubscriptionOffer {
            syndicate: SyndicateId(id),
            quote: anchored_quote(own_price, firm_order, w),
            reservation_price: acceptance_threshold(own_price, w, HERDING_CONCESSION),
            decision: UnderwritingDecision::Accept,
            offered_share: 0.3,
        };

        let independent = form_panel(lead, &[follower(1, 0.0), follower(2, 0.0)]);
        assert_eq!(
            independent.placed_portion(),
            0.4,
            "nobody follows a mispricing lead on its own terms"
        );

        let herded = form_panel(lead, &[follower(1, 1.0), follower(2, 1.0)]);
        assert!(
            (herded.placed_portion() - 1.0).abs() < 1e-9,
            "the herded panel fills the layer at the lead's price"
        );

        // The followers wrote 0.6 of the layer at 80 where their own view said 100:
        // the lead's error is now on their books.
        let followed_share: f64 = herded
            .entries
            .iter()
            .filter(|e| e.syndicate.0 != 0)
            .map(|e| e.share)
            .sum();
        assert!(
            (followed_share - 0.6).abs() < 1e-9,
            "the followers carry 0.6 of the layer, got {followed_share}"
        );
        let booked = followed_share * firm_order;
        let own_view = followed_share * own_price;
        assert!(
            booked < own_view,
            "the followers booked {booked} against their own view of {own_view}"
        );
        assert!(
            followed_share * expected_loss / booked > followed_share * expected_loss / own_view,
            "the herded panel's loss ratio is worse than the followers' own prices implied"
        );
        assert!(
            followed_share * expected_loss / booked > 1.0,
            "and it is a loss-making book by their own reckoning"
        );
    }

    #[test]
    fn herding_lets_a_follower_subscribe_to_a_firm_order_below_its_own_price() {
        // The causal core of P3: the herding weight moves the follower's ACCEPTANCE
        // THRESHOLD — how far below its own technical view it will write at a
        // reputable lead's terms — not a quote that is then discarded. Same own
        // price, same firm order: the independent follower declines, the herded one
        // subscribes. Forcing w to zero must break this test.
        let own_price = 110.0; // the follower prices the risk above the lead
        // The firm order sits exactly at what a follower of weight 0.8 would accept
        // — above what an independent follower will write at, whatever the
        // calibration constant.
        let firm_order = acceptance_threshold(own_price, 0.8, HERDING_CONCESSION);

        let independent = SubscriptionOffer {
            syndicate: SyndicateId(1),
            quote: own_price,
            reservation_price: acceptance_threshold(own_price, 0.0, HERDING_CONCESSION),
            decision: UnderwritingDecision::Accept,
            offered_share: 0.4,
        };
        let herded = SubscriptionOffer {
            syndicate: SyndicateId(2),
            quote: own_price,
            reservation_price: acceptance_threshold(own_price, 0.8, HERDING_CONCESSION),
            decision: UnderwritingDecision::Accept,
            offered_share: 0.4,
        };
        let lead = offer(0, firm_order, 0.3);

        let alone = form_panel(lead, &[independent]);
        assert_eq!(
            alone
                .entries
                .iter()
                .map(|e| e.syndicate.0)
                .collect::<Vec<_>>(),
            vec![0],
            "an independent follower will not write below its own technical view"
        );

        let followed = form_panel(lead, &[herded]);
        assert_eq!(
            followed
                .entries
                .iter()
                .map(|e| e.syndicate.0)
                .collect::<Vec<_>>(),
            vec![0, 2],
            "a herded follower concedes on price and subscribes to the lead's terms"
        );
    }

    #[test]
    fn a_follower_declining_on_exposure_never_subscribes_however_cheap_the_firm_order() {
        // Herding moves price, never capacity discipline: a follower whose own
        // exposure limits decline the risk drops off the panel even though its
        // anchored quote sits comfortably below the firm order.
        let lead = offer(0, 100.0, 0.4);
        let declined = SubscriptionOffer {
            syndicate: SyndicateId(1),
            quote: 50.0, // far below the firm order — would subscribe on price alone
            reservation_price: 50.0,
            decision: UnderwritingDecision::Decline(DeclineReason::CatAggregate),
            offered_share: 0.4,
        };

        let panel = form_panel(lead, &[declined]);
        let members: Vec<usize> = panel.entries.iter().map(|e| e.syndicate.0).collect();
        assert_eq!(
            members,
            vec![0],
            "the capacity-declined follower stays off the panel"
        );
    }

    #[test]
    fn a_lead_writes_a_larger_line_than_its_followers_and_never_more_than_the_layer() {
        let follower = 0.10;
        let lead = lead_line(follower);
        assert!(
            lead > follower,
            "the lead takes the larger share: {lead} vs {follower}"
        );
        assert!(
            (lead - follower * LEAD_LINE_MULTIPLE).abs() < 1e-12,
            "the lead line is the multiple of the syndicate's own line, got {lead}"
        );
        assert_eq!(lead_line(0.8), 1.0, "no line exceeds the whole layer");
    }

    #[test]
    fn capacity_first_fill_caps_the_panel_at_the_full_layer() {
        // Offers fill the layer in order; the share that completes the layer is
        // trimmed to fit exactly, and willing offers beyond a full layer are not
        // needed. The placed portion never exceeds the whole layer.
        let lead = offer(0, 100.0, 0.5);
        let followers = [
            offer(1, 100.0, 0.4), // takes 0.4 → running total 0.9
            offer(2, 100.0, 0.3), // only 0.1 left → trimmed to 0.1, total 1.0
            offer(3, 100.0, 0.3), // layer already full → unused
        ];

        let panel = form_panel(lead, &followers);
        assert!(
            (panel.placed_portion() - 1.0).abs() < 1e-9,
            "a full layer places exactly 1.0"
        );
        let ids: Vec<usize> = panel.entries.iter().map(|e| e.syndicate.0).collect();
        assert_eq!(
            ids,
            vec![0, 1, 2],
            "the surplus offer (3) is dropped once the layer fills"
        );
        let shares: Vec<f64> = panel.entries.iter().map(|e| e.share).collect();
        assert!(
            (shares[2] - 0.1).abs() < 1e-9,
            "the completing share is trimmed to 0.1, got {}",
            shares[2]
        );
    }

    #[test]
    fn a_layer_with_insufficient_willing_capacity_is_left_partially_placed() {
        // When the willing subscribers cannot fill the layer, it is partially placed
        // — the panel's placed portion falls short of 1.0 and the insured carries the
        // gap (restructure or retain).
        let lead = offer(0, 100.0, 0.3);
        let followers = [
            offer(1, 100.0, 0.2),
            offer(2, 130.0, 0.4), // above firm order → does not subscribe, so capacity is short
        ];

        let panel = form_panel(lead, &followers);
        assert!(
            (panel.placed_portion() - 0.5).abs() < 1e-9,
            "only 0.3 + 0.2 places, got {}",
            panel.placed_portion()
        );
        assert!(
            panel.placed_portion() < 1.0,
            "the layer is left partially placed"
        );
    }

    #[test]
    fn a_profitable_well_capitalised_year_distributes_a_fraction_of_the_profit() {
        // Year-end distribution releases the genome payout fraction of the year's
        // underwriting profit to capital providers — the only thing that stops
        // capital accumulating without bound and lets the market re-soften.
        let params = DistributionParams {
            payout_fraction: 0.6,
            release_level: 1.0,
        };
        let released = distribution(1_000.0, 200.0, 100.0, &params);
        assert!(
            (released - 120.0).abs() < 1e-9,
            "0.6 × 200 profit = 120, got {released}"
        );
    }

    #[test]
    fn distributions_are_suppressed_in_loss_years() {
        // A loss year releases nothing — there is no profit to distribute, and the
        // capital must absorb the loss, not be paid out.
        let params = DistributionParams {
            payout_fraction: 0.6,
            release_level: 1.0,
        };
        assert_eq!(
            distribution(1_000.0, -50.0, 100.0, &params),
            0.0,
            "a loss year distributes nothing"
        );
        assert_eq!(
            distribution(1_000.0, 0.0, 100.0, &params),
            0.0,
            "a break-even year distributes nothing"
        );
    }

    #[test]
    fn distributions_are_suppressed_below_the_capital_requirement_and_allowed_above_it() {
        // The floor is the syndicate's own capital requirement on its book, not a
        // fixed amount: the same capital and the same profitable year distribute
        // against a light book and are held back against a heavy one, which an
        // impaired syndicate rebuilds before it pays anything out.
        let params = DistributionParams {
            payout_fraction: 0.6,
            release_level: 1.0,
        };
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.5,
            line_fraction: 1.0,
            tail_trials: 2_000,
        };
        let capital = 300.0;
        let light = policy.capital_requirement(100.0); // 1.35 × 1.5 × 100 = 202.5
        let heavy = policy.capital_requirement(200.0); // 405, above the capital
        assert!(
            distribution(capital, 50.0, light, &params) > 0.0,
            "above the requirement, profit is released"
        );
        assert_eq!(
            distribution(capital, 50.0, heavy, &params),
            0.0,
            "below the requirement, profit is retained to rebuild"
        );
    }

    #[test]
    fn a_distribution_never_drives_capital_below_the_capital_requirement() {
        // A thin-but-solvent syndicate with a big nominal profit only releases down
        // to its requirement — 100% of it, as at Lloyd's coming-into-line test.
        let params = DistributionParams {
            payout_fraction: 0.9,
            release_level: 1.0,
        };
        let requirement = 100.0;
        // 0.9 × 500 = 450 desired, but only 120 − 100 = 20 sits above the requirement.
        let released = distribution(120.0, 500.0, requirement, &params);
        assert!(
            (released - 20.0).abs() < 1e-9,
            "capped at the capital above the requirement, got {released}"
        );
        assert!(
            120.0 - released >= requirement,
            "capital never falls below the requirement"
        );
    }

    #[test]
    fn a_syndicate_above_its_release_level_releases_exactly_the_excess_and_one_at_or_below_it_nothing()
     {
        // The release caps the capital a syndicate keeps against its book: at
        // year-end it returns whatever sits above its release level × what its
        // book needs, and nothing when it holds no more than that.
        let params = DistributionParams {
            payout_fraction: 0.5,
            release_level: 1.2,
        };
        let needs = 100.0;
        assert!((release(150.0, needs, &params) - 30.0).abs() < 1e-9);
        assert_eq!(release(120.0, needs, &params), 0.0, "at the level");
        assert_eq!(release(110.0, needs, &params), 0.0, "below the level");
    }

    #[test]
    fn neither_the_distribution_nor_the_release_takes_capital_below_what_the_book_needs() {
        // What the book needs here is its largest line over its line fraction,
        // well above its requirement: a floor on the requirement alone would pay
        // out the capital the per-risk limit needs to renew that line.
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0,
            line_fraction: 0.5,
            tail_trials: 240,
        };
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 100.0)],
        };
        let sample = TailSample::draw(&no_cat(), &book.zones(), 240, &mut Rng::seeded(3));
        let requirement = policy.capital_requirement_from(&book, &sample, None);
        let needs = policy.what_the_book_needs_from(&book, &sample, None);
        assert!(needs > requirement && (needs - 200.0).abs() < 1e-9);

        let params = DistributionParams {
            payout_fraction: 1.0,
            release_level: 1.0,
        };
        // A large profit and capital just above the need: everything above it
        // goes, as distribution first, and nothing below it.
        let paid = year_end_payout(260.0, &[500.0], needs, &params);
        assert!((paid.distributed - 60.0).abs() < 1e-9, "{paid:?}");
        assert_eq!(paid.released, 0.0, "nothing is left above the level");
        // A loss year: nothing to distribute, and the release alone stops at
        // the level.
        let paid = year_end_payout(260.0, &[-10.0], needs, &params);
        assert_eq!(paid.distributed, 0.0);
        assert!((paid.released - 60.0).abs() < 1e-9, "{paid:?}");
        // Below the need: neither pays.
        let paid = year_end_payout(150.0, &[500.0], needs, &params);
        assert_eq!((paid.distributed, paid.released), (0.0, 0.0));
    }

    #[test]
    fn a_syndicate_whose_book_needs_nothing_pays_nothing_out() {
        // A syndicate that wrote nothing this year has a book that needs no
        // capital. Releasing its level × nothing, or distributing a closed
        // year's profit down to a floor of nothing, would put it on the zero
        // floor, which is runoff: exit by a payout rule, where the design has
        // exit emerge from writing less. It keeps its capital to write next year.
        let params = DistributionParams {
            payout_fraction: 0.5,
            release_level: 1.2,
        };
        let paid = year_end_payout(500.0, &[], 0.0, &params);
        assert_eq!(paid.released, 0.0);
        let paid = year_end_payout(0.5, &[2.0], 0.0, &params);
        assert_eq!((paid.distributed, paid.released), (0.0, 0.0));
    }

    #[test]
    fn the_release_comes_after_the_distribution_and_returns_what_is_left_above_the_level() {
        let params = DistributionParams {
            payout_fraction: 0.5,
            release_level: 1.2,
        };
        // 0.5 × 40 = 20 distributed from 200, leaving 180; the level holds
        // 1.2 × 100 = 120, so 60 is released.
        let paid = year_end_payout(200.0, &[40.0], 100.0, &params);
        assert!((paid.distributed - 20.0).abs() < 1e-9, "{paid:?}");
        assert!((paid.released - 60.0).abs() < 1e-9, "{paid:?}");
    }

    // --- Capital lifecycle: endogenous entry (P6) ----------------------------

    #[test]
    fn no_capital_commits_at_or_below_the_hurdle_and_supply_rises_with_the_return() {
        // P6: entry responds to the market's own observable return along a RISING
        // supply curve — the easiest capital deploys first and the marginal unit
        // demands a progressively higher return. Below the hurdle nothing forms.
        let supply = CapitalSupply {
            hurdle_spread: 0.08,
            marginal_return_slope: 0.0002,
            formation_lag: 2,
            entrant_capital: 500.0,
            population: GenomePopulation::new(test_genome(0.5), 0.2),
            inheritance: None,
        };

        assert_eq!(
            committed_capital(0.02, &supply),
            0.0,
            "a return below the hurdle attracts no capital"
        );
        assert_eq!(
            committed_capital(0.08, &supply),
            0.0,
            "at the hurdle the marginal unit is indifferent"
        );

        let modest = committed_capital(0.10, &supply);
        let rich = committed_capital(0.16, &supply);
        assert!(
            modest > 0.0,
            "a return above the hurdle attracts capital, got {modest}"
        );
        assert!(
            rich > modest,
            "more attractive returns pull in more capital: {rich} !> {modest}"
        );

        // Rising curve: the marginal unit of the larger commitment demands a
        // strictly higher return than the marginal unit of the smaller one.
        let marginal = |q: f64| supply.hurdle_spread + supply.marginal_return_slope * q;
        assert!(marginal(rich) > marginal(modest), "the supply curve rises");
    }

    // --- The annual market engine -------------------------------------------

    fn test_genome(appetite: f64) -> SyndicateGenome {
        SyndicateGenome {
            cat_model: CatModel {
                annual_frequency: 0.5,
                min_damage_fraction: 0.05,
                tail_alpha: 1.5,
            },
            exposure: ExposurePolicy {
                return_period: 200.0,
                buffer: 1.0 / (LLOYDS_UPLIFT * 0.6),
                line_fraction: 0.4,
                tail_trials: 120,
            },
            pricing: PricingParams {
                hurdle_rate: 0.1,
                credibility_k: 50.0,
                target_loss_ratio: 0.6,
                return_period: 200.0,
                tail_trials: 120,
            },
            avt: AvtParams {
                headroom_responsiveness: 0.3,
                feedback_responsiveness: 0.4,
                share_appetite: appetite,
            },
            distribution: DistributionParams {
                payout_fraction: 0.5,
                // The fixtures never release: their syndicates hold capital far
                // above their small books, and the tests built on them read
                // other mechanisms. The release is read on the reference market.
                release_level: f64::INFINITY,
            },
            herding_susceptibility: 0.5,
            // A follower line; the lead writes twice it (`lead_line`), so the
            // fixture's three-member shortlist fills a layer exactly.
            target_line: 0.25,
            reserving_bias: 0.0,
        }
    }

    #[test]
    fn a_zero_spread_insured_population_draws_a_cohort_of_identical_insureds() {
        // The homogeneous case is the zero of the knob: every insured carries the
        // population means and a loss-proneness of exactly 1 (the market peril).
        let population = InsuredPopulation::homogeneous(100.0, 2.0);
        let mut rng = Rng::seeded(1);
        let cohort = population.cohort(6, Territory(1), 3, &mut rng);

        assert_eq!(cohort.len(), 6);
        for insured in &cohort {
            assert_eq!(insured.asset.sum_insured, 100.0);
            assert_eq!(insured.asset.loss_proneness, 1.0);
            assert_eq!(insured.risk_aversion, 2.0);
            assert_eq!(insured.asset.territory, Territory(1));
        }
        // Brokers still rotate across the cohort, as they always did.
        assert_eq!(cohort[0].broker, BrokerId(0));
        assert_eq!(cohort[1].broker, BrokerId(1));
        assert_eq!(cohort[3].broker, BrokerId(0));
    }

    #[test]
    fn a_spread_insured_population_disperses_size_proneness_and_risk_aversion_about_the_mean() {
        // The spread scatters the population around an unchanged average: the
        // market attritional peril stays the population mean loss-proneness, and
        // the mean sum insured and risk aversion are what they were.
        let population = InsuredPopulation::homogeneous(100.0, 2.0).dispersed(0.4, 5);
        let mut rng = Rng::seeded(population.seed);
        let cohort = population.cohort(4_000, Territory(0), 3, &mut rng);

        let mean = |f: &dyn Fn(&MarketInsured) -> f64| {
            cohort.iter().map(f).sum::<f64>() / cohort.len() as f64
        };
        let mean_si = mean(&|i| i.asset.sum_insured);
        let mean_proneness = mean(&|i| i.asset.loss_proneness);
        let mean_aversion = mean(&|i| i.risk_aversion);
        assert!((mean_si - 100.0).abs() < 1e-9, "mean sum insured {mean_si}");
        assert!(
            (mean_proneness - 1.0).abs() < 1e-9,
            "mean loss-proneness {mean_proneness}"
        );
        assert!(
            (mean_aversion - 2.0).abs() < 1e-9,
            "mean risk aversion {mean_aversion}"
        );

        // And they genuinely differ: the dispersion spans the spread's half-width
        // on each dimension, and no two insureds are carbon copies.
        let min_p = cohort
            .iter()
            .map(|i| i.asset.loss_proneness)
            .fold(f64::MAX, f64::min);
        let max_p = cohort
            .iter()
            .map(|i| i.asset.loss_proneness)
            .fold(0.0, f64::max);
        assert!(min_p > 0.6 - 1e-9 && min_p < 0.65, "min proneness {min_p}");
        assert!(max_p < 1.4 + 1e-9 && max_p > 1.35, "max proneness {max_p}");
        let min_si = cohort
            .iter()
            .map(|i| i.asset.sum_insured)
            .fold(f64::MAX, f64::min);
        let max_si = cohort
            .iter()
            .map(|i| i.asset.sum_insured)
            .fold(0.0, f64::max);
        assert!(
            min_si >= 60.0 && max_si <= 140.0,
            "sum insured range {min_si}..{max_si}"
        );
        assert!(
            max_si - min_si > 60.0,
            "sum insured barely dispersed: {min_si}..{max_si}"
        );
        // Risk aversion stays above 1: an insured whose WTP fell below its own
        // expected loss would never buy cover at any price.
        assert!(
            cohort.iter().all(|i| i.risk_aversion > 1.0),
            "an insured priced itself out of the market"
        );
    }

    #[test]
    fn nothing_in_the_pricing_or_placement_path_reads_an_assets_true_loss_proneness() {
        // Loss-proneness is substrate truth. Two markets whose insureds are
        // identical in every OBSERVABLE respect — same sizes, same risk aversions,
        // same brokers, same syndicates, same seed — but whose hazards are pinned
        // in one and scattered wide in the other must quote and place the first
        // year identically. Any leak of the truth into pricing, the demand side,
        // or the exposure assessment would move the rate index.
        let base = InsuredPopulation::homogeneous(100.0, 2.0).dispersed(0.4, 11);
        let pinned = InsuredPopulation {
            hazard_spread: 0.0,
            ..base
        };
        let scattered = InsuredPopulation {
            hazard_spread: 0.9,
            ..base
        };

        let year_of = |population| {
            demonstration_market(4)
                .with_insured_population(population)
                .step_year()
        };
        let a = year_of(pinned);
        let b = year_of(scattered);

        // The whole placement readout is bit-identical: same layers bound, same
        // panels, same placed portions, same price relative to technical.
        assert_eq!(a.placements, b.placements);
        assert_eq!(a.mean_panel_size, b.mean_panel_size);
        assert_eq!(a.mean_placed_portion, b.mean_placed_portion);
        assert_eq!(a.rate_index, b.rate_index);
        assert_eq!(a.premium_net_of_expenses, b.premium_net_of_expenses);

        // But the hazard is genuinely live in the substrate: the SAME year's
        // losses differ, because the risks differ.
        assert_ne!(a.gross_incurred_losses, b.gross_incurred_losses);
    }

    /// The reference market's true catastrophe process, read on its own over the
    /// cycle panel: per seed, the year's ground-up catastrophe loss over the
    /// cohort's TIV for `CYCLE_YEARS` years, as `(mean, sample std / mean)`.
    fn true_cat_process_over_the_panel() -> Vec<(f64, f64)> {
        CYCLE_SEEDS
            .iter()
            .map(|&seed| {
                let market = demonstration_market(seed);
                let mut rng = Rng::seeded(seed);
                let tiv: f64 = market.insureds().map(|i| i.asset.sum_insured).sum();
                let years: Vec<f64> = (0..CYCLE_YEARS)
                    .map(|_| {
                        market
                            .territories
                            .iter()
                            .map(|tm| {
                                let assets: Vec<Asset> =
                                    tm.insureds.iter().map(|i| i.asset).collect();
                                territory_catastrophe_loss(
                                    &assets,
                                    &tm.peril.annual_events(&mut rng),
                                )
                            })
                            .sum::<f64>()
                            / tiv
                    })
                    .collect();
                let mean = years.iter().sum::<f64>() / years.len() as f64;
                let var = years.iter().map(|y| (y - mean).powi(2)).sum::<f64>()
                    / (years.len() - 1) as f64;
                (mean, var.sqrt() / mean)
            })
            .collect()
    }

    #[test]
    fn the_reference_markets_true_cat_process_reads_inside_c1s_band_and_c2s_line() {
        // C1 (0.1–1.0% of TIV a year, §6's Florida and Texas loss costs) and C2
        // (the year's catastrophe loss, std / mean, 0.63–1.26) read on the truth
        // itself, ground-up, before any cover: the hazard the market prices.
        let panel = true_cat_process_over_the_panel();
        let n = panel.len() as f64;
        let c1 = panel.iter().map(|(m, _)| m).sum::<f64>() / n;
        let c2 = panel.iter().map(|(_, cv)| cv).sum::<f64>() / n;
        assert!(
            (0.001..=0.01).contains(&c1),
            "the true cat process puts {c1:.4} of TIV into catastrophe loss a year, outside C1's 0.1–1.0%"
        );
        assert!(
            (0.63..=1.26).contains(&c2),
            "the year's catastrophe loss spreads {c2:.3} over its mean, outside C2's 0.63–1.26"
        );
    }

    #[test]
    fn the_reference_markets_belief_centre_is_its_true_cat_process() {
        // A calibrated population stays calibrated when the hazard moves: the
        // genome's cat model, which founders, entrants and the belief variants
        // all centre on, is every territory's true process.
        let centre = demonstration_genome().cat_model;
        let market = demonstration_market(5);
        for tm in &market.territories {
            assert_eq!(
                (
                    centre.annual_frequency,
                    centre.min_damage_fraction,
                    centre.tail_alpha
                ),
                (
                    tm.peril.annual_frequency,
                    tm.peril.min_damage_fraction,
                    tm.peril.tail_alpha
                ),
                "the belief centre is off the truth in territory {:?}",
                tm.territory
            );
        }
    }

    #[test]
    fn the_reference_markets_expenses_are_the_property_classs_and_pricing_loads_exactly_them() {
        // §6: Lloyd's property class spends 26–34% of gross premiums earned on
        // expenses. The technical price's target loss ratio plays the role of
        // one minus the expense ratio (`actuarial_technical_price`), so the
        // central genome's sits there: the actuarial price funds the expenses,
        // and the cost-of-capital loading is the margin over them.
        let market = demonstration_market(5);
        assert!(
            (0.26..=0.34).contains(&market.expense_ratio),
            "expense ratio {} outside the property class's 26–34%",
            market.expense_ratio
        );
        let target = demonstration_genome().pricing.target_loss_ratio;
        assert!(
            (target - (1.0 - market.expense_ratio)).abs() < 1e-12,
            "target loss ratio {target} is not one minus the expense ratio {}",
            market.expense_ratio
        );
    }

    #[test]
    fn the_reference_market_offers_a_dispersed_population_of_risks() {
        // The reference market's thirty insureds are not carbon copies: they
        // differ in the size of the asset, in the asset's own loss-proneness, and
        // in what they will pay — around the population averages.
        let market = demonstration_market(3);
        let insureds: Vec<MarketInsured> = market.insureds().copied().collect();
        assert_eq!(insureds.len(), 30);

        let spread_of = |f: &dyn Fn(&MarketInsured) -> f64| {
            let values: Vec<f64> = insureds.iter().map(f).collect();
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            let min = values.iter().cloned().fold(f64::MAX, f64::min);
            let max = values.iter().cloned().fold(f64::MIN, f64::max);
            (mean, min, max)
        };
        let (mean_si, min_si, max_si) = spread_of(&|i| i.asset.sum_insured);
        assert!(
            (mean_si - 100.0).abs() < 1e-9,
            "mean sum insured {mean_si} drifted off the population average"
        );
        assert!(
            max_si / min_si > 1.5,
            "sum insured barely dispersed: {min_si}..{max_si}"
        );
        let (mean_p, min_p, max_p) = spread_of(&|i| i.asset.loss_proneness);
        assert!(
            (mean_p - 1.0).abs() < 1e-9,
            "mean loss-proneness {mean_p} drifted off the market peril"
        );
        assert!(
            max_p / min_p > 1.5,
            "loss-proneness barely dispersed: {min_p}..{max_p}"
        );
        let (mean_ra, min_ra, max_ra) = spread_of(&|i| i.risk_aversion);
        assert!((mean_ra - 2.0).abs() < 1e-9, "mean risk aversion {mean_ra}");
        assert!(
            max_ra > min_ra && min_ra > 1.0,
            "risk aversion range {min_ra}..{max_ra}"
        );

        // And the zero of the knob is exactly the market as it was: a cohort of
        // carbon copies on the population averages, every asset of average hazard.
        let homogeneous = demonstration_market(3).with_insured_population(
            InsuredPopulation::homogeneous(MEAN_SUM_INSURED, MEAN_RISK_AVERSION),
        );
        for insured in homogeneous.insureds() {
            assert_eq!(insured.asset.sum_insured, 100.0);
            assert_eq!(insured.asset.loss_proneness, 1.0);
            assert_eq!(insured.risk_aversion, 2.0);
        }
    }

    #[test]
    fn dispersed_sums_insured_still_build_towers_that_place_and_bind() {
        // The tower's bands are derived from the asset's own sum insured, so
        // varying sizes flow straight into attachments, limits and line sizes.
        //
        // What holds on every run: each asset's two bands split its own sum
        // insured, so no year offers or binds more limit than the cohort insures,
        // and no year binds more than two bands per insured; a layer that binds
        // carries a panel and a real fraction of its limit. Whether the market
        // goes on placing and stays solvent for decades is the market's doing,
        // not the tower's, and is not asserted here.
        let mut market = demonstration_market(9);
        let sums: Vec<f64> = market
            .insureds()
            .map(|insured| insured.asset.sum_insured)
            .collect();
        assert!(
            sums.iter().any(|&s| s != sums[0]),
            "the cohort's sums insured are dispersed"
        );
        let tiv: f64 = sums.iter().sum();
        let reports = market.run(60);
        assert!(
            reports.iter().any(|r| r.placements > 0),
            "the market binds some layer over the run"
        );
        for report in &reports {
            let year = report.year;
            assert!(
                (report.tiv - tiv).abs() <= 1e-9 * tiv,
                "year {year}: the cohort insures {tiv}, reported {}",
                report.tiv
            );
            assert!(
                report.limit_bound <= report.limit_offered + 1e-9 * tiv
                    && report.limit_offered <= tiv * (1.0 + 1e-9),
                "year {year}: bound {} ≤ offered {} ≤ insured {tiv}",
                report.limit_bound,
                report.limit_offered
            );
            assert!(
                report.placements <= 2 * sums.len(),
                "year {year}: {} bands bound on a cohort of {} two-band towers",
                report.placements,
                sums.len()
            );
            if report.placements > 0 {
                assert!(
                    report.mean_placed_portion > 0.0 && report.mean_placed_portion <= 1.0 + 1e-9,
                    "year {year} placed portion {} out of bounds",
                    report.mean_placed_portion
                );
                assert!(
                    report.mean_panel_size >= 1.0,
                    "year {year} bound a layer with no panel"
                );
            }
            assert!(report.premium_net_of_expenses.is_finite());
            assert!(report.mean_headroom >= 0.0 && report.mean_headroom.is_finite());
        }
    }

    #[test]
    fn the_insured_population_spreads_realised_burning_costs_wide_enough_to_rate_on() {
        // What the dispersion is FOR: over a long run the risks in the market must
        // separate into chronic loss-generators and benign ones, or experience
        // rating (P9) has only sampling noise to find. Read on the burning cost
        // each insured actually realises, per unit of sum insured, so the reading
        // is the hazard and not the size of the asset.
        let market = demonstration_market(31);
        let peril = market.attritional_peril();
        let mut rng = Rng::seeded(4);
        let years = 400;
        let mut costs: Vec<f64> = market
            .insureds()
            .map(|insured| {
                let realised: f64 = (0..years)
                    .map(|_| peril.strike(&insured.asset, &mut rng))
                    .sum();
                realised / (years as f64 * insured.asset.sum_insured)
            })
            .collect();
        costs.sort_by(|a, b| a.partial_cmp(b).unwrap());

        // The population still averages the market peril: 0.25 x 0.06 = 0.015 of
        // sum insured a year.
        let mean = costs.iter().sum::<f64>() / costs.len() as f64;
        assert!(
            (mean - 0.015).abs() < 0.002,
            "population burning cost {mean} off the market peril"
        );
        // And the worst risks are chronically worse than the best: the top of the
        // population burns a clear multiple of the bottom, a difference no volume
        // of quoting noise would produce.
        let worst = costs[costs.len() - 3];
        let best = costs[2];
        assert!(
            worst / best > 1.5,
            "burning costs barely separate: {best} .. {worst}"
        );
    }

    #[test]
    fn every_risk_accumulates_one_exposure_year_of_loss_record_per_year_cover_or_not() {
        // The exact substrate half of the slow loss-record test below, kept in
        // the fast lane so it blocks: a fresh market has rated nothing, and
        // every risk's record grows by one exposure-year each year, whether or
        // not it bought cover — the asset burns either way.
        let mut market = demonstration_market(7);
        for insured in market.insureds() {
            assert_eq!(insured.loss_record, LossRecord::UNRATED);
        }
        let years = 5;
        market.run(years);
        for insured in market.insureds() {
            assert_eq!(
                insured.loss_record.years(),
                years as f64,
                "every risk has a full record of exposure-years"
            );
        }
    }

    /// Reads P9.3 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_the_broker_presented_loss_record_accumulates_with_the_risk_across_the_years() {
        // The loss record is a property of the RISK and travels with it: every
        // insured in the market accumulates one, year after year, whether or not
        // it bought cover that year — the asset burns either way, and that is what
        // the broker puts in front of the market next renewal.
        let mut market = demonstration_market(7);
        for insured in market.insureds() {
            assert_eq!(
                insured.loss_record,
                LossRecord::UNRATED,
                "a fresh market has never seen any of its risks"
            );
        }

        let years = 80;
        market.run(years);
        let insureds: Vec<MarketInsured> = market.insureds().copied().collect();
        let mut reader = Reader::new(
            "P9.3",
            "slow_the_broker_presented_loss_record_accumulates_with_the_risk_across_the_years",
            Rule::TestLine,
            &[7],
            years,
            "the most loss-prone third's mean relativity over the most benign third's",
        )
        .exploration();
        let full_records = insureds
            .iter()
            .filter(|i| i.loss_record.years() == years as f64)
            .count();
        let full = reader.check(
            format!(
                "every risk carries a full record of exposure-years: {full_records} of {}",
                insureds.len()
            ),
            full_records == insureds.len(),
        );
        for insured in &insureds {
            assert!(insured.loss_record.relativity() > 0.0);
        }

        // And the record is the OBSERVABLE TRACE of the hazard beneath it: sorted
        // on the substrate's true loss-proneness, the most loss-prone third of the
        // population carries a visibly heavier record than the most benign third —
        // which is the whole signal experience rating has to find.
        let mut sorted = insureds.clone();
        sorted.sort_by(|a, b| {
            a.asset
                .loss_proneness
                .partial_cmp(&b.asset.loss_proneness)
                .unwrap()
        });
        let third = sorted.len() / 3;
        let mean_relativity = |slice: &[MarketInsured]| {
            slice
                .iter()
                .map(|i| i.loss_record.relativity())
                .sum::<f64>()
                / slice.len() as f64
        };
        let benign = mean_relativity(&sorted[..third]);
        let chronic = mean_relativity(&sorted[sorted.len() - third..]);
        reader.check(
            format!("chronic third {chronic:.4} > 1.2 x benign third {benign:.4}"),
            chronic > benign * 1.2,
        );
        reader.value(chronic / benign).record();
        // The record's length is exact substrate (the fast lane's
        // `every_risk_accumulates_one_exposure_year_of_loss_record_per_year_cover_or_not`):
        // a short record is a broken run, so it still fails the test.
        assert!(full, "every risk has a full record of exposure-years");
    }

    #[test]
    fn a_syndicate_earns_its_credibility_from_the_book_it_has_actually_written() {
        // The other experience channel (P4): the credibility blend is the
        // syndicate's OWN book against an industry benchmark, so the volume `n` in
        // it has to be exposure the syndicate genuinely accumulated and the
        // burning cost has to be what that book genuinely burnt. A syndicate that
        // has written nothing leans wholly on the benchmark; one that has written
        // for decades trusts itself — and two syndicates in the same market end up
        // with different `Z` because they wrote different books, not only because
        // they carry different `k`.
        let mut market = demonstration_market(5);
        let roster: Vec<SyndicateId> = (0..market.roster_size()).map(SyndicateId).collect();
        for &id in &roster {
            let fresh = market.book_experience(id);
            assert_eq!(
                fresh.volume(),
                0.0,
                "a syndicate that has written nothing has no own experience"
            );
            let blend = fresh.against(25.0);
            assert_eq!(
                blend.own_burning_cost, blend.benchmark,
                "with nothing written, own experience IS the benchmark"
            );
            assert_eq!(
                credibility(blend.volume, 50.0),
                0.0,
                "so it leans wholly on the benchmark"
            );
        }

        // One founder starts with no capital, so by construction it is never
        // capable of writing: whatever the rest of the market writes and burns,
        // none of it may reach this syndicate's experience.
        let idle = SyndicateId(0);
        market.capitals[idle.0] = Syndicate::with_capital(0.0);

        // Then, year by year, exact checks that the experience is the book's own:
        // it only accumulates, it moves only in a year the syndicate wrote
        // something, and at a COMMON k credibility ranks the roster exactly as
        // the volumes do, so two syndicates' `Z` differ because their books do.
        // Which way any book ran against the benchmark is emergent and is not
        // checked here: `a_books_credibility_follows_what_it_wrote_whatever_it_burnt`
        // checks that either way leaves the credibility where the writing put it.
        let mut previous: Vec<BookExperience> = roster
            .iter()
            .map(|&id| market.book_experience(id))
            .collect();
        let mut gained = false;
        for year in 0..25 {
            market.step_year();
            let now: Vec<BookExperience> = (0..market.roster_size())
                .map(|i| market.book_experience(SyndicateId(i)))
                .collect();
            for (i, after) in now.iter().enumerate() {
                let before = previous.get(i).copied().unwrap_or(BookExperience::NONE);
                let wrote = market.panel_share(SyndicateId(i)) > 0.0;
                assert!(
                    after.volume() >= before.volume(),
                    "year {year}: syndicate {i}'s volume fell, {} to {}",
                    before.volume(),
                    after.volume()
                );
                if !wrote {
                    assert_eq!(
                        *after, before,
                        "year {year}: syndicate {i} wrote nothing, yet its experience moved"
                    );
                }
                gained |= after.volume() > before.volume();
            }
            assert_eq!(
                now[idle.0],
                BookExperience::NONE,
                "year {year}: the founder with no capital wrote nothing, yet holds experience"
            );
            for a in &now {
                for b in &now {
                    let (za, zb) = (credibility(a.volume(), 50.0), credibility(b.volume(), 50.0));
                    // Weakly: two volumes a rounding apart can share a `Z`.
                    if a.volume() == b.volume() {
                        assert_eq!(za, zb, "year {year}: equal volumes, equal credibility");
                    } else if a.volume() < b.volume() {
                        assert!(
                            za <= zb,
                            "year {year}: credibility at a common k ranks as the volume does"
                        );
                    }
                }
            }
            previous = now;
        }
        // The run is not a broken one: a market that wrote no business in 25
        // years has nothing for the checks above to bite on.
        assert!(
            gained,
            "no syndicate wrote any attritional exposure in 25 years"
        );
    }

    #[test]
    fn a_books_credibility_follows_what_it_wrote_whatever_it_burnt() {
        // Two books write exactly the same shares; one then burns more than the
        // benchmark expected and the other less. The outcome moves the burning
        // cost each presents, on its own side of the benchmark, and leaves the
        // credibility volume, and so `Z`, exactly where the writing put it.
        let mut worse = BookExperience::NONE;
        let mut better = BookExperience::NONE;
        for book in [&mut worse, &mut better] {
            book.observe_written(0.4, 0.4 * 2.0);
            book.observe_written(0.25, 0.25 * 2.0);
        }
        worse.observe_incurred(1.6);
        better.observe_incurred(0.9);

        assert!((worse.volume() - 0.65).abs() < 1e-12);
        assert_eq!(worse.volume(), better.volume());
        assert_eq!(
            credibility(worse.volume(), 50.0),
            credibility(better.volume(), 50.0)
        );
        let (w, b) = (worse.against(25.0), better.against(25.0));
        assert!((w.own_burning_cost - 25.0 * 1.6 / 1.3).abs() < 1e-12);
        assert!((b.own_burning_cost - 25.0 * 0.9 / 1.3).abs() < 1e-12);
        assert!(w.own_burning_cost > w.benchmark && b.own_burning_cost < b.benchmark);
        assert_eq!((w.volume, b.volume), (worse.volume(), better.volume()));

        // A loss with nothing written buys no credibility and says nothing.
        let mut unwritten = BookExperience::NONE;
        unwritten.observe_incurred(3.0);
        assert_eq!(unwritten.volume(), 0.0);
        assert_eq!(unwritten.relativity(), 1.0);
    }

    #[test]
    fn a_catastrophe_year_enters_neither_the_loss_record_nor_the_attritional_burning_cost() {
        // The scope guard on both channels. A cat loss cost is model-anchored, not
        // experience-updated — a benign sample says nothing about a heavy tail — so
        // a catastrophe must leave the risk's loss record and the syndicate's own
        // attritional burning cost exactly where it found them. The market below is
        // heavily cat-exposed, and its worst years are cat years.
        let mut market = small_market(3);
        let peril = market.attritional_peril();
        // The absolute ceiling on ONE year of attritional loss for an asset: an
        // occurrence at the very top of the severity range. A catastrophe strikes
        // for a multiple of it, so a single leak would be plain.
        let ceiling =
            |insured: &MarketInsured| 2.0 * peril.mean_damage_fraction * insured.asset.sum_insured;

        let mut previous: Vec<f64> = market.insureds().map(|i| i.loss_record.losses()).collect();
        let mut cat_years = 0usize;
        for _ in 0..40 {
            let report = market.step_year();
            if report.cat_events > 0 {
                cat_years += 1;
            }
            let current: Vec<f64> = market.insureds().map(|i| i.loss_record.losses()).collect();
            for (idx, insured) in market.insureds().enumerate() {
                let added = current[idx] - previous[idx];
                assert!(
                    added <= ceiling(insured) + 1e-9,
                    "year {} put {added} on a loss record whose whole-year attritional ceiling is {}",
                    report.year,
                    ceiling(insured)
                );
            }
            previous = current;
        }
        assert!(
            cat_years > 0,
            "the fixture never produced a catastrophe to guard against"
        );

        // And on the other channel: a syndicate's own attritional burning cost stays
        // a modest multiple of the benchmark however brutal the cat years were. Had
        // a cat settlement leaked in, the relativity would be an order of magnitude
        // out — a cat loss dwarfs the attritional expectation it is divided by.
        let mut rated = 0usize;
        for id in (0..market.roster_size()).map(SyndicateId) {
            let experience = market.book_experience(id);
            if experience.volume() > 0.0 {
                rated += 1;
                assert!(
                    experience.relativity() < 2.5,
                    "syndicate {id:?} carries a burning cost {:.2}x the benchmark — a cat has leaked in",
                    experience.relativity()
                );
            }
        }
        assert!(
            rated > 0,
            "no syndicate accumulated any own experience to check"
        );
    }

    #[test]
    fn a_chronic_loss_generator_is_surcharged_past_its_willingness_to_pay_and_leaves_the_pool() {
        // P9 end to end through the market engine, with the catastrophe channel
        // removed so the reading is unambiguous: a cat-free zone, and syndicates
        // whose cat models agree there is nothing there, so the whole loss cost is
        // the attritional ELF the broker-presented loss record rates.
        //
        // Sixteen insureds, identical in every OBSERVABLE respect — same asset,
        // same size, same willingness-to-pay, same broker rotation — differing only
        // in the loss record the broker puts in front of the market. Half have burnt
        // three times the market mean for a century; half a fifth of it.
        let genome = SyndicateGenome {
            cat_model: CatModel {
                annual_frequency: 0.0,
                min_damage_fraction: 0.05,
                tail_alpha: 1.5,
            },
            ..test_genome(0.5)
        };
        let syndicates: Vec<SyndicateAgent> = (0..4)
            .map(|_| SyndicateAgent::new(5_000.0, genome))
            .collect();
        let brokers = vec![Broker::new(vec![1.0; 4], 0.85)];
        let record = |realised: f64| {
            let mut r = LossRecord::UNRATED;
            for _ in 0..100 {
                r.observe_year(realised, 1.5); // 1.5 = the market-mean expectation on a 100 asset
            }
            r
        };
        // A budget of three times expected loss: a syndicate opens each year on
        // an empty book, so its first band carries the whole 1-in-200 of one
        // risk's attritional loss in its cost-of-capital loading, and a market
        // whose budget can't pay that never writes the first band at all.
        let insureds: Vec<MarketInsured> = (0..16)
            .map(|i| MarketInsured {
                asset: Asset::new(100.0, Territory(0)),
                risk_aversion: 3.0,
                broker: BrokerId(0),
                loss_record: if i % 2 == 0 { record(4.5) } else { record(0.3) },
            })
            .collect();
        let market = || {
            Market::new(
                syndicates.clone(),
                brokers.clone(),
                vec![TerritoryMarket {
                    territory: Territory(0),
                    peril: CatastrophePeril {
                        annual_frequency: 0.0,
                        min_damage_fraction: 0.05,
                        tail_alpha: 1.5,
                    },
                    insureds: insureds.clone(),
                }],
                AttritionalPeril {
                    occurrence_probability: 0.25,
                    mean_damage_fraction: 0.06,
                },
                0.15,
                4,
                Rng::seeded(5),
            )
        };

        // Rated: the chronic half is surcharged clean past its WTP and buys nothing.
        // Rated: the chronic half is surcharged clean past what it will pay for
        // attritional cover and restructures that band away — it keeps the cat
        // layer it can still afford and retains its own attritional losses. The
        // market is left carrying the clean risks' hazard and nothing else.
        let rated = market().step_year();
        assert!(
            rated.pool_burning_cost < 0.5,
            "the pool the market took on still burns {:.2}x the market mean",
            rated.pool_burning_cost
        );

        // The control: the SAME market with credibility pinned to nothing, so no
        // record earns any weight and every risk is rated as if the market had
        // never seen it. Everybody buys everything, and the pool the market carries
        // is the whole population it was offered, chronic risks and all.
        let unrated = market().with_credibility_k(1e12).step_year();
        assert!(
            unrated.pool_burning_cost > 1.4,
            "the unrated market should carry the whole population: {:.2}",
            unrated.pool_burning_cost
        );
        assert!(
            rated.placements < unrated.placements,
            "rating bound {} bands against {} unrated — the surcharged bands never placed",
            rated.placements,
            unrated.placements
        );
    }

    #[test]
    fn the_cycle_emission_sees_a_tower_shed_a_band_without_the_risk_declining() {
        // Band-shedding is the observable P9 actually moves. A risk surcharged or
        // hard-priced past its budget sheds its worst value-for-money band and
        // keeps buying the rest, so `insured_declines` — risks that bought
        // NOTHING — can read flat while the pool has genuinely contracted.
        // `limit_bound` against `limit_offered` is what sees that.
        let population = |risk_aversion: f64| {
            InsuredPopulation::homogeneous(MEAN_SUM_INSURED, risk_aversion)
                .dispersed(INSURED_SPREAD, 11)
        };
        let mut generous = demonstration_market(11).with_insured_population(population(4.0));
        let mut squeezed = demonstration_market(11).with_insured_population(population(1.05));
        let generous = generous.step_year();
        let squeezed = squeezed.step_year();

        assert!(
            generous.limit_offered > 0.0,
            "the market offered no limit at all"
        );
        assert!(
            generous.limit_bound <= generous.limit_offered + 1e-9,
            "bound {} exceeds the {} offered",
            generous.limit_bound,
            generous.limit_offered
        );
        assert!(
            squeezed.limit_bound_share() < generous.limit_bound_share() - 1e-9,
            "a squeezed budget bound {:.3} of the limit offered against {:.3} on a generous one",
            squeezed.limit_bound_share(),
            generous.limit_bound_share()
        );
        assert!(
            squeezed.limit_bound > 0.0,
            "the squeezed market bought nothing at all — that is decline, not shedding"
        );
    }

    #[test]
    fn the_cycle_emission_reads_how_close_the_offered_tower_sits_to_what_the_pool_will_pay() {
        // Cause (1) of P9's weakness — the market running soft — is a distance,
        // and this is the instrument for it: the price of the WHOLE tower the
        // market offered, over the WTP it was offered against. Below 1.0 there is
        // slack, and a surcharge has to climb through all of it before it prices
        // anyone out; above 1.0 the tower cannot be bought whole and bands shed.
        let population = |risk_aversion: f64| {
            InsuredPopulation::homogeneous(MEAN_SUM_INSURED, risk_aversion)
                .dispersed(INSURED_SPREAD, 11)
        };
        let mut generous = demonstration_market(11).with_insured_population(population(4.0));
        let mut squeezed = demonstration_market(11).with_insured_population(population(1.05));
        let generous = generous.step_year();
        let squeezed = squeezed.step_year();

        assert!(
            generous.offered_price_to_wtp > 0.0,
            "no tower was offered to price against a budget"
        );
        assert!(
            squeezed.offered_price_to_wtp > generous.offered_price_to_wtp,
            "the same offered tower read {:.3} of a tight budget and {:.3} of a generous one",
            squeezed.offered_price_to_wtp,
            generous.offered_price_to_wtp
        );
        // And the two readings are the same phenomenon seen twice: the arm with no
        // slack left is the arm that shed limit.
        assert!(generous.limit_bound_share() > squeezed.limit_bound_share());
    }

    #[test]
    fn the_cycle_emission_reads_the_attritional_share_of_the_loss_cost_it_offered() {
        // Cause (2) of P9's weakness: the experience modifier scopes to the
        // ATTRITIONAL loss cost only — cat is model-anchored and must never be
        // experience-updated — so how much a surcharge can move the price is
        // bounded by how much of the loss cost is attritional at all. This is the
        // instrument for that bound.
        let mut cat_free = {
            let genome = SyndicateGenome {
                cat_model: CatModel {
                    annual_frequency: 0.0,
                    min_damage_fraction: 0.05,
                    tail_alpha: 1.5,
                },
                ..test_genome(0.5)
            };
            Market::new(
                (0..4)
                    .map(|_| SyndicateAgent::new(5_000.0, genome))
                    .collect(),
                vec![Broker::new(vec![1.0; 4], 0.85)],
                vec![TerritoryMarket {
                    territory: Territory(0),
                    peril: CatastrophePeril {
                        annual_frequency: 0.0,
                        min_damage_fraction: 0.05,
                        tail_alpha: 1.5,
                    },
                    insureds: (0..8)
                        .map(|_| MarketInsured {
                            asset: Asset::new(100.0, Territory(0)),
                            risk_aversion: 2.0,
                            broker: BrokerId(0),
                            loss_record: LossRecord::UNRATED,
                        })
                        .collect(),
                }],
                AttritionalPeril {
                    occurrence_probability: 0.25,
                    mean_damage_fraction: 0.06,
                },
                0.15,
                4,
                Rng::seeded(5),
            )
        };
        let cat_free = cat_free.step_year();
        assert!(
            cat_free.attritional_share > 0.99,
            "a cat-free market's loss cost is entirely attritional, not {:.3}",
            cat_free.attritional_share
        );

        // The reference market carries catastrophe in its loss cost, so less of it
        // is rateable. (How much less is the hazard's: at §6's loss costs the
        // attritional component is the larger part.)
        let reference = demonstration_market(11).step_year();
        assert!(
            reference.attritional_share > 0.0 && reference.attritional_share < 0.95,
            "the reference market's loss cost is {:.3} attritional, with no catastrophe in it",
            reference.attritional_share
        );
    }

    #[test]
    fn scaling_the_catastrophe_regime_moves_the_loss_cost_composition_and_nothing_else() {
        // The lever a P9 diagnostic arm is built on: it scales the true cat process
        // and every syndicate's belief about it TOGETHER, so the market stays as
        // well calibrated as it was and only the composition of the loss cost —
        // how much of it is the rateable attritional component — moves. At 1.0 it
        // is the reference market itself, year for year.
        let reference = demonstration_market(11).step_year();
        let unchanged = demonstration_market(11)
            .with_cat_frequency_scale(1.0)
            .step_year();
        assert_eq!(
            reference, unchanged,
            "the identity scaling moved the market"
        );

        let mut cat_free = demonstration_market(11).with_cat_frequency_scale(0.0);
        let cat_free = cat_free.step_year();
        assert_eq!(
            cat_free.cat_events, 0,
            "a zero-frequency cat process still produced events"
        );
        assert!(
            cat_free.attritional_share > 0.99,
            "with the cat process switched off the loss cost should be all attritional, not {:.3}",
            cat_free.attritional_share
        );
    }

    #[test]
    fn a_self_selection_arm_runs_the_same_market_rated_and_unrated() {
        // The instrument the P9 diagnosis is read on: one market, run twice on the
        // SAME seed — once rating the broker-presented loss records, once with
        // credibility pinned so high that nothing is rated at all. Both arms see
        // the same population of risks, so none of the gap between them can be
        // heterogeneity; it is the rating and only the rating.
        let arm = SelfSelectionArm::attritional_only("attritional_only");
        let row = run_self_selection_arm(&arm, 11, 3);

        assert_eq!(row.arm, "attritional_only");
        assert!(
            row.rated_pool_burning_cost > 0.0 && row.unrated_pool_burning_cost > 0.0,
            "an arm took on no pool at all: {row:?}"
        );
        assert!(
            (row.selection_gap - (row.unrated_pool_burning_cost - row.rated_pool_burning_cost))
                .abs()
                < 1e-12,
            "the gap is the unrated pool less the rated one"
        );
        assert!(
            row.attritional_share > 0.99,
            "the attritional-only arm still prices {:.3} of its loss cost off the cat model",
            row.attritional_share
        );

        // The reference arm is the reference market: the knobs are at their
        // reference settings and the control is the only thing that differs.
        let reference = run_self_selection_arm(&SelfSelectionArm::reference("reference"), 11, 3);
        assert!(
            reference.attritional_share < row.attritional_share,
            "the reference arm prices catastrophe the attritional-only arm does not"
        );
    }

    /// The seed panel the self-selection experiment (P9) is read over, fixed in
    /// advance: every seed in it is counted, and a claim that survives on only some
    /// of them is reported as such rather than filtered.
    const SELECTION_SEEDS: [u64; 8] = [1, 7, 11, 19, 23, 31, 47, 101];

    fn selection_panel(arm: &SelfSelectionArm, years: usize) -> Vec<SelfSelectionRow> {
        SELECTION_SEEDS
            .iter()
            .map(|&seed| run_self_selection_arm(arm, seed, years))
            .collect()
    }

    fn mean_gap(rows: &[SelfSelectionRow]) -> f64 {
        rows.iter().map(|r| r.selection_gap).sum::<f64>() / rows.len() as f64
    }

    /// Reads P9.1 (`docs/system-design/end-state.md`): the reference market
    /// doesn't self-select because its budget is slack. Its offered tower sits
    /// below willingness-to-pay, so a surcharge prices no one out; its loss cost
    /// is largely attritional, so slack is the one structural reason, and
    /// tightening the budget alone (mean risk aversion 1.1) releases it.
    #[test]
    fn slow_the_reference_market_does_not_self_select_because_its_budget_is_slack() {
        let reference = selection_panel(&SelfSelectionArm::reference("reference"), 60);
        let tight = selection_panel(&SelfSelectionArm::tight_budget("tight_budget", 1.1), 60);
        let gap = mean_gap(&reference);
        let mean = |rows: &[SelfSelectionRow], of: fn(&SelfSelectionRow) -> f64| {
            rows.iter().map(of).sum::<f64>() / rows.len() as f64
        };
        let gaps: Vec<f64> = reference.iter().map(|r| r.selection_gap).collect();
        let note = format!(
            "context, not a line: the reference arm's mean attritional share is {:.4}; \
             the tight-budget arm's per-seed gaps are {:?}",
            mean(&reference, |r| r.attritional_share),
            tight
                .iter()
                .map(|r| (r.selection_gap * 1e4).round() / 1e4)
                .collect::<Vec<_>>()
        );
        let mut reader = Reader::new(
            "P9.1",
            "slow_the_reference_market_does_not_self_select_because_its_budget_is_slack",
            Rule::TestLine,
            &SELECTION_SEEDS,
            60,
            "selection gap in the reference arm, the unrated pool's burning cost less the rated pool's \
             (the tight-budget arm's is in the lines)",
        )
        .per_seed(&gaps)
        .note(&note)
        .exploration();

        reader.check(
            format!(
                "the reference arm's mean gap magnitude {:.4} < 0.05",
                gap.abs()
            ),
            gap.abs() < 0.05,
        );
        reader.check(
            format!(
                "the reference arm's mean offered price {:.4} < 1.0 of willingness-to-pay",
                mean(&reference, |r| r.offered_price_to_wtp)
            ),
            mean(&reference, |r| r.offered_price_to_wtp) < 1.0,
        );
        reader.check(
            format!(
                "the tight-budget arm's offered price is above willingness-to-pay on every seed: {} of {}",
                tight.iter().filter(|r| r.offered_price_to_wtp > 1.0).count(),
                tight.len()
            ),
            tight.iter().all(|r| r.offered_price_to_wtp > 1.0),
        );
        reader.check(
            format!(
                "the tight-budget arm's mean gap {:.4} > 0.10",
                mean_gap(&tight)
            ),
            mean_gap(&tight) > 0.10,
        );
        reader.record();
    }

    /// Reads P9 (`docs/system-design/end-state.md`), an exploration: the model
    /// shows experience rating's self-selection from a broker-presented loss
    /// record meeting the willingness-to-pay exit. In the diagnostic arm (no
    /// catastrophe process, mean risk aversion 1.1) the rated market takes on a
    /// pool burning less than the unrated control takes on from the same
    /// population. How the pool sorts (declines or band-shedding) is not a line;
    /// declines stay in the emission.
    #[test]
    fn slow_where_the_loss_cost_is_rateable_and_price_meets_the_budget_the_pool_self_selects() {
        let arm = SelfSelectionArm {
            name: "diagnostic".to_string(),
            cat_frequency_scale: 0.0,
            mean_risk_aversion: 1.1,
        };
        let rows = selection_panel(&arm, 60);
        let gap = mean_gap(&rows);
        let gaps: Vec<f64> = rows.iter().map(|r| r.selection_gap).collect();
        let mut reader = Reader::new(
            "P9",
            "slow_where_the_loss_cost_is_rateable_and_price_meets_the_budget_the_pool_self_selects",
            Rule::TestLine,
            &SELECTION_SEEDS,
            60,
            "selection gap in the diagnostic arm, the unrated pool's burning cost less the rated pool's",
        )
        .per_seed(&gaps)
        .note(&format!(
            "context, not a line: mean declines a year, rated {:.3}, unrated {:.3}",
            rows.iter().map(|r| r.rated_declines).sum::<f64>() / rows.len() as f64,
            rows.iter().map(|r| r.unrated_declines).sum::<f64>() / rows.len() as f64
        ))
        .exploration();

        reader.check(format!("the mean gap {gap:.4} > 0.10"), gap > 0.10);
        reader.check(
            format!(
                "the gap is positive on every seed: {} of {}",
                rows.iter().filter(|r| r.selection_gap > 0.0).count(),
                rows.len()
            ),
            rows.iter().all(|r| r.selection_gap > 0.0),
        );
        reader.check(
            format!(
                "the rated pool burns below 0.95 of the population on every seed: {} of {}",
                rows.iter()
                    .filter(|r| r.rated_pool_burning_cost < 0.95)
                    .count(),
                rows.len()
            ),
            rows.iter().all(|r| r.rated_pool_burning_cost < 0.95),
        );
        reader.record();
    }

    fn small_market(seed: u64) -> Market {
        // A handful of syndicates with heterogeneous share-appetites, two brokers,
        // and two territories each carrying a cohort of insureds. Small enough to
        // step quickly, real enough to exercise cats, panels, and the year-end loop.
        let syndicates: Vec<SyndicateAgent> = [0.45, 0.5, 0.55, 0.5]
            .iter()
            .map(|&a| SyndicateAgent::new(1_000.0, test_genome(a)))
            .collect();
        let n = syndicates.len();
        let brokers = vec![
            Broker::new(vec![1.0, 0.5, 0.2, 0.1], 0.85),
            Broker::new(vec![0.1, 0.2, 0.5, 1.0], 0.85),
        ];
        let n_brokers = brokers.len();
        let territory_market = |t: u32, freq: f64| TerritoryMarket {
            territory: Territory(t),
            peril: CatastrophePeril {
                annual_frequency: freq,
                min_damage_fraction: 0.05,
                tail_alpha: 1.5,
            },
            insureds: (0..8)
                .map(|i| MarketInsured {
                    asset: Asset::new(100.0, Territory(t)),
                    risk_aversion: 1.6,
                    broker: BrokerId(i % n_brokers),
                    loss_record: LossRecord::UNRATED,
                })
                .collect(),
        };
        Market::new(
            syndicates,
            brokers,
            vec![territory_market(0, 0.4), territory_market(1, 0.4)],
            AttritionalPeril {
                occurrence_probability: 0.2,
                mean_damage_fraction: 0.05,
            },
            0.15,
            n.min(3),
            Rng::seeded(seed),
        )
    }

    #[test]
    fn the_annual_loop_steps_a_year_binds_cover_and_re_prices_avt() {
        // The tracer: one turn of the whole annual loop. Demand meets supply, some
        // cover binds, premium is earned, and the year-end re-set leaves every
        // solvent syndicate carrying an AvT it can quote next year from.
        let mut market = small_market(1);
        let report = market.step_year();

        assert_eq!(report.year, 0, "the first step reports year 0");
        assert!(report.solvent_count > 0, "syndicates start solvent");
        assert!(
            report.placements > 0,
            "demand and supply meet, so cover binds"
        );
        assert!(
            report.premium_net_of_expenses > 0.0,
            "binding cover earns premium"
        );
        assert!(
            report.mean_avt > 0.0,
            "every syndicate carries a positive ask multiplier"
        );
        assert_eq!(market.year(), 1, "stepping advances the calendar");
    }

    #[test]
    fn a_shared_catastrophe_hardens_exposed_syndicates_headroom_and_avt_together() {
        // The shared occurrence (S8): one event strikes every syndicate exposed to
        // the zone at once. With the feedback channel silenced to isolate the
        // headroom channel, the correlated capital drawdown collapses EVERY exposed
        // syndicate's headroom together and lifts EVERY one's AvT target above the
        // floor together — market-wide hardening as the aggregate of purely local
        // states, with no coordinator and no market-phase variable.
        let model = CatModel {
            annual_frequency: 0.5,
            min_damage_fraction: 0.05,
            tail_alpha: 1.5,
        };
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0 / (LLOYDS_UPLIFT * 0.6),
            line_fraction: 0.6,
            tail_trials: 3_000,
        };
        // Headroom channel only: feedback_responsiveness = 0.
        let params = AvtParams {
            headroom_responsiveness: 0.5,
            feedback_responsiveness: 0.0,
            share_appetite: 0.5,
        };
        // Three syndicates, each holding the same book in the same zone.
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 30.0)],
        };
        let mut syndicates = vec![Syndicate::with_capital(200.0); 3];

        let read = |s: &Syndicate, rng_seed: u64| {
            let mut rng = Rng::seeded(rng_seed);
            policy.capacity_headroom(s, &book, &model, &mut rng)
        };
        // Pre-cat: abundant capital → high headroom, AvT relaxing at or below the floor.
        let pre_headroom: Vec<f64> = (0..3)
            .map(|i| read(&syndicates[i], 42 + i as u64))
            .collect();
        let pre_avt: Vec<f64> = pre_headroom
            .iter()
            .map(|&h| updated_avt(1.0, h, 0.5, &params))
            .collect();

        // The shared catastrophe: one occurrence debits every exposed syndicate.
        for s in &mut syndicates {
            s.settle(150.0); // 200 → 50, together
        }

        // Post-cat: the same book now sits against a much smaller budget.
        let post_headroom: Vec<f64> = (0..3)
            .map(|i| read(&syndicates[i], 42 + i as u64))
            .collect();
        let post_avt: Vec<f64> = post_headroom
            .iter()
            .map(|&h| updated_avt(1.0, h, 0.5, &params))
            .collect();

        for i in 0..3 {
            assert!(
                post_headroom[i] < pre_headroom[i],
                "syndicate {i} headroom must collapse: {} !< {}",
                post_headroom[i],
                pre_headroom[i]
            );
            assert!(
                post_avt[i] > pre_avt[i],
                "syndicate {i} AvT must harden: {} !> {}",
                post_avt[i],
                pre_avt[i]
            );
            assert!(
                post_avt[i] > 1.0,
                "syndicate {i} holds out above the floor post-cat, got {}",
                post_avt[i]
            );
        }
    }

    #[test]
    fn a_multi_decade_run_stays_physical_and_holds_the_loss_settlement_invariants() {
        // The hard gate. Stepping the real substrate for decades routes every loss
        // through the settlement cascade, whose invariants `attribute` re-checks on
        // each settlement — so completing the run at all means they held throughout.
        // On top of that: capital never goes negative (the zero floor), and every
        // diagnostic reading is finite and in range. The line is shared with
        // S9's slow re-read.
        assert_line(&s9_run_line(7));
    }

    #[test]
    fn the_engines_loss_architecture_preserves_the_risk_pooling_invariant() {
        // The other half of the gate: the engine's attritional peril pools (aggregate
        // CV falls ~1/√N) while its catastrophe peril — a single shared occurrence —
        // does not compress with pool size. If this fails the loss architecture under
        // the run is wrong and no emergent cycle on top of it is trustworthy.
        // Attritional: quadrupling N roughly halves the CV; catastrophe (one
        // shared occurrence): the CV stays ~flat. The line is shared with S9's
        // slow re-read.
        assert_line(&s9_pooling_line(s9_pooling_cvs(&mut Rng::seeded(99))));
    }

    // --- The substrate's hypotheses (S1–S10): shared checks and slow re-reads ---

    #[test]
    fn each_settlement_check_flags_a_planted_counterexample() {
        // S1: GUL in [0, SI] per asset; a cat loss within the exposure per event.
        assert_eq!(s1_ground_up(1_000.0, 1_000.0), None);
        assert!(s1_ground_up(1_000.0, 1_000.5).is_some());
        assert!(s1_ground_up(1_000.0, -1.0).is_some());
        assert_eq!(s1_catastrophe(3_000.0, 2, 6_000.0), None);
        assert!(s1_catastrophe(3_000.0, 1, 3_001.0).is_some());
        // S2: nothing below attachment, and only the excess above it.
        let layer = Layer {
            attachment: 300.0,
            limit: 700.0,
        };
        assert_eq!(s2_attachment(layer, 200.0, 0.0), None);
        assert!(s2_attachment(layer, 200.0, 1.0).is_some());
        assert_eq!(s2_attachment(layer, 500.0, 200.0), None);
        assert!(s2_attachment(layer, 500.0, 250.0).is_some());
        // S3: a layer within its limit; a tower within the GUL.
        assert_eq!(s3_layer(layer, 700.0), None);
        assert!(s3_layer(layer, 700.5).is_some());
        assert!(s3_layer(layer, -1.0).is_some());
        assert_eq!(s3_tower(400.0, 400.0), None);
        assert!(s3_tower(400.0, 401.0).is_some());
        // S4: a panel's settlements account for its share of the layer's loss.
        let paid = |settled, shortfall| Settlement { settled, shortfall };
        assert_eq!(s4_panel(900.0, 1.0, &[paid(300.0, 0.0); 3]), None);
        assert_eq!(
            s4_panel(
                900.0,
                1.0,
                &[paid(300.0, 0.0), paid(100.0, 200.0), paid(300.0, 0.0)]
            ),
            None
        );
        assert!(s4_panel(900.0, 1.0, &[paid(300.0, 0.0); 2]).is_some());
        assert!(s4_panel(900.0, 0.5, &[paid(300.0, 0.0); 3]).is_some());
        // S5: only in-force layers settle; an expired layer's members are untouched.
        let tower = vec![
            PlacedLayer {
                layer,
                panel: Panel::subscribe(&[SyndicateId(0)], 1.0),
                inception: 0.0,
                expiry: 1.0,
            },
            PlacedLayer {
                layer,
                panel: Panel::subscribe(&[SyndicateId(1)], 1.0),
                inception: 0.0,
                expiry: 0.5,
            },
        ];
        let before = [
            Syndicate::with_capital(100.0),
            Syndicate::with_capital(100.0),
        ];
        let debited_first = [
            Syndicate::with_capital(50.0),
            Syndicate::with_capital(100.0),
        ];
        let debited_both = [Syndicate::with_capital(50.0), Syndicate::with_capital(50.0)];
        assert_eq!(s5_expired(&tower, 0.7, 1, &before, &debited_first), None);
        assert!(s5_expired(&tower, 0.7, 2, &before, &debited_first).is_some());
        assert!(s5_expired(&tower, 0.7, 1, &before, &debited_both).is_some());
        // S6: the zero floor, and several liability (a member pays its own
        // share or its capital, whichever is less, and no more).
        assert_eq!(s6_settle(100.0, 250.0, paid(100.0, 150.0), 0.0), None);
        assert_eq!(s6_settle(100.0, 30.0, paid(30.0, 0.0), 70.0), None);
        assert!(s6_settle(100.0, 250.0, paid(250.0, 0.0), -150.0).is_some());
        assert!(s6_settle(100.0, 30.0, paid(40.0, -10.0), 60.0).is_some());
        assert!(s6_settle(100.0, 30.0, paid(20.0, 10.0), 80.0).is_some());
        assert!(s6_settle(100.0, 30.0, paid(30.0, 0.0), 80.0).is_some());
        // S6, the Central Fund: it meets a shortfall up to its balance, the rest
        // is unpaid (left with the insured), and its balance never goes below zero.
        let met = |paid, unpaid| FundPayment { paid, unpaid };
        assert_eq!(s6_fund(150.0, 200.0, met(150.0, 50.0), 0.0), None);
        assert_eq!(s6_fund(1_000.0, 200.0, met(200.0, 0.0), 800.0), None);
        assert!(s6_fund(150.0, 200.0, met(200.0, 0.0), -50.0).is_some());
        assert!(s6_fund(1_000.0, 200.0, met(150.0, 50.0), 850.0).is_some());
        assert!(s6_fund(1_000.0, 200.0, met(200.0, 10.0), 800.0).is_some());
        assert!(s6_fund(1_000.0, 200.0, met(200.0, 0.0), 900.0).is_some());
    }

    #[test]
    fn an_exact_re_read_stores_its_counterexample_and_then_fails() {
        let dir = std::env::temp_dir().join(format!("rinsanity-s-reread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let clean = reread_exact(
            &ExactReread {
                hypothesis: "S99",
                test: "t",
                clause: "the invariant",
                quantity: "q",
                horizon_years: 0,
                note: "n",
            },
            &dir,
            |_| Vec::new(),
        );
        assert_eq!(clean.outcome, readings::Outcome::Supported);
        assert_eq!(clean.per_seed, vec![0.0; CYCLE_SEEDS.len()]);

        let failed = std::panic::catch_unwind(|| {
            reread_exact(
                &ExactReread {
                    hypothesis: "S98",
                    test: "t",
                    clause: "the invariant",
                    quantity: "q",
                    horizon_years: 0,
                    note: "n",
                },
                &dir,
                |seed| {
                    if seed == CYCLE_SEEDS[1] {
                        vec!["planted".to_string()]
                    } else {
                        Vec::new()
                    }
                },
            )
        });
        assert!(failed.is_err(), "a counterexample fails the re-read");
        let stored =
            readings::Reading::from_json(&std::fs::read_to_string(dir.join("S98.json")).unwrap())
                .unwrap();
        assert_eq!(stored.outcome, readings::Outcome::Refuted);
        assert!(
            stored.lines[0].contains("seed 2025 (1, first: planted)"),
            "{:?}",
            stored.lines
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Each S hypothesis's check is one function, called both by its fast test on
    // the test's own cases and by its slow re-read on cases drawn per seed, so the
    // two can't drift apart. A settlement check takes what the substrate computed
    // and returns the counterexample it finds, if any, in words.

    /// Rounding allowance for sums of shares: relative to the amounts involved.
    fn rounding(scale: f64) -> f64 {
        1e-9 * scale.abs().max(1.0)
    }

    /// S1: an asset's ground-up loss lies in `[0, sum insured]`.
    fn s1_ground_up(sum_insured: f64, gul: f64) -> Option<String> {
        (!(0.0..=sum_insured).contains(&gul))
            .then(|| format!("GUL {gul} outside [0, SI {sum_insured}]"))
    }

    /// S1, catastrophe: a territory's cat loss lies in `[0, events × total SI]`,
    /// each shared occurrence capped at every asset's full value.
    fn s1_catastrophe(total_sum_insured: f64, events: usize, loss: f64) -> Option<String> {
        let cap = total_sum_insured * events as f64;
        (!(0.0..=cap + rounding(cap)).contains(&loss)).then(|| {
            format!("cat loss {loss} outside [0, {events} events × total SI {total_sum_insured}]")
        })
    }

    /// S2: a layer pays nothing for a GUL at or below its attachment, and above
    /// it no more than the excess over the attachment.
    fn s2_attachment(layer: Layer, gul: f64, paid: f64) -> Option<String> {
        let excess = (gul - layer.attachment).max(0.0);
        (paid > excess + rounding(excess)).then(|| {
            format!(
                "layer at {} pays {paid} on GUL {gul}, above the excess {excess}",
                layer.attachment
            )
        })
    }

    /// S3: a layer pays within `[0, limit]`.
    fn s3_layer(layer: Layer, paid: f64) -> Option<String> {
        (!(0.0..=layer.limit + rounding(layer.limit)).contains(&paid))
            .then(|| format!("layer pays {paid} outside [0, limit {}]", layer.limit))
    }

    /// S3: a tower pays no more in aggregate than the ground-up loss.
    fn s3_tower(gul: f64, aggregate: f64) -> Option<String> {
        (aggregate > gul + rounding(gul))
            .then(|| format!("tower pays {aggregate} in aggregate on GUL {gul}"))
    }

    /// S4: a layer's settlements across its panel account for the placed share
    /// of its insured loss: settled plus shortfall sums to it (up to rounding),
    /// so on a solvent panel the settled amounts alone do.
    fn s4_panel(
        insured_loss: f64,
        placed_portion: f64,
        settlements: &[Settlement],
    ) -> Option<String> {
        let owed = placed_portion * insured_loss;
        let accounted: f64 = settlements.iter().map(|s| s.settled + s.shortfall).sum();
        ((accounted - owed).abs() > rounding(owed))
            .then(|| format!("panel settles {accounted} (with shortfall) of a placed loss {owed}"))
    }

    /// S5: settling a tower at `date`, only in-force layers' panel entries
    /// settle, and a syndicate on no in-force panel keeps its capital.
    fn s5_expired(
        tower: &[PlacedLayer],
        date: f64,
        settlements: usize,
        before: &[Syndicate],
        after: &[Syndicate],
    ) -> Option<String> {
        let in_force: Vec<&PlacedLayer> = tower.iter().filter(|p| p.is_in_force(date)).collect();
        let expected: usize = in_force.iter().map(|p| p.panel.entries.len()).sum();
        if settlements != expected {
            return Some(format!(
                "{settlements} settlements at {date}, but the in-force layers hold {expected} entries"
            ));
        }
        (0..before.len())
            .filter(|&i| {
                !in_force
                    .iter()
                    .any(|p| p.panel.entries.iter().any(|e| e.syndicate.0 == i))
            })
            .find(|&i| before[i].capital() != after[i].capital())
            .map(|i| {
                format!(
                    "syndicate {i}, on no in-force layer at {date}, went from {} to {}",
                    before[i].capital(),
                    after[i].capital()
                )
            })
    }

    /// S6: settling a claim share never takes capital below zero; the member
    /// pays its own share or its capital, whichever is less, and the rest is
    /// its shortfall (several liability: nothing more is taken from it).
    fn s6_settle(before: f64, claim: f64, s: Settlement, after: f64) -> Option<String> {
        let due = claim.min(before).max(0.0);
        let tol = rounding(before.max(claim));
        if after < 0.0 {
            Some(format!(
                "capital {before} settled {claim} to {after}, below zero"
            ))
        } else if (s.settled - due).abs() > tol {
            Some(format!(
                "capital {before} settled {} of a {claim} share, not {due}",
                s.settled
            ))
        } else if (s.settled + s.shortfall - claim).abs() > tol {
            Some(format!(
                "settled {} and shortfall {} don't make the share {claim}",
                s.settled, s.shortfall
            ))
        } else if (before - s.settled - after).abs() > tol {
            Some(format!(
                "capital {before} less settled {} is not {after}",
                s.settled
            ))
        } else {
            None
        }
    }

    /// What a clause's failure means to a reading.
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        /// The test's line on a reading: failing blocks *supported*.
        Line,
        /// A substrate invariant: failing is a counterexample, which refutes.
        Invariant,
        /// That the case the rule reads arose at all: failing blocks
        /// *supported* and refutes nothing.
        Precondition,
    }

    /// One clause of a test's line, read on one run: a name the same on every
    /// seed, what the run gave, whether it holds, and its kind.
    struct Clause {
        name: String,
        detail: String,
        holds: bool,
        kind: Kind,
    }

    fn line(name: impl Into<String>, holds: bool, detail: String) -> Clause {
        Clause {
            name: name.into(),
            detail,
            holds,
            kind: Kind::Line,
        }
    }

    fn invariant(name: impl Into<String>, holds: bool, detail: String) -> Clause {
        Clause {
            name: name.into(),
            detail,
            holds,
            kind: Kind::Invariant,
        }
    }

    fn precondition(name: impl Into<String>, holds: bool, detail: String) -> Clause {
        Clause {
            name: name.into(),
            detail,
            holds,
            kind: Kind::Precondition,
        }
    }

    /// A fast test's assertion of its line: every clause holds.
    fn assert_line(clauses: &[Clause]) {
        for c in clauses {
            assert!(c.holds, "{}: {}", c.name, c.detail);
        }
    }

    /// A slow re-read's checks: each clause, by name, checked on every seed of
    /// `CYCLE_SEEDS` where it arose (`per_seed` holds one line per seed, in
    /// panel order). An invariant is recorded with [`Reader::check_exact`], a
    /// precondition with [`Reader::check_precondition`]. Returns whether every
    /// invariant held, to be asserted on once the reading is stored.
    fn check_on_each_seed(reader: &mut Reader, per_seed: &[Vec<Clause>]) -> bool {
        let mut names: Vec<(&str, Kind)> = Vec::new();
        for c in per_seed.iter().flatten() {
            if !names.iter().any(|(n, _)| *n == c.name) {
                names.push((&c.name, c.kind));
            }
        }
        let mut invariants_hold = true;
        for (name, kind) in names {
            let (seeds, failures): (Vec<u64>, Vec<Vec<String>>) = CYCLE_SEEDS
                .iter()
                .zip(per_seed)
                .filter(|(_, clauses)| clauses.iter().any(|c| c.name == name))
                .map(|(&seed, clauses)| {
                    let failed = clauses
                        .iter()
                        .filter(|c| c.name == name && !c.holds)
                        .map(|c| c.detail.clone())
                        .collect();
                    (seed, failed)
                })
                .unzip();
            let (text, holds) = readings::on_each_seed(name, &seeds, &failures);
            match kind {
                Kind::Invariant => invariants_hold &= reader.check_exact(text, holds),
                Kind::Line => {
                    reader.check(text, holds);
                }
                Kind::Precondition => {
                    reader.check_precondition(text, holds);
                }
            }
        }
        invariants_hold
    }

    /// A precondition that the case arose, read across the panel rather than on
    /// each seed: where only some seeds give rise to the case (S10's path runs
    /// only where a founder reaches the floor), a seed without it checked no
    /// case but leaves the reading's other seeds standing. Takes the clause
    /// `name` off every seed's line (`per_seed`, in `CYCLE_SEEDS` order) and
    /// returns the seeds on which it held, for one panel-level precondition.
    fn seeds_where_the_case_arose(per_seed: &mut [Vec<Clause>], name: &str) -> Vec<u64> {
        let mut arose = Vec::new();
        for (&seed, clauses) in CYCLE_SEEDS.iter().zip(per_seed.iter_mut()) {
            if clauses.iter().any(|c| c.name == name && c.holds) {
                arose.push(seed);
            }
            clauses.retain(|c| c.name != name);
        }
        arose
    }

    /// A path read across the panel as one precondition, against a line: a
    /// seed runs it end to end when every one of `steps` held on it. Takes
    /// each step off every seed's line ([`seeds_where_the_case_arose`]) and
    /// records, as one precondition named `path`, how many seeds ran it
    /// against `at_least`, naming them ([`readings::on_enough_seeds`]). The
    /// count is coverage, that the exact clauses weren't read vacuously, not
    /// a rate. Returns, for the reading's note, the seeds that missed each
    /// step.
    fn check_path_across_the_panel(
        reader: &mut Reader,
        per_seed: &mut [Vec<Clause>],
        path: &str,
        steps: &[&str],
        at_least: usize,
    ) -> String {
        let mut ran = CYCLE_SEEDS.to_vec();
        let mut missed = Vec::new();
        for step in steps {
            let held = seeds_where_the_case_arose(per_seed, step);
            let missed_step: Vec<u64> = CYCLE_SEEDS
                .iter()
                .copied()
                .filter(|s| !held.contains(s))
                .collect();
            missed.push(if missed_step.is_empty() {
                format!("{step} missed on no seed")
            } else {
                format!("{step} missed on {missed_step:?}")
            });
            ran.retain(|s| held.contains(s));
        }
        let (text, holds) = readings::on_enough_seeds(path, &CYCLE_SEEDS, &ran, at_least);
        reader.check_precondition(text, holds);
        missed.join("; ")
    }

    #[test]
    fn a_case_precondition_is_taken_off_each_seed_and_names_the_seeds_it_arose_on() {
        let seed_line = |arose: bool| {
            vec![
                precondition("the case arises", arose, String::new()),
                invariant("an invariant", true, String::new()),
            ]
        };
        let mut per_seed: Vec<Vec<Clause>> = CYCLE_SEEDS
            .iter()
            .enumerate()
            .map(|(k, _)| seed_line(k % 3 == 0))
            .collect();
        let arose = seeds_where_the_case_arose(&mut per_seed, "the case arises");
        assert_eq!(
            arose,
            vec![
                CYCLE_SEEDS[0],
                CYCLE_SEEDS[3],
                CYCLE_SEEDS[6],
                CYCLE_SEEDS[9]
            ]
        );
        assert!(
            per_seed
                .iter()
                .all(|l| l.len() == 1 && l[0].name == "an invariant"),
            "the case clause is taken off every seed's line, the rest left"
        );
    }

    /// Constructed per-seed outcomes of a two-step path: seeds before
    /// `floor_on` reach the floor (the rest stop there), seeds before
    /// `writes_on` also write, and the invariant fails on the first seed
    /// unless `invariant_everywhere`.
    fn two_step_panel(
        floor_on: usize,
        writes_on: usize,
        invariant_everywhere: bool,
    ) -> Vec<Vec<Clause>> {
        CYCLE_SEEDS
            .iter()
            .enumerate()
            .map(|(k, _)| {
                let mut clauses = vec![
                    invariant("an invariant", invariant_everywhere || k > 0, String::new()),
                    precondition("a founder reaches the floor", k < floor_on, String::new()),
                ];
                if k < floor_on {
                    clauses.push(precondition(
                        "an entrant writes",
                        k < writes_on,
                        String::new(),
                    ));
                }
                clauses
            })
            .collect()
    }

    const TWO_STEPS: [&str; 2] = ["a founder reaches the floor", "an entrant writes"];

    #[test]
    fn a_path_read_across_the_panel_decides_against_its_line_and_invariants_per_seed() {
        // S10: supported when every exact clause holds on every seed and the
        // path runs end to end on enough seeds; fewer leaves the reading
        // undecided, and a counterexample on one seed still refutes.
        let read = |floor_on: usize, writes_on: usize, invariant_everywhere: bool| {
            let mut per_seed = two_step_panel(floor_on, writes_on, invariant_everywhere);
            let mut reader = Reader::new("S10", "slow_t", Rule::Exact, &CYCLE_SEEDS, 25, "q");
            check_path_across_the_panel(
                &mut reader,
                &mut per_seed,
                "the path runs end to end",
                &TWO_STEPS,
                3,
            );
            check_on_each_seed(&mut reader, &per_seed);
            reader.reading("abc")
        };
        let supported = read(5, 3, true);
        assert_eq!(supported.outcome, readings::Outcome::Supported);
        assert_eq!(
            supported.lines[0],
            "holds: (precondition) the path runs end to end on 3 of 12 (line: at least 3), on seeds [2024, 2025, 2026]"
        );
        assert_eq!(
            supported.lines.len(),
            2,
            "the path is read once, its steps not again on each seed"
        );
        assert_eq!(read(5, 2, true).outcome, readings::Outcome::Undecided);
        assert_eq!(read(0, 0, true).outcome, readings::Outcome::Undecided);
        assert_eq!(read(12, 12, false).outcome, readings::Outcome::Refuted);
    }

    #[test]
    fn a_path_read_across_the_panel_names_the_seeds_that_missed_each_step() {
        // A seed that misses a step misses every step after it.
        let mut per_seed = two_step_panel(10, 9, true);
        let mut reader = Reader::new("S10", "slow_t", Rule::Exact, &CYCLE_SEEDS, 25, "q");
        let missed = check_path_across_the_panel(
            &mut reader,
            &mut per_seed,
            "the path runs end to end",
            &TWO_STEPS,
            3,
        );
        assert_eq!(
            missed,
            "a founder reaches the floor missed on [2034, 2035]; an entrant writes missed on [2033, 2034, 2035]"
        );
        let mut per_seed = two_step_panel(12, 12, true);
        let missed = check_path_across_the_panel(
            &mut reader,
            &mut per_seed,
            "the path runs end to end",
            &TWO_STEPS,
            3,
        );
        assert_eq!(
            missed,
            "a founder reaches the floor missed on no seed; an entrant writes missed on no seed"
        );
    }

    /// The natural log of a CV ratio, `ln(later / earlier)`: negative where the
    /// CV falls. The signed quantity rule D reads for a pooling direction.
    fn log_cv_change(earlier: f64, later: f64) -> f64 {
        (later / earlier).ln()
    }

    const S7_IDENTICAL: &str = "identical pool, 50 to 3,200";
    /// 64× the pool cuts the CV ~8-fold (√64).
    const S7_IDENTICAL_COMPRESSION: (f64, f64) = (6.5, 9.5);
    const S7_HETEROGENEOUS: &str = "heterogeneous pool, 50 to 800";
    /// 16× the pool cuts the CV ~4-fold (√16).
    const S7_HETEROGENEOUS_COMPRESSION: (f64, f64) = (3.2, 4.8);

    /// S7's instrument on a pool of identical assets: the aggregate attritional
    /// CV at pool sizes 50, 200, 800 and 3,200.
    fn s7_identical_pool_cvs(rng: &mut Rng) -> Vec<f64> {
        let peril = AttritionalPeril {
            occurrence_probability: 0.25,
            mean_damage_fraction: 0.1,
        };
        [50usize, 200, 800, 3_200]
            .iter()
            .map(|&n| {
                coefficient_of_variation(&attritional_aggregate_samples(
                    n, 1_000.0, &peril, 4_000, rng,
                ))
            })
            .collect()
    }

    /// S7's instrument on a heterogeneous pool (sizes and loss-proneness drawn
    /// from `population_seed`): the CV at pool sizes 50, 200 and 800, with the
    /// clauses that the pool really is heterogeneous on both dimensions.
    fn s7_heterogeneous_pool_cvs(population_seed: u64, rng: &mut Rng) -> (Vec<f64>, Vec<Clause>) {
        let peril = AttritionalPeril {
            occurrence_probability: 0.25,
            mean_damage_fraction: 0.1,
        };
        let population =
            InsuredPopulation::homogeneous(1_000.0, 2.0).dispersed(0.5, population_seed);
        let mut clauses = Vec::new();
        let cvs = [50usize, 200, 800]
            .iter()
            .map(|&n| {
                let mut pool_rng = Rng::seeded(population.seed + n as u64);
                let assets: Vec<Asset> = population
                    .cohort(n, Territory(0), 1, &mut pool_rng)
                    .iter()
                    .map(|insured| insured.asset)
                    .collect();
                clauses.push(line(
                    "the pool is heterogeneous in size",
                    assets.iter().any(|a| a.sum_insured > 1_200.0)
                        && assets.iter().any(|a| a.sum_insured < 800.0),
                    format!("pool of {n} spans no SI above 1,200 and below 800"),
                ));
                clauses.push(line(
                    "the pool is heterogeneous in loss-proneness",
                    assets.iter().any(|a| a.loss_proneness > 1.2)
                        && assets.iter().any(|a| a.loss_proneness < 0.8),
                    format!("pool of {n} spans no proneness above 1.2 and below 0.8"),
                ));
                let samples: Vec<f64> = (0..2_000)
                    .map(|_| aggregate_attritional_loss(&assets, &peril, rng))
                    .collect();
                coefficient_of_variation(&samples)
            })
            .collect();
        (cvs, clauses)
    }

    /// S7's test line on a run of CVs over quadrupling pool sizes: the CV falls
    /// at every step, each step's ratio is in [0.40, 0.60] around 1/√4, and the
    /// end-to-end compression is in `overall`.
    fn s7_line(pool: &str, cvs: &[f64], overall: (f64, f64)) -> Vec<Clause> {
        let ratios: Vec<f64> = cvs.windows(2).map(|w| w[1] / w[0]).collect();
        let compression = cvs[0] / cvs[cvs.len() - 1];
        vec![
            line(
                format!("{pool}: the CV falls at every step"),
                cvs.windows(2).all(|w| w[1] < w[0]),
                format!("CVs {cvs:?}"),
            ),
            line(
                format!("{pool}: every 4× step gives a CV ratio in [0.40, 0.60]"),
                ratios.iter().all(|r| (0.40..0.60).contains(r)),
                format!("ratios {ratios:?}"),
            ),
            line(
                format!(
                    "{pool}: the end-to-end compression is in [{}, {}]",
                    overall.0, overall.1
                ),
                (overall.0..overall.1).contains(&compression),
                format!(
                    "compression {compression:.4} outside [{}, {}]",
                    overall.0, overall.1
                ),
            ),
        ]
    }

    /// S8's instrument: the cat CV within one zone at pool sizes 50, 100, 200
    /// and 800, then the same 1,024 assets spread across 1, 4, 16 and 64 zones.
    fn s8_cvs(rng: &mut Rng) -> (Vec<f64>, Vec<f64>) {
        let peril = CatastrophePeril {
            annual_frequency: 0.6,
            min_damage_fraction: 0.02,
            tail_alpha: 1.4,
        };
        let trials = 12_000;
        let by_pool = [50usize, 100, 200, 800]
            .iter()
            .map(|&n| {
                coefficient_of_variation(&catastrophe_aggregate_samples(
                    1, n, 1_000.0, &peril, trials, rng,
                ))
            })
            .collect();
        let by_spread = [1usize, 4, 16, 64]
            .iter()
            .map(|&t| {
                coefficient_of_variation(&catastrophe_aggregate_samples(
                    t,
                    1_024 / t,
                    1_000.0,
                    &peril,
                    trials,
                    rng,
                ))
            })
            .collect();
        (by_pool, by_spread)
    }

    /// S8's test line: within one zone every CV ratio as N grows is in [0.9,
    /// 1.1]; across zones the CV falls at every step, each 4× spread giving a
    /// ratio in [0.40, 0.62].
    fn s8_line(by_pool: &[f64], by_spread: &[f64]) -> Vec<Clause> {
        let pool_ratios: Vec<f64> = by_pool.windows(2).map(|w| w[1] / w[0]).collect();
        let spread_ratios: Vec<f64> = by_spread.windows(2).map(|w| w[1] / w[0]).collect();
        vec![
            line(
                "within one zone every CV ratio as N grows is in [0.9, 1.1]",
                pool_ratios.iter().all(|r| (0.9..1.1).contains(r)),
                format!("ratios {pool_ratios:?}"),
            ),
            line(
                "across zones the CV falls at every step",
                by_spread.windows(2).all(|w| w[1] < w[0]),
                format!("CVs {by_spread:?}"),
            ),
            line(
                "each 4× spread gives a CV ratio in [0.40, 0.62]",
                spread_ratios.iter().all(|r| (0.40..0.62).contains(r)),
                format!("ratios {spread_ratios:?}"),
            ),
        ]
    }

    /// S9's pooling instrument on the engine's perils: the attritional CV at
    /// pools of 200 and 800, then the cat CV at the same two sizes.
    fn s9_pooling_cvs(rng: &mut Rng) -> [f64; 4] {
        let attritional = AttritionalPeril {
            occurrence_probability: 0.2,
            mean_damage_fraction: 0.05,
        };
        let cat = CatastrophePeril {
            annual_frequency: 0.4,
            min_damage_fraction: 0.05,
            tail_alpha: 1.5,
        };
        let (si, trials) = (100.0, 6_000);
        let attritional_small = coefficient_of_variation(&attritional_aggregate_samples(
            200,
            si,
            &attritional,
            trials,
            rng,
        ));
        let attritional_large = coefficient_of_variation(&attritional_aggregate_samples(
            800,
            si,
            &attritional,
            trials,
            rng,
        ));
        let cat_small = coefficient_of_variation(&catastrophe_aggregate_samples(
            1, 200, si, &cat, trials, rng,
        ));
        let cat_large = coefficient_of_variation(&catastrophe_aggregate_samples(
            1, 800, si, &cat, trials, rng,
        ));
        [attritional_small, attritional_large, cat_small, cat_large]
    }

    /// S9's pooling line: the attritional CV at 4× the pool below 0.65 of the
    /// smaller pool's, the cat CV at 4× above 0.85 of it.
    fn s9_pooling_line(cvs: [f64; 4]) -> Vec<Clause> {
        let [a_small, a_large, c_small, c_large] = cvs;
        vec![
            line(
                "the attritional CV at 4× the pool is below 0.65 of the smaller pool's",
                a_large < 0.65 * a_small,
                format!("{a_large:.4} vs {a_small:.4}"),
            ),
            line(
                "the cat CV at 4× the pool is above 0.85 of the smaller pool's",
                c_large > 0.85 * c_small,
                format!("{c_large:.4} vs {c_small:.4}"),
            ),
        ]
    }

    /// S9's settlement half: the small market run for 40 years on `seed`. The
    /// run routes every loss through the settlement cascade, whose invariants
    /// `attribute` re-checks on each settlement, so a run that completes held
    /// them; on top, capital never goes below zero and every diagnostic is
    /// finite and in range (exact), and the run exercises cover and the cat
    /// process (the test's line: that the run read something).
    fn s9_run_line(seed: u64) -> Vec<Clause> {
        const YEARS: usize = 40;
        let mut market = small_market(seed);
        let reports = market.run(YEARS);
        let below_zero: Vec<usize> = (0..market.roster_size())
            .filter(|&i| market.capital(SyndicateId(i)) < 0.0)
            .collect();
        let unphysical = |pick: fn(&YearReport) -> bool| -> Vec<usize> {
            reports
                .iter()
                .filter(|r| !pick(r))
                .map(|r| r.year)
                .collect()
        };
        let cr = unphysical(|r| r.combined_ratio >= 0.0 && r.combined_ratio.is_finite());
        let avt = unphysical(|r| r.mean_avt >= 0.0 && r.mean_avt.is_finite());
        let headroom = unphysical(|r| (0.0..=1.0).contains(&r.mean_headroom));
        vec![
            invariant(
                "the run reports every year",
                reports.len() == YEARS && reports.iter().all(|r| r.year < YEARS),
                format!("{} reports", reports.len()),
            ),
            invariant(
                "capital never goes below the zero floor",
                below_zero.is_empty(),
                format!("syndicates below zero {below_zero:?}"),
            ),
            invariant(
                "the combined ratio is finite and non-negative",
                cr.is_empty(),
                format!("years {cr:?}"),
            ),
            invariant(
                "the mean AvT is finite and non-negative",
                avt.is_empty(),
                format!("years {avt:?}"),
            ),
            invariant(
                "the mean headroom is a fraction",
                headroom.is_empty(),
                format!("years {headroom:?}"),
            ),
            line(
                "cover binds over the run",
                reports.iter().any(|r| r.placements > 0),
                "no placement in any year".to_string(),
            ),
            line(
                "the true cat process fires over the run",
                reports.iter().any(|r| r.cat_events > 0),
                "no cat event in any year".to_string(),
            ),
        ]
    }

    /// S6, the Central Fund: meeting a `shortfall` from a fund of `before`
    /// pays it up to the balance and reports the rest as unpaid (left with the
    /// insured), and the balance never goes below zero.
    fn s6_fund(before: f64, shortfall: f64, payment: FundPayment, after: f64) -> Option<String> {
        let due = shortfall.min(before).max(0.0);
        let tol = rounding(before.max(shortfall));
        if after < 0.0 {
            Some(format!(
                "fund of {before} met {shortfall} to {after}, below zero"
            ))
        } else if (payment.paid - due).abs() > tol {
            Some(format!(
                "fund of {before} paid {} of a {shortfall} shortfall, not {due}",
                payment.paid
            ))
        } else if (payment.paid + payment.unpaid - shortfall.max(0.0)).abs() > tol {
            Some(format!(
                "paid {} and unpaid {} don't make the shortfall {shortfall}",
                payment.paid, payment.unpaid
            ))
        } else if (before - payment.paid - after).abs() > tol {
            Some(format!(
                "fund of {before} less paid {} is not {after}",
                payment.paid
            ))
        } else {
            None
        }
    }

    /// What an exact (`E`) re-read stores beside its counterexamples.
    struct ExactReread<'a> {
        hypothesis: &'a str,
        test: &'a str,
        clause: &'a str,
        quantity: &'a str,
        horizon_years: usize,
        note: &'a str,
    }

    /// An `E` hypothesis's slow re-read: check the invariant on every seed of
    /// `CYCLE_SEEDS` (`counterexamples` returns a seed's), store the reading in
    /// `dir` (supported if no seed has a counterexample, refuted on any one,
    /// with the count per seed), and then fail on a counterexample.
    fn reread_exact(
        read: &ExactReread,
        dir: &std::path::Path,
        counterexamples: impl Fn(u64) -> Vec<String>,
    ) -> readings::Reading {
        let found: Vec<Vec<String>> = CYCLE_SEEDS.iter().map(|&s| counterexamples(s)).collect();
        let counts: Vec<f64> = found.iter().map(|c| c.len() as f64).collect();
        let mut reader = Reader::new(
            read.hypothesis,
            read.test,
            Rule::Exact,
            &CYCLE_SEEDS,
            read.horizon_years,
            read.quantity,
        )
        .per_seed(&counts)
        .note(read.note);
        let (line, holds) = readings::on_each_seed(read.clause, &CYCLE_SEEDS, &found);
        reader.check(line.clone(), holds);
        let reading = reader.record_in(dir);
        assert!(holds, "{}: {line}", read.hypothesis);
        reading
    }

    /// How many cases an S1–S6 re-read draws on each seed.
    const S_CASES_PER_SEED: usize = 2_000;

    /// The counterexamples found over `S_CASES_PER_SEED` cases drawn on `seed`:
    /// `case` draws one case and returns each check's finding on it.
    fn drawn_counterexamples(
        seed: u64,
        mut case: impl FnMut(&mut Rng) -> Vec<Option<String>>,
    ) -> Vec<String> {
        let mut rng = Rng::seeded(seed);
        (0..S_CASES_PER_SEED)
            .flat_map(|_| case(&mut rng))
            .flatten()
            .collect()
    }

    fn between(rng: &mut Rng, low: f64, high: f64) -> f64 {
        low + (high - low) * rng.uniform()
    }

    /// A whole number in `[low, high]`.
    fn whole(rng: &mut Rng, low: usize, high: usize) -> usize {
        low + ((high - low + 1) as f64 * rng.uniform()) as usize
    }

    /// A size spread over six orders of magnitude, so rounding is exercised at
    /// every scale.
    fn amount(rng: &mut Rng) -> f64 {
        10f64.powf(between(rng, 0.0, 6.0))
    }

    /// A panel of 1–6 syndicates numbered from `first`, on a placed portion
    /// in (0.1, 1].
    fn drawn_panel(rng: &mut Rng, first: usize) -> Panel {
        let ids: Vec<SyndicateId> = (first..first + whole(rng, 1, 6)).map(SyndicateId).collect();
        let portion = 1.0 - between(rng, 0.0, 0.9);
        Panel::subscribe(&ids, portion)
    }

    /// A roster whose capitals run from empty to well above `scale`, so some
    /// members can pay their share and some can't.
    fn drawn_roster(rng: &mut Rng, size: usize, scale: f64) -> Vec<Syndicate> {
        (0..size)
            .map(|_| {
                if rng.uniform() < 0.1 {
                    Syndicate::with_capital(0.0)
                } else {
                    Syndicate::with_capital(between(rng, 0.0, 2.0 * scale))
                }
            })
            .collect()
    }

    /// A tower of 1–5 consecutive layers from zero.
    fn drawn_tower(rng: &mut Rng) -> Vec<Layer> {
        let mut attachment = 0.0;
        (0..whole(rng, 1, 5))
            .map(|_| {
                let limit = amount(rng);
                let layer = Layer { attachment, limit };
                attachment += limit;
                layer
            })
            .collect()
    }

    fn drawn_note(what: &str) -> String {
        format!(
            "{S_CASES_PER_SEED} drawn cases per seed ({what}); the value per seed is its count of counterexamples, and there is no horizon"
        )
    }

    /// Reads S1 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s1_ground_up_loss_never_exceeds_sum_insured_on_any_seed() {
        reread_exact(
            &ExactReread {
                hypothesis: "S1",
                test: "slow_s1_ground_up_loss_never_exceeds_sum_insured_on_any_seed",
                clause: "every asset's GUL lies in [0, SI], and every cat loss within the events × total SI",
                quantity: "counterexamples per seed",
                horizon_years: 0,
                note: &drawn_note(
                    "a damage fraction in [-0.5, 2.5] on an asset; the attritional peril striking an asset of drawn proneness; a territory of 1–20 assets struck by 0–4 constructed events with fractions in [-0.5, 2.5] and by a drawn year of the true cat process",
                ),
            },
            &readings::readings_dir(),
            |seed| {
                drawn_counterexamples(seed, |rng| {
                    let si = amount(rng);
                    let fraction = between(rng, -0.5, 2.5);
                    let asset = Asset {
                        sum_insured: si,
                        territory: Territory(0),
                        loss_proneness: between(rng, 0.0, 3.0),
                    };
                    let peril = AttritionalPeril {
                        occurrence_probability: rng.uniform(),
                        mean_damage_fraction: rng.uniform(),
                    };
                    let assets: Vec<Asset> = (0..whole(rng, 1, 20))
                        .map(|_| Asset::new(amount(rng), Territory(0)))
                        .collect();
                    let total: f64 = assets.iter().map(|a| a.sum_insured).sum();
                    let constructed: Vec<CatastropheEvent> = (0..whole(rng, 0, 4))
                        .map(|_| CatastropheEvent {
                            time: rng.uniform(),
                            damage_fraction: between(rng, -0.5, 2.5),
                        })
                        .collect();
                    let cat = CatastrophePeril {
                        annual_frequency: between(rng, 0.0, 3.0),
                        min_damage_fraction: between(rng, 0.001, 0.3),
                        tail_alpha: between(rng, 1.05, 2.5),
                    };
                    let drawn = cat.annual_events(rng);
                    vec![
                        s1_ground_up(si, ground_up_loss(fraction, si)),
                        s1_ground_up(si, peril.strike(&asset, rng)),
                        s1_catastrophe(
                            total,
                            constructed.len(),
                            territory_catastrophe_loss(&assets, &constructed),
                        ),
                        s1_catastrophe(
                            total,
                            drawn.len(),
                            territory_catastrophe_loss(&assets, &drawn),
                        ),
                    ]
                })
            },
        );
    }

    /// Reads S2 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s2_no_claim_arises_below_attachment_on_any_seed() {
        reread_exact(
            &ExactReread {
                hypothesis: "S2",
                test: "slow_s2_no_claim_arises_below_attachment_on_any_seed",
                clause: "no layer pays on a GUL at or below its attachment, nor more than the excess above it",
                quantity: "counterexamples per seed",
                horizon_years: 0,
                note: &drawn_note(
                    "a layer of drawn attachment and limit, read on a GUL below its attachment and on one anywhere up to three times its top",
                ),
            },
            &readings::readings_dir(),
            |seed| {
                drawn_counterexamples(seed, |rng| {
                    let layer = Layer {
                        attachment: amount(rng),
                        limit: amount(rng),
                    };
                    let below = layer.attachment * rng.uniform();
                    let anywhere = 3.0 * (layer.attachment + layer.limit) * rng.uniform();
                    vec![
                        s2_attachment(layer, below, layer.insured_loss(below)),
                        s2_attachment(
                            layer,
                            layer.attachment,
                            layer.insured_loss(layer.attachment),
                        ),
                        s2_attachment(layer, anywhere, layer.insured_loss(anywhere)),
                    ]
                })
            },
        );
    }

    /// Reads S3 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s3_no_layer_or_tower_pays_above_its_bound_on_any_seed() {
        reread_exact(
            &ExactReread {
                hypothesis: "S3",
                test: "slow_s3_no_layer_or_tower_pays_above_its_bound_on_any_seed",
                clause: "every layer pays within [0, limit], and every tower no more than the GUL",
                quantity: "counterexamples per seed",
                horizon_years: 0,
                note: &drawn_note(
                    "a tower of 1–5 consecutive layers of drawn limits, read on a GUL up to 1.5 times its top",
                ),
            },
            &readings::readings_dir(),
            |seed| {
                drawn_counterexamples(seed, |rng| {
                    let layers = drawn_tower(rng);
                    let top: f64 = layers.iter().map(|l| l.limit).sum();
                    let gul = 1.5 * top * rng.uniform();
                    let mut found: Vec<Option<String>> = layers
                        .iter()
                        .map(|&l| s3_layer(l, l.insured_loss(gul)))
                        .collect();
                    found.push(s3_tower(
                        gul,
                        Tower::new(layers).aggregate_insured_loss(gul),
                    ));
                    found
                })
            },
        );
    }

    /// Reads S4 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s4_a_panel_settles_its_layers_loss_on_every_seed() {
        reread_exact(
            &ExactReread {
                hypothesis: "S4",
                test: "slow_s4_a_panel_settles_its_layers_loss_on_every_seed",
                clause: "every in-force layer's settlements (settled plus shortfall) sum across its panel to its placed insured loss",
                quantity: "counterexamples per seed",
                horizon_years: 0,
                note: &drawn_note(
                    "a tower of 1–5 layers in force, each on a panel of 1–6 drawn from a shared roster of 8 at a placed portion in (0.1, 1], members' capital from zero to twice their share; settled through the full cascade",
                ),
            },
            &readings::readings_dir(),
            |seed| {
                drawn_counterexamples(seed, |rng| {
                    let layers = drawn_tower(rng);
                    let tower: Vec<PlacedLayer> = layers
                        .iter()
                        .map(|&layer| {
                            let first = whole(rng, 0, 2);
                            PlacedLayer {
                                layer,
                                panel: drawn_panel(rng, first),
                                inception: 0.0,
                                expiry: 1.0,
                            }
                        })
                        .collect();
                    let top: f64 = layers.iter().map(|l| l.limit).sum();
                    let gul = 1.2 * top * rng.uniform();
                    let mut roster = drawn_roster(rng, 8, top / 3.0);
                    let settlements = settle_placed_tower(&tower, gul, 0.5, &mut roster);
                    let mut at = 0;
                    tower
                        .iter()
                        .map(|placed| {
                            let n = placed.panel.entries.len();
                            let found = s4_panel(
                                placed.layer.insured_loss(gul),
                                placed.panel.placed_portion(),
                                &settlements[at..at + n],
                            );
                            at += n;
                            found
                        })
                        .collect()
                })
            },
        );
    }

    /// Reads S5 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s5_expired_layers_generate_no_claims_on_any_seed() {
        reread_exact(
            &ExactReread {
                hypothesis: "S5",
                test: "slow_s5_expired_layers_generate_no_claims_on_any_seed",
                clause: "only in-force layers settle, and a syndicate on no in-force layer keeps its capital",
                quantity: "counterexamples per seed",
                horizon_years: 0,
                note: &drawn_note(
                    "a tower of 1–5 layers, each on its own panel of 1–6 with a drawn term inside the year, settled on a GUL at a drawn date",
                ),
            },
            &readings::readings_dir(),
            |seed| {
                drawn_counterexamples(seed, |rng| {
                    let layers = drawn_tower(rng);
                    let mut first = 0;
                    let tower: Vec<PlacedLayer> = layers
                        .iter()
                        .map(|&layer| {
                            let panel = drawn_panel(rng, first);
                            first += panel.entries.len();
                            let inception = between(rng, 0.0, 0.6);
                            PlacedLayer {
                                layer,
                                panel,
                                inception,
                                expiry: inception + between(rng, 0.0, 0.6),
                            }
                        })
                        .collect();
                    let top: f64 = layers.iter().map(|l| l.limit).sum();
                    let gul = 1.2 * top * rng.uniform();
                    let date = rng.uniform();
                    let before = drawn_roster(rng, first, top / 3.0);
                    let mut after = before.clone();
                    let settlements = settle_placed_tower(&tower, gul, date, &mut after);
                    vec![s5_expired(&tower, date, settlements.len(), &before, &after)]
                })
            },
        );
    }

    /// Reads S6 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s6_payments_never_take_a_syndicate_below_zero_on_any_seed() {
        reread_exact(
            &ExactReread {
                hypothesis: "S6",
                test: "slow_s6_payments_never_take_a_syndicate_below_zero_on_any_seed",
                clause: "every payment leaves capital at or above zero, the member paying its own share or its capital, whichever is less, with the rest its shortfall; the Central Fund meets a shortfall up to its balance, never below zero, and reports the rest unpaid",
                quantity: "counterexamples per seed",
                horizon_years: 0,
                note: &drawn_note(
                    "a claim on a syndicate of drawn capital (a tenth empty); a layer loss on a panel of 1–6 of drawn capitals, its shortfall met by a Central Fund of drawn balance (a tenth empty); an underwriting year of drawn reserving bias in [-0.9, 0.9] developed to RITC against a thin syndicate",
                ),
            },
            &readings::readings_dir(),
            |seed| {
                drawn_counterexamples(seed, |rng| {
                    let mut found = Vec::new();

                    let claim = amount(rng);
                    let mut one = drawn_roster(rng, 1, claim)[0];
                    let before = one.capital();
                    let s = one.settle(claim);
                    found.push(s6_settle(before, claim, s, one.capital()));

                    let panel = drawn_panel(rng, 0);
                    let loss = amount(rng);
                    let before = drawn_roster(rng, panel.entries.len(), loss / 3.0);
                    let mut after = before.clone();
                    let settlements = panel.settle(loss, &mut after);
                    for (entry, &s) in panel.entries.iter().zip(&settlements) {
                        let m = entry.syndicate.0;
                        found.push(s6_settle(
                            before[m].capital(),
                            entry.share * loss,
                            s,
                            after[m].capital(),
                        ));
                    }
                    // The Central Fund meets the panel's shortfall, from a
                    // balance anywhere from empty to twice it.
                    let shortfall: f64 = settlements.iter().map(|s| s.shortfall).sum();
                    let balance = if rng.uniform() < 0.1 {
                        0.0
                    } else {
                        between(rng, 0.0, 2.0 * shortfall)
                    };
                    let mut fund = CentralFund::with_balance(balance);
                    let payment = fund.meet(shortfall);
                    found.push(s6_fund(balance, shortfall, payment, fund.balance()));

                    let outstanding = amount(rng);
                    let mut account =
                        UnderwritingYearAccount::open(0, outstanding, between(rng, -0.9, 0.9));
                    let mut thin = Syndicate::with_capital(between(rng, 0.0, 0.3 * outstanding));
                    while !account.is_closed() {
                        let movement = account.develop();
                        if movement > 0.0 {
                            let before = thin.capital();
                            let s = thin.settle(movement);
                            found.push(s6_settle(before, movement, s, thin.capital()));
                        } else {
                            thin.credit(-movement);
                        }
                    }
                    found
                })
            },
        );
    }

    /// Reads S7 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s7_aggregate_attritional_cv_falls_with_pool_size_over_the_panel() {
        let mut identical = Vec::new();
        let mut heterogeneous = Vec::new();
        let mut lines = Vec::new();
        for &seed in &CYCLE_SEEDS {
            let cvs = s7_identical_pool_cvs(&mut Rng::seeded(seed));
            let (het, mut clauses) = s7_heterogeneous_pool_cvs(seed, &mut Rng::seeded(seed));
            clauses.extend(s7_line(S7_IDENTICAL, &cvs, S7_IDENTICAL_COMPRESSION));
            clauses.extend(s7_line(
                S7_HETEROGENEOUS,
                &het,
                S7_HETEROGENEOUS_COMPRESSION,
            ));
            identical.push(cvs);
            heterogeneous.push(het);
            lines.push(clauses);
        }
        let compression: Vec<f64> = identical.iter().map(|c| c[0] / c[3]).collect();
        let mut reader = Reader::new(
            "S7",
            "slow_s7_aggregate_attritional_cv_falls_with_pool_size_over_the_panel",
            Rule::Directional,
            &CYCLE_SEEDS,
            0,
            "end-to-end CV compression on the identical pool, 50 to 3,200 (√64 = 8), per seed",
        )
        .per_seed(&compression)
        .note(
            "each seed draws the strikes (4,000 years per pool size on the identical pool, 2,000 on the heterogeneous one) and the heterogeneous pool's population; no horizon",
        );
        reader.direction(
            "ln(CV at 3,200 / CV at 50), identical pool",
            &identical
                .iter()
                .map(|c| log_cv_change(c[0], c[3]))
                .collect::<Vec<_>>(),
            Sign::Negative,
        );
        reader.direction(
            "ln(CV at 800 / CV at 50), heterogeneous pool",
            &heterogeneous
                .iter()
                .map(|c| log_cv_change(c[0], c[2]))
                .collect::<Vec<_>>(),
            Sign::Negative,
        );
        check_on_each_seed(&mut reader, &lines);
        reader.record();
    }

    /// Reads S8 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s8_catastrophe_cv_is_flat_in_pool_size_and_falls_across_zones_over_the_panel() {
        let mut spread_change = Vec::new();
        let mut flatness = Vec::new();
        let mut lines = Vec::new();
        for &seed in &CYCLE_SEEDS {
            let (by_pool, by_spread) = s8_cvs(&mut Rng::seeded(seed));
            spread_change.push(log_cv_change(by_spread[0], by_spread[3]));
            flatness.push(by_pool[3] / by_pool[0]);
            lines.push(s8_line(&by_pool, &by_spread));
        }
        let mut reader = Reader::new(
            "S8",
            "slow_s8_catastrophe_cv_is_flat_in_pool_size_and_falls_across_zones_over_the_panel",
            Rule::Directional,
            &CYCLE_SEEDS,
            0,
            "within one zone, the cat CV at 800 over the CV at 50 (flat: 1), per seed",
        )
        .per_seed(&flatness)
        .note(
            "each seed draws 12,000 years per configuration; no horizon. The flat half names no sign, so it is read on the test's line alone",
        );
        reader.direction(
            "ln(CV across 64 zones / CV in one zone), 1,024 assets",
            &spread_change,
            Sign::Negative,
        );
        check_on_each_seed(&mut reader, &lines);
        reader.record();
    }

    /// Runs `run` on `seed`, catching a panic (a substrate check failing inside
    /// the run) as the failed invariant that the run completes, so the reading
    /// is stored before the test fails on it.
    fn completed(seed: u64, run: impl FnOnce(u64) -> Vec<Clause>) -> Vec<Clause> {
        const COMPLETES: &str =
            "the run completes, every settlement passing the engine's own check";
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(seed))) {
            Ok(mut clauses) => {
                clauses.insert(0, invariant(COMPLETES, true, String::new()));
                clauses
            }
            Err(panic) => {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                vec![invariant(COMPLETES, false, format!("panicked: {message}"))]
            }
        }
    }

    /// Reads S9 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s9_the_engines_run_holds_the_substrate_over_the_panel() {
        let mut attritional_change = Vec::new();
        let mut lines = Vec::new();
        for &seed in &CYCLE_SEEDS {
            let cvs = s9_pooling_cvs(&mut Rng::seeded(seed));
            attritional_change.push(log_cv_change(cvs[0], cvs[1]));
            let mut clauses = completed(seed, s9_run_line);
            clauses.extend(s9_pooling_line(cvs));
            lines.push(clauses);
        }
        let mut reader = Reader::new(
            "S9",
            "slow_s9_the_engines_run_holds_the_substrate_over_the_panel",
            Rule::Directional,
            &CYCLE_SEEDS,
            40,
            "ln(attritional CV at 800 / CV at 200) on the engine's peril, per seed",
        )
        .per_seed(&attritional_change)
        .note(
            "settlement half (E): the small market run 40 years on each seed; pooling half (D): 6,000 drawn years per pool size on each seed. The cat half names no sign, so it is read on the test's line alone",
        );
        reader.direction(
            "ln(attritional CV at 800 / CV at 200)",
            &attritional_change,
            Sign::Negative,
        );
        let invariants_hold = check_on_each_seed(&mut reader, &lines);
        let reading = reader.record();
        assert!(
            invariants_hold,
            "S9 settlement counterexample: {:?}",
            reading.lines
        );
    }

    /// Reads S10 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_s10_the_insolvency_path_over_the_panel() {
        // Read in P14's market, the homogeneous, biased arm: the variant meant
        // to reach the floor on part of a panel. A seed whose market
        // never reaches it checks only the invariants, and misses every step
        // of the path.
        let biased = belief_arm("homogeneous_biased", 0.02, -0.6, None);
        let mut failed = Vec::new();
        let mut lines = Vec::new();
        for &seed in &CYCLE_SEEDS {
            let mut founders_down = 0;
            lines.push(completed(seed, |s| {
                let market = homogeneity_market(&biased, s, FAILURE_CAPITAL_SCALE);
                let (down, clauses) = s10_path(market, SWEEP_YEARS);
                founders_down = down;
                clauses
            }));
            failed.push(founders_down as f64);
        }
        let mut reader = Reader::new(
            "S10",
            "slow_s10_the_insolvency_path_over_the_panel",
            Rule::Exact,
            &CYCLE_SEEDS,
            SWEEP_YEARS,
            "founders the first shock puts on the floor, per seed",
        )
        .per_seed(&failed);
        // The path is read across the panel as one precondition, the seeds
        // it runs end to end on against its line; the exact clauses stay per
        // seed, where one counterexample refutes.
        let missed = check_path_across_the_panel(
            &mut reader,
            &mut lines,
            S10_END_TO_END,
            &S10_STEPS,
            S10_PANEL_LINE,
        );
        let mut reader = reader.note(&format!(
            "P14's market on each seed: the reference market with founders and entrants at {FAILURE_CAPITAL_SCALE} of their opening capital, homogeneous optimistic cat belief (spread 0.02, bias -0.6), inheritance off, entry live, {SWEEP_YEARS} years. The exact clauses are checked on every seed; the path is counted across the panel on the seeds where every step holds. By step: {missed}"
        ));
        let invariants_hold = check_on_each_seed(&mut reader, &lines);
        let reading = reader.record();
        assert!(invariants_hold, "S10 counterexample: {:?}", reading.lines);
    }

    /// The seed panel the cycle experiment is read over. Twelve contiguous seeds
    /// fixed in advance — the reference seed plus the eleven after it — so the
    /// panel is the market's own distribution and not a set chosen for the answer
    /// it gives.
    pub(crate) const CYCLE_SEEDS: [u64; 12] = [
        2024, 2025, 2026, 2027, 2028, 2029, 2030, 2031, 2032, 2033, 2034, 2035,
    ];
    /// The reference seed of the panel: the one the single-trajectory reads
    /// (hard/soft phase, AvT swing, cat years above benign years) are taken on.
    const CYCLE_REFERENCE_SEED: u64 = CYCLE_SEEDS[0];
    pub(crate) const CYCLE_YEARS: usize = 80;

    /// How many times a run's rate index crosses its own mean — the countable
    /// trace of an oscillation, as against a monotone drift.
    fn mean_crossings(rate: &[f64]) -> usize {
        let mean = rate.iter().sum::<f64>() / rate.len() as f64;
        rate.windows(2)
            .filter(|w| (w[0] - mean) * (w[1] - mean) < 0.0)
            .count()
    }

    /// Reads P1.1 and P1.2 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_a_multi_decade_run_oscillates_in_rate_and_runs_cat_years_above_benign() {
        // Over decades the market rate oscillates on a multi-year cycle, and the
        // major-cat years run a higher combined ratio than the benign years.
        // Both emerge purely from the population of local AvT rules
        // colliding with the true loss process; nothing here is hardcoded. Eighty
        // years gives a multi-year oscillation room to repeat several times.
        //
        // The OSCILLATION half of the claim is read over a twelve-seed panel, not
        // one trajectory. Crossing counts swing hard from seed to seed, so a
        // single-seed threshold asserts a seed rather than a margin. The claim
        // that survives that spread is distributional — the typical run
        // oscillates, and almost every run does.
        let panel: Vec<Vec<YearReport>> = CYCLE_SEEDS
            .iter()
            .map(|&seed| demonstration_market(seed).run(CYCLE_YEARS))
            .collect();

        let mut crossings: Vec<usize> = panel
            .iter()
            .map(|reports| {
                mean_crossings(&reports.iter().map(|r| r.rate_index).collect::<Vec<f64>>())
            })
            .collect();
        let per_seed: Vec<f64> = crossings.iter().map(|&c| c as f64).collect();
        let panel_report: Vec<(u64, usize)> = CYCLE_SEEDS
            .iter()
            .copied()
            .zip(crossings.iter().copied())
            .collect();
        crossings.sort_unstable();
        let median = crossings[crossings.len() / 2];
        let mean_crossings_per_run =
            crossings.iter().sum::<usize>() as f64 / crossings.len() as f64;
        let oscillating = crossings.iter().filter(|&&c| c >= 3).count();
        let mut p1_1 = Reader::new(
            "P1.1",
            "slow_a_multi_decade_run_oscillates_in_rate_and_runs_cat_years_above_benign",
            Rule::TestLine,
            &CYCLE_SEEDS,
            CYCLE_YEARS,
            "crossings of the run's own mean rate index, per seed",
        )
        .per_seed(&per_seed)
        .note(&format!("per seed (seed, crossings): {panel_report:?}"));

        // The typical run oscillates on a multi-year cycle.
        p1_1.check(
            format!("the median run's crossings {median} >= 4"),
            median >= 4,
        );
        p1_1.check(
            format!("the panel mean {mean_crossings_per_run:.4} >= 4"),
            mean_crossings_per_run >= 4.0,
        );
        // And oscillation is the rule rather than a minority of lucky runs. Three
        // crossings over eighty years is the floor for calling a path oscillatory
        // at all; the claim is that all but the odd quiet run clears it.
        p1_1.check(
            format!("{oscillating} of 12 seeds cross at least 3 times (at least 9)"),
            oscillating >= 9,
        );
        // Nothing in the panel drifts monotonically off its own mean.
        p1_1.check(
            format!(
                "every seed crosses at least once: the fewest is {}",
                crossings[0]
            ),
            crossings[0] >= 1,
        );
        p1_1.record();

        // The single-trajectory reads — the shape of one run — are taken on the
        // reference seed.
        let reference = CYCLE_SEEDS
            .iter()
            .position(|&s| s == CYCLE_REFERENCE_SEED)
            .expect("the reference seed is in the panel");
        let reports = &panel[reference];
        let rate: Vec<f64> = reports.iter().map(|r| r.rate_index).collect();
        let mut p1_2 = Reader::new(
            "P1.2",
            "slow_a_multi_decade_run_oscillates_in_rate_and_runs_cat_years_above_benign",
            Rule::TestLine,
            &[CYCLE_REFERENCE_SEED],
            CYCLE_YEARS,
            "the reference seed's rate index, mean AvT and mean combined ratio by major-cat and benign years (one seed: no interval)",
        );

        // A hard phase (rate above the technical floor) AND a soft phase (rate
        // competed below it) both appear — the market is not stuck on one side.
        let hard = rate.iter().cloned().fold(f64::MIN, f64::max);
        let soft = rate.iter().cloned().fold(f64::MAX, f64::min);
        // Above the technical floor with a margin; followers conceding on price
        // keep the hard peak a shade below a market without price herding.
        p1_2.check(
            format!("the rate index peaks at {hard:.4} > 1.04"),
            hard > 1.04,
        );
        p1_2.check(
            format!("the rate index falls to {soft:.4} < 0.97"),
            soft < 0.97,
        );

        // The mean AvT itself spans soft and hard over the run.
        let mean_avt: Vec<f64> = reports.iter().map(|r| r.mean_avt).collect();
        let avt_hi = mean_avt.iter().cloned().fold(f64::MIN, f64::max);
        let avt_lo = mean_avt.iter().cloned().fold(f64::MAX, f64::min);
        p1_2.check(format!("mean AvT reaches {avt_hi:.4} > 1.0"), avt_hi > 1.0);
        p1_2.check(
            format!("mean AvT falls to {avt_lo:.4} < 0.85"),
            avt_lo < 0.85,
        );

        // The run's major-cat years have a higher mean combined ratio than its
        // benign years, on the end state's split (*Major-cat and benign years*).
        // Lloyd's property class runs 101.4% against 73.8% gross (§6), and its
        // two kinds of year overlap, so P1.2 asks for the ordering, not two
        // humps or a peak; C6 and C7 read the levels.
        let years: Vec<calibration::CalibrationYear> = reports
            .iter()
            .map(calibration::CalibrationYear::from)
            .collect();
        let cat_cr = calibration::combined_ratio(&years, calibration::Years::MajorCat);
        let benign_cr = calibration::combined_ratio(&years, calibration::Years::Benign);
        let mut p1_2 = p1_2.note(&format!(
            "mean combined ratio: major-cat years {cat_cr:.4}, benign years {benign_cr:.4}"
        ));
        p1_2.check(
            format!(
                "the major-cat years' mean combined ratio {cat_cr:.4} > the benign years' {benign_cr:.4}"
            ),
            cat_cr > benign_cr,
        );
        p1_2.record();
    }

    #[test]
    fn a_genome_drawn_from_the_population_varies_around_the_population_centre() {
        // P6 scope guard: an entrant's genome is drawn from the SAME population
        // distribution the market was formed from — no survivor-weighted
        // inheritance, no mutation (that is selection's job, P12). Draws are
        // heterogeneous and stay inside the population's support.
        let population = GenomePopulation::new(test_genome(0.5), 0.3);
        let mut rng = Rng::seeded(17);

        let a = population.sample(&mut rng);
        let b = population.sample(&mut rng);
        assert!(
            a != b,
            "successive draws are heterogeneous, not clones of the centre"
        );

        let centre = test_genome(0.5);
        for _ in 0..200 {
            let g = population.sample(&mut rng);
            let within =
                |drawn: f64, base: f64| drawn >= base * 0.7 - 1e-9 && drawn <= base * 1.3 + 1e-9;
            assert!(
                within(g.avt.share_appetite, centre.avt.share_appetite),
                "share-appetite inside the population support: {}",
                g.avt.share_appetite
            );
            assert!(
                within(g.pricing.hurdle_rate, centre.pricing.hurdle_rate),
                "hurdle rate inside the population support: {}",
                g.pricing.hurdle_rate
            );
            assert!(
                within(
                    g.cat_model.annual_frequency,
                    centre.cat_model.annual_frequency
                ),
                "cat-model frequency inside the population support: {}",
                g.cat_model.annual_frequency
            );
            // The tail index is *derived* from the believed minimum and mean damage
            // (the load parameterisation, P14), so the support the spread bounds is
            // the mean damage; alpha follows it and ranges wider.
            assert!(
                within(
                    g.cat_model.believed_mean_damage(),
                    centre.cat_model.believed_mean_damage()
                ),
                "cat-model mean damage inside the population support: {}",
                g.cat_model.believed_mean_damage()
            );
            assert!(
                g.exposure.tail_trials == centre.exposure.tail_trials,
                "non-selectable calibration is carried, not jittered"
            );
        }
    }

    #[test]
    fn committed_capital_only_trades_after_the_formation_lag() {
        // P6: entry is lagged. Capital that commits at the end of a profitable year
        // cannot underwrite until it has been through formation, so no entrant
        // appears for `formation_lag` years however attractive the return is.
        //
        // The fixture fixes what commits, so the case arises on every run: one
        // entrant's worth of capital is already waiting to commit when the run
        // starts, and the hurdle is out of reach, so nothing else ever does. The
        // engine commits it at the end of year 0, and it must come online in
        // year `1 + lag` exactly: not before, not after, and as one syndicate.
        let lag = 3;
        let supply = CapitalSupply {
            hurdle_spread: 1e9,
            marginal_return_slope: 0.00001,
            formation_lag: lag,
            entrant_capital: 400.0,
            population: GenomePopulation::new(test_genome(0.5), 0.25),
            inheritance: None,
        };
        let mut market = small_market(5).with_capital_supply(supply);
        market.unformed_capital = supply.entrant_capital;
        let founders = market.roster_size();

        for year in 0..12 {
            let report = market.step_year();
            let (expected_entrants, expected_roster) = match year {
                y if y <= lag => (0, founders),
                y if y == lag + 1 => (1, founders + 1),
                _ => (0, founders + 1),
            };
            assert_eq!(
                report.entrants,
                expected_entrants,
                "year {year}: capital committed at the end of year 0 comes online in year {} exactly",
                lag + 1
            );
            assert_eq!(
                market.roster_size(),
                expected_roster,
                "year {year}: the roster is the founders plus what has cleared formation"
            );
        }
    }

    #[test]
    fn an_entrant_starts_with_fresh_capital_and_no_broker_relationships() {
        // P6: new capacity instantiates as a NEW syndicate — fresh capital (not a
        // slice of an incumbent's), a genome drawn from the population, and no
        // broker relationships at all, so it must earn its way onto shortlists
        // over years rather than arriving with an incumbent's book.
        //
        // The fixture makes both exact on every run. One entrant's worth of
        // capital is waiting to commit when the run starts and nothing else ever
        // does (the hurdle is out of reach), so exactly one entrant comes online,
        // in year `1 + lag`. Its genome allows no line at all (a per-risk line
        // fraction of zero), so it declines every risk: no premium, no loss, no
        // levy, and the small market earns no yield, so after its first year its
        // balance is still exactly the capital it was founded with. And a broker
        // that starts an entrant at zero can lift it by at most `1 − inertia` in
        // one year-end, however the year went.
        let lag = 2;
        let mut never_writes = test_genome(0.5);
        never_writes.exposure.line_fraction = 0.0;
        let supply = CapitalSupply {
            hurdle_spread: 1e9,
            marginal_return_slope: 0.00001,
            formation_lag: lag,
            entrant_capital: 400.0,
            population: GenomePopulation::new(never_writes, 0.25),
            inheritance: None,
        };
        let mut market = small_market(5).with_capital_supply(supply);
        market.unformed_capital = supply.entrant_capital;
        let incumbents = market.roster_size();
        let reports = market.run(lag + 2);

        assert_eq!(
            reports[lag + 1].entrants,
            1,
            "the committed capital comes online in year {}",
            lag + 1
        );
        assert_eq!(market.roster_size(), incumbents + 1, "one entrant joins");

        let entrant = SyndicateId(incumbents);
        assert_eq!(
            market.capital(entrant),
            supply.entrant_capital,
            "an entrant is founded with exactly the fresh capital that committed"
        );
        for b in 0..2 {
            let inertia = market.brokers[b].inertia;
            let score = market.relationship(BrokerId(b), entrant);
            assert!(
                score <= 1.0 - inertia + 1e-12,
                "broker {b} met the entrant with no relationship, so one year lifts it to at most {}, got {score}",
                1.0 - inertia
            );
        }
    }

    /// S10's end-to-end check (`docs/system-design/end-state.md`): the path from
    /// insolvency through runoff to entry still runs.
    #[test]
    fn a_syndicate_driven_to_the_floor_runs_off_and_capacity_re_enters_through_entry() {
        // The reference market puts no syndicate on the floor, so the path runs
        // only in a stressed market: the small market with its founders at
        // half their opening capital, a shared optimistic cat belief (P14's
        // condition) and entrants funded at full opening capital.
        // Each step has its own fast test (runoff writes nothing new, runoff
        // settles in-force layers, an entrant arrives fresh); this one checks
        // they still join up in a running market. Every settlement on the way
        // is checked against the substrate invariants as it happens. The line
        // is shared with S10's slow re-read.
        assert_line(&s10_path(s10_stressed_market(1), 10).1);
    }

    #[test]
    fn the_fast_s10_market_opens_founders_at_half_their_opening_capital_and_entrants_at_theirs() {
        // Stated on the basis P14's market is: a fraction of what founders
        // open at under the calibrated belief, read before the belief is
        // biased. Entrants are funded at the population centre's full opening
        // capital, so entry can lift capacity after the shock.
        let market = s10_stressed_market(1);
        let truth = small_market(1);
        for i in 0..market.roster_size() {
            let genome = truth.genome(SyndicateId(i));
            assert_eq!(
                market.capital(SyndicateId(i)),
                FAST_S10_SCALE * truth.opening_capital(&genome),
                "founder {i}"
            );
        }
        assert_eq!(
            market.capital_supply().unwrap().entrant_capital,
            truth.opening_capital(&test_genome(0.5))
        );
    }

    /// The fast S10 check's capital scale: its founders open at half their
    /// opening capital (in the small market the requirement sets it). The
    /// check reads one chosen seed for 10 years, so its market has to put a
    /// founder on the floor there: it checks the path joins up, it is not a
    /// reading. Half is the position its old quarter of a fixed 1,000 held
    /// (250, 0.53 of the small market's opening capital of 474).
    const FAST_S10_SCALE: f64 = 0.5;

    /// The fast S10 check's stressed market on `seed`: the small market with
    /// its founders at [`FAST_S10_SCALE`] of their opening capital, a shared
    /// optimistic cat belief (P14's condition), and entry wired after the
    /// scale, so entrants arrive at the population centre's full opening
    /// capital.
    fn s10_stressed_market(seed: u64) -> Market {
        let market = small_market(seed)
            .with_capital_at_opening_requirement()
            .with_capital_scale(FAST_S10_SCALE);
        let centre = test_genome(0.5);
        let supply = CapitalSupply {
            hurdle_spread: 0.002,
            marginal_return_slope: 0.00001,
            formation_lag: 2,
            entrant_capital: market.opening_capital(&centre),
            population: GenomePopulation::new(centre, 0.25),
            inheritance: None,
        };
        let beliefs = CatBeliefPopulation {
            centre: centre.cat_model,
            heterogeneity_spread: 0.02,
            shared_bias: -0.6,
        };
        market.with_capital_supply(supply).with_cat_beliefs(beliefs)
    }

    /// S10's precondition that the path's case arose: on a panel it is read
    /// across the seeds ([`seeds_where_the_case_arose`]), not on each.
    const S10_FLOOR: &str = "a founder reaches the floor";

    /// S10's precondition across the panel (`docs/system-design/end-state.md`):
    /// the path runs end to end, every one of [`S10_STEPS`] on the same seed.
    const S10_END_TO_END: &str = "the path runs end to end";

    /// S10's line for its path across the panel: it runs end to end on at
    /// least 3 of the 12 seeds. Coverage, not a rate: enough seeds that one
    /// lucky seed can't carry the exact clauses.
    const S10_PANEL_LINE: usize = 3;

    /// The steps of S10's path, in order: a seed that misses one never
    /// reaches those after it.
    const S10_STEPS: [&str; 5] = [S10_FLOOR, S10_SURVIVES, S10_ENTRY, S10_LIFTS, S10_WRITES];
    const S10_SURVIVES: &str = "some capacity survives the shock";
    const S10_ENTRY: &str = "capacity re-enters through entry after the shock";
    const S10_LIFTS: &str = "entry lifts solvent capacity above the shock year's";
    const S10_WRITES: &str = "an entrant writes business";

    #[test]
    fn every_s10_precondition_is_read_across_the_panel() {
        // A precondition missing from the path's steps would be read on each
        // seed, where one seed's miss holds the reading back: the text says
        // the path is read only across the panel.
        let (_, clauses) = s10_path(s10_stressed_market(1), 10);
        let preconditions: Vec<&str> = clauses
            .iter()
            .filter(|c| c.kind == Kind::Precondition)
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(
            preconditions, S10_STEPS,
            "seed 1's run reaches every precondition, each a step of the path, in order"
        );
    }

    /// S10's path in `market` over `years`. Exact clauses are what must hold
    /// on any run (the floor is absorbing, runoff writes nothing, each
    /// insolvency is counted once, the roster is founders plus entrants, the
    /// year counts each founder that hits the floor); the rest are
    /// preconditions that the run exercised the path (a founder reaches the
    /// floor, some capacity survives, entry follows and writes). Returns with them how many founders the first shock put on the
    /// floor (zero if none reached it).
    fn s10_path(mut market: Market, years: usize) -> (usize, Vec<Clause>) {
        let founders = market.roster_size();
        let mut reports: Vec<YearReport> = Vec::new();
        let mut capital: Vec<Vec<f64>> = Vec::new();
        let mut share: Vec<Vec<f64>> = Vec::new();
        for _ in 0..years {
            reports.push(market.step_year());
            let n = market.roster_size();
            capital.push((0..n).map(|i| market.capital(SyndicateId(i))).collect());
            share.push((0..n).map(|i| market.panel_share(SyndicateId(i))).collect());
        }

        let mut clauses = Vec::new();

        // Runoff: once on the floor a syndicate never leaves it, and writes no
        // new business in any later year. Checked for every syndicate, founder
        // or entrant, from the year it first reaches the floor.
        let n = market.roster_size();
        let mut left_floor = Vec::new();
        let mut wrote = Vec::new();
        for i in 0..n {
            let Some(down) = (0..years).find(|&y| capital[y].get(i).is_some_and(|&c| c <= 0.0))
            else {
                continue;
            };
            for y in down + 1..years {
                if capital[y][i] != 0.0 {
                    left_floor.push(format!("syndicate {i} in year {y}, down since {down}"));
                }
                if share[y][i] != 0.0 {
                    wrote.push(format!("syndicate {i} in year {y}, down since {down}"));
                }
            }
        }
        clauses.push(invariant(
            "a syndicate on the floor stays at zero capital",
            left_floor.is_empty(),
            format!("left the floor: {left_floor:?}"),
        ));
        clauses.push(invariant(
            "a syndicate on the floor writes nothing in any later year",
            wrote.is_empty(),
            format!("wrote in runoff: {wrote:?}"),
        ));
        // An insolvency is counted once per syndicate: the run's count is the
        // number of syndicates it leaves on the floor.
        let counted: usize = reports.iter().map(|r| r.insolvencies).sum();
        let down = (0..n).filter(|&i| capital[years - 1][i] <= 0.0).count();
        clauses.push(invariant(
            "each syndicate's insolvency is counted once",
            counted == down,
            format!("{counted} insolvencies counted, {down} syndicates on the floor"),
        ));
        let entrants: usize = reports.iter().map(|r| r.entrants).sum();
        clauses.push(invariant(
            "the roster is the founders plus every entrant",
            n == founders + entrants,
            format!("roster {n}, founders {founders}, entrants {entrants}"),
        ));

        // Founders are driven to the floor, and the year's report counts them.
        let shock = (0..years).find(|&y| (0..founders).any(|i| capital[y][i] <= 0.0));
        clauses.push(precondition(
            S10_FLOOR,
            shock.is_some(),
            format!("no founder reached the floor in {years} years"),
        ));
        let Some(shock) = shock else {
            return (0, clauses);
        };
        let failed = (0..founders).filter(|&i| capital[shock][i] <= 0.0).count();
        clauses.push(invariant(
            "the year counts each founder that hit the floor",
            reports[shock].insolvencies == failed,
            format!(
                "year {shock} counts {} insolvencies, {failed} founders hit the floor",
                reports[shock].insolvencies
            ),
        ));
        clauses.push(precondition(
            S10_SURVIVES,
            failed < founders,
            format!("all {founders} founders failed in year {shock}"),
        ));

        // Capacity re-enters through entry: entrants come online after the
        // shock, lift the solvent count above what the shock left, and write.
        let entry = (shock + 1..years).find(|&y| reports[y].entrants > 0);
        clauses.push(precondition(
            S10_ENTRY,
            entry.is_some(),
            format!("no entrant after the shock in year {shock}"),
        ));
        let Some(entry) = entry else {
            return (failed, clauses);
        };
        clauses.push(precondition(
            S10_LIFTS,
            reports[entry].solvent_count > reports[shock].solvent_count,
            format!(
                "year {entry}'s {} solvent !> year {shock}'s {}",
                reports[entry].solvent_count, reports[shock].solvent_count
            ),
        ));
        clauses.push(precondition(
            S10_WRITES,
            (entry..years).any(|y| share[y].iter().skip(founders).sum::<f64>() > 0.0),
            format!("no entrant that came online in year {entry} writes"),
        ));
        (failed, clauses)
    }

    #[test]
    fn capacity_arrives_only_through_entry_and_nothing_ever_leaves_the_roster() {
        // The exact substrate half of the slow multi-decade test below, kept in
        // the fast lane so it blocks: the roster is the founders plus every
        // entrant (there is no exit), and the solvent count never rises in a
        // year without an entrant.
        let mut market = demonstration_market(2024);
        let founders = market.roster_size();
        let reports = market.run(20);
        let entrants: usize = reports.iter().map(|r| r.entrants).sum();
        assert!(entrants > 0, "capital comes online inside 20 years");
        assert_eq!(
            market.roster_size(),
            founders + entrants,
            "the roster is the founders plus every entrant"
        );
        for w in reports.windows(2) {
            if w[1].solvent_count > w[0].solvent_count {
                assert!(
                    w[1].entrants > 0,
                    "year {} gained capacity without an entrant",
                    w[1].year
                );
            }
        }
    }

    /// Reads P6.1 and P6.2 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_a_multi_decade_run_grows_capacity_only_through_lagged_entry_and_re_softens() {
        // Counter-cyclical capacity over decades in the reference market.
        // Capacity is supplied by endogenous entry alone: the roster grows ONLY in
        // years lagged capital comes online, never by fiat, and no syndicate ever
        // withdraws (there is no exit mechanism — a departure could only be the
        // zero floor). As entrants
        // build capacity the market re-softens: headroom is abundant and the mean
        // ask sits further below the technical floor late in the run than early.
        const TEST: &str =
            "slow_a_multi_decade_run_grows_capacity_only_through_lagged_entry_and_re_softens";
        let mut market = demonstration_market(2024);
        let reports = market.run(60);
        let mut p6_1 = Reader::new(
            "P6.1",
            TEST,
            Rule::Exact,
            &[2024],
            60,
            "entrants over the run (one seed: no interval)",
        );

        let entrants: usize = reports.iter().map(|r| r.entrants).sum();
        let some_entry = p6_1.check(
            format!("some entry occurs: {entrants} entrants"),
            entrants > 0,
        );
        let roster = market.roster_size();
        let roster_holds = p6_1.check(
            format!("the roster {roster} is the 10 founders plus {entrants} entrants"),
            roster == 10 + entrants,
        );

        // Capacity only ever arrives through formation: solvent_count rises in an
        // entry year and never rises on its own.
        let unexplained: Vec<usize> = reports
            .windows(2)
            .filter(|w| w[1].solvent_count > w[0].solvent_count && w[1].entrants == 0)
            .map(|w| w[1].year)
            .collect();
        let rises_hold = p6_1.check(
            format!(
                "solvent capacity rises only in a year an entrant comes online: years without one {unexplained:?}"
            ),
            unexplained.is_empty(),
        );

        // The formation lag: no capacity can trade before capital has committed
        // (year-end of year 0 at the earliest) and been through formation.
        let lag = market
            .capital_supply()
            .expect("the reference market has a capital supply")
            .formation_lag;
        let early_entry: Vec<usize> = reports[..=lag]
            .iter()
            .filter(|r| r.entrants > 0)
            .map(|r| r.year)
            .collect();
        let lag_holds = p6_1.check(
            format!(
                "nothing trades inside the {lag}-year formation lag: entry years inside it {early_entry:?}"
            ),
            early_entry.is_empty(),
        );
        p6_1.value(entrants as f64).record();

        // Re-softening: the late market carries more free capacity and a softer
        // ask than the early one — the entrants competed the hard phase away.
        // Read over the cycle panel, the same market and length on each seed (the
        // reference seed's run is the one above).
        let mean = |slice: &[YearReport], f: fn(&YearReport) -> f64| {
            slice.iter().map(f).sum::<f64>() / slice.len() as f64
        };
        let late_less_early = |reports: &[YearReport], f: fn(&YearReport) -> f64| {
            mean(&reports[40..], f) - mean(&reports[..20], f)
        };
        let panel: Vec<Vec<YearReport>> = CYCLE_SEEDS
            .iter()
            .map(|&seed| {
                if seed == 2024 {
                    reports.clone()
                } else {
                    demonstration_market(seed).run(60)
                }
            })
            .collect();
        let headroom: Vec<f64> = panel
            .iter()
            .map(|rs| late_less_early(rs, |r| r.mean_headroom))
            .collect();
        let avt: Vec<f64> = panel
            .iter()
            .map(|rs| late_less_early(rs, |r| r.mean_avt))
            .collect();
        let mut p6_2 = Reader::new(
            "P6.2",
            TEST,
            Rule::Directional,
            &CYCLE_SEEDS,
            60,
            "mean headroom over the last 20 years less the first 20, per seed",
        )
        .per_seed(&headroom);
        p6_2.direction(
            "headroom, last 20 years less first 20",
            &headroom,
            Sign::Positive,
        );
        p6_2.direction(
            "mean AvT, last 20 years less first 20",
            &avt,
            Sign::Negative,
        );
        p6_2.record();

        // P6.1 is exact: a counterexample is recorded above and fails the test.
        assert!(some_entry, "capital commits and comes online over the run");
        assert!(
            roster_holds,
            "the roster is the founders plus every entrant — nothing ever leaves it"
        );
        assert!(
            rises_hold,
            "years {unexplained:?} gained capacity without an entrant"
        );
        assert!(
            lag_holds,
            "years {early_entry:?} are inside the formation lag"
        );
    }

    #[test]
    fn an_entrant_builds_broker_relationships_from_zero_over_the_years() {
        // P6's relational ramp: an entrant arrives unknown to every broker and
        // is shortlisted only rarely, but each placement it does win lifts its
        // score — so the incumbents' grip on the panels erodes as entrants
        // build relationships. Nothing grants the entrant a book; it earns one.
        //
        // What holds on every run: each broker's score for the entrant is exactly
        // what its own years have earned from zero — every year-end blends the
        // old score toward that year's outcome with the broker's inertia — so
        // after `t` year-ends it is at most `1 − inertia^t`, what winning every
        // year would buy. Whether it then trails the founders is the market's
        // doing, read in the slow lane (P6.3). The fixture has one founder's worth
        // of capital waiting to commit when the run starts, so the first entrant
        // comes online in year `1 + lag` on every run.
        let mut market = demonstration_market(2024);
        let supply = market
            .capital_supply()
            .expect("the reference market has entry");
        market.unformed_capital = supply.entrant_capital;
        let founders = market.roster_size();
        let entrant = SyndicateId(founders);
        let arrival = 1 + supply.formation_lag;
        let inertia: Vec<f64> = market.brokers.iter().map(|b| b.inertia).collect();
        let mut earned = vec![0.0; inertia.len()];

        for year in 0..20 {
            market.step_year();
            if year < arrival {
                assert_eq!(
                    market.roster_size(),
                    founders,
                    "year {year}: no entrant yet"
                );
                continue;
            }
            let outcome = RelationshipOutcome {
                quoted: market.agents[entrant.0].shortlisted > 0,
                won: market.agents[entrant.0].won > 0,
                solvent: market.capitals[entrant.0].is_solvent(),
            };
            let years_in = (year - arrival + 1) as i32;
            for (b, &k) in inertia.iter().enumerate() {
                earned[b] = k * earned[b] + (1.0 - k) * outcome.signal();
                let score = market.relationship(BrokerId(b), entrant);
                assert!(
                    (score - earned[b]).abs() < 1e-12,
                    "year {year}: broker {b} scores the entrant {score}, but its own years from zero earned {}",
                    earned[b]
                );
                assert!(
                    score <= 1.0 - k.powi(years_in) + 1e-12,
                    "year {year}: {years_in} years from zero can earn at most {}, got {score}",
                    1.0 - k.powi(years_in)
                );
            }
        }
    }

    /// Reads P6.3 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_an_entrant_still_trails_the_founders_relationships_years_after_it_comes_online() {
        // The relational ramp over the cycle panel: whether, sixteen years after
        // it comes online, the first entrant's standing with the brokers still
        // trails the founders'. The market decides that, so it is read, not
        // asserted. The fixture puts one founder's worth of capital in the
        // commitment queue at the start, so the first entrant comes online in
        // year 4 on every seed.
        const TEST: &str =
            "slow_an_entrant_still_trails_the_founders_relationships_years_after_it_comes_online";
        const YEARS: usize = 20;
        let standing = |market: &Market, id: SyndicateId| -> f64 {
            (0..market.brokers.len())
                .map(|b| market.relationship(BrokerId(b), id))
                .sum()
        };
        let mut arrived = Vec::new();
        let gaps: Vec<f64> = CYCLE_SEEDS
            .iter()
            .map(|&seed| {
                let mut market = demonstration_market(seed);
                market.unformed_capital = market
                    .capital_supply()
                    .expect("the reference market has entry")
                    .entrant_capital;
                let founders = market.roster_size();
                market.run(YEARS);
                arrived.push(market.roster_size() > founders);
                let founders_mean = (0..founders)
                    .map(|i| standing(&market, SyndicateId(i)))
                    .sum::<f64>()
                    / founders as f64;
                founders_mean - standing(&market, SyndicateId(founders))
            })
            .collect();
        let mut reader = Reader::new(
            "P6.3",
            TEST,
            Rule::Directional,
            &CYCLE_SEEDS,
            YEARS,
            "founders' mean relationship score less the first entrant's, summed over brokers, per seed",
        )
        .per_seed(&gaps);
        let every_seed = reader.check_exact(
            format!(
                "the first entrant comes online on every seed: {} of {}",
                arrived.iter().filter(|&&a| a).count(),
                arrived.len()
            ),
            arrived.iter().all(|&a| a),
        );
        reader.direction(
            "founders' standing less the first entrant's",
            &gaps,
            Sign::Positive,
        );
        reader.record();
        assert!(
            every_seed,
            "capital committed before the run comes online on every seed"
        );
    }

    #[test]
    fn the_reference_market_places_layers_across_many_followers() {
        // Real Lloyd's lines run roughly 5-15% with a larger lead line, so a fully
        // placed layer carries a panel of many subscribers. The granularity is not
        // cosmetic: share redistributes across a panel when a member goes into
        // runoff, and herding (P3) is a clustering phenomenon that needs a
        // population of followers.
        //
        // What holds on every run: no member takes more than the line it offers
        // (a lead `lead_line(ℓ)`, a follower `ℓ`), so a layer placed to portion
        // `p` needs at least `1 + (p − lead_line(ℓmax)) / ℓmax` members, and
        // no panel is longer than the broker's shortlist. Both bounds are linear
        // in the layer, so they hold for the year's means too. At ℓ = 0.10 a
        // fully placed layer needs at least nine members.
        let mut market = demonstration_market(2024);
        let reports = market.run(30);
        let max_line = (0..market.roster_size())
            .map(|i| market.genome(SyndicateId(i)).target_line)
            .fold(0.0_f64, f64::max);
        let shortlist = market.panel_size as f64;
        for r in reports.iter().filter(|r| r.placements > 0) {
            let floor = 1.0 + (r.mean_placed_portion - lead_line(max_line)) / max_line;
            assert!(
                r.mean_panel_size >= floor - 1e-9,
                "year {}: placing {} of a layer at lines of at most {max_line} takes at least {floor} members, got {}",
                r.year,
                r.mean_placed_portion,
                r.mean_panel_size
            );
            assert!(
                r.mean_panel_size <= shortlist,
                "year {}: a panel of {} is longer than the {shortlist}-member shortlist",
                r.year,
                r.mean_panel_size
            );
        }

        // The lead takes the larger line: the domain norm, and the share that
        // carries the reputational signal behind the firm order.
        let central = demonstration_genome().target_line;
        assert!(
            (0.05..=0.15).contains(&central),
            "the central follower line is a Lloyd's-scale line, got {central}"
        );
        assert!(
            lead_line(central) > central,
            "a lead writes more than it would as a follower"
        );
    }

    #[test]
    fn granular_lines_leave_some_layers_only_partly_placed() {
        // Small lines mean a layer fills only if enough followers subscribe, so the
        // unplaced remainder is a standing feature of the market rather than an
        // edge case: the insured restructures or retains the gap.
        //
        // What holds on every run: a bound layer carries at least the lead's line
        // (a panel is founded only by a lead that writes), and at most the lead's
        // line plus one follower line per other shortlisted member. So where the
        // shortlist is too short to fill a layer at Lloyd's-scale lines, every
        // layer it binds is partly placed. The fixture is the reference market
        // with its broker shortlist cut to five and no entry, so every line is
        // the founders' 0.10 and a panel can reach 0.2 + 4 × 0.1 = 0.6 at most.
        let mut market = demonstration_market(2024);
        market.capital_supply = None;
        market.panel_size = 5;
        let lines: Vec<f64> = (0..market.roster_size())
            .map(|i| market.genome(SyndicateId(i)).target_line)
            .collect();
        let min_line = lines.iter().copied().fold(f64::INFINITY, f64::min);
        let max_line = lines.iter().copied().fold(0.0_f64, f64::max);
        let fullest = lead_line(max_line) + (market.panel_size - 1) as f64 * max_line;
        assert!(
            fullest < 1.0,
            "the fixture's shortlist cannot fill a layer: at most {fullest}"
        );
        let reports = market.run(20);
        assert!(
            reports.iter().any(|r| r.placements > 0),
            "the market binds some layer over the run"
        );
        for r in reports.iter().filter(|r| r.placements > 0) {
            assert!(
                r.mean_placed_portion >= lead_line(min_line) - 1e-9,
                "year {}: a bound layer carries at least the lead's line {}, got {}",
                r.year,
                lead_line(min_line),
                r.mean_placed_portion
            );
            assert!(
                r.mean_placed_portion <= fullest + 1e-9,
                "year {}: a five-member shortlist places at most {fullest}, got {}",
                r.year,
                r.mean_placed_portion
            );
        }
    }

    #[test]
    fn the_year_report_makes_panel_composition_observable() {
        // Panel granularity is what share redistribution and herding (P3) are
        // defined on, so the run has to be able to say how many syndicates
        // subscribed to the average bound layer.
        let mut market = demonstration_market(2024);
        let reports = market.run(6);
        assert!(
            YearReport::CSV_HEADER
                .split(',')
                .any(|c| c == "mean_panel_size"),
            "the emission carries a panel-size column"
        );
        let placing: Vec<&YearReport> = reports.iter().filter(|r| r.placements > 0).collect();
        assert!(!placing.is_empty(), "the reference market places layers");
        for r in &placing {
            assert!(
                r.mean_panel_size >= 1.0,
                "a bound layer has at least its lead, got {}",
                r.mean_panel_size
            );
        }
        let overall: f64 =
            placing.iter().map(|r| r.mean_panel_size).sum::<f64>() / placing.len() as f64;
        assert!(
            overall > 1.0,
            "layers are subscribed by followers as well as the lead, got {overall}"
        );
    }

    #[test]
    fn a_year_report_emits_a_csv_row_matching_its_header() {
        let mut market = small_market(3);
        let report = market.step_year();
        let header_cols = YearReport::CSV_HEADER.split(',').count();
        let row_cols = report.csv_row().split(',').count();
        assert_eq!(header_cols, row_cols, "every header column has a value");
        assert!(
            report.csv_row().starts_with("0,"),
            "the row leads with the year"
        );
    }

    #[test]
    fn reports_to_csv_is_the_header_then_exactly_one_data_line_per_report() {
        // The machine-readable emission an agent consumes: the first line is the
        // documented header, then exactly one csv_row per report and nothing else.
        let mut market = small_market(3);
        let reports = market.run(5);
        let csv = reports_to_csv(&reports);

        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), reports.len() + 1, "header + one row per year");
        assert_eq!(lines[0], YearReport::CSV_HEADER, "first line is the header");
        // Every data line round-trips the report's own csv_row, in order.
        for (line, report) in lines[1..].iter().zip(&reports) {
            assert_eq!(
                *line,
                report.csv_row(),
                "data line matches the report's csv_row"
            );
        }
    }

    #[test]
    fn reports_to_json_is_an_array_of_objects_keyed_by_the_documented_columns() {
        let mut market = small_market(3);
        let reports = market.run(4);
        let json = reports_to_json(&reports);

        // A JSON array: one object per report.
        assert!(json.starts_with('['), "JSON is an array");
        assert!(json.ends_with(']'), "JSON is an array");
        assert_eq!(
            json.matches('{').count(),
            reports.len(),
            "one object per year"
        );
        assert_eq!(
            json.matches('}').count(),
            reports.len(),
            "one object per year"
        );

        // The key set is exactly the documented CSV columns, once per object.
        let keys: Vec<&str> = YearReport::CSV_HEADER.split(',').collect();
        for key in &keys {
            let needle = format!("\"{key}\":");
            assert_eq!(
                json.matches(&needle).count(),
                reports.len(),
                "key {key} appears once per object"
            );
        }

        // Values round-trip: each column's value in the first object equals the
        // same column read off the first report's csv_row (same one code path).
        let first_row = reports[0].csv_row();
        let first_cells: Vec<&str> = first_row.split(',').collect();
        for (key, cell) in keys.iter().zip(&first_cells) {
            let pair = format!("\"{key}\":{cell}");
            assert!(json.contains(&pair), "expected {pair} in JSON");
        }
    }

    /// Whether the documented `cycle` header carries `column`.
    fn header_has(column: &str) -> bool {
        YearReport::CSV_HEADER.split(',').any(|c| c == column)
    }

    #[test]
    fn the_emission_carries_the_markets_total_insured_value() {
        // C1 and C3 are read per unit of TIV: the sum insured across every insured
        // in the market's cohort, whether or not it bought cover this year.
        let market = demonstration_market(7);
        let tiv: f64 = market.insureds().map(|i| i.asset.sum_insured).sum();
        let reports = demonstration_market(7).run(3);
        for r in &reports {
            assert!(
                (r.tiv - tiv).abs() < 1e-9 * tiv,
                "year {} carries the cohort's TIV {tiv}, got {}",
                r.year,
                r.tiv
            );
        }
        assert!(header_has("tiv"), "tiv is emitted in the documented header");
    }

    #[test]
    fn the_emission_carries_the_premium_the_insureds_paid_before_expenses() {
        // C3 reads premium over TIV as the insured's effective rate on line, so it
        // needs what the insureds PAID (the firm orders on the bound portions), not
        // the premium the syndicates keep after expenses. In a year with
        // no catastrophe there are no reinstatement premiums, and the two differ by
        // exactly the expense ratio.
        let reports = small_market(3).run(12);
        let benign: Vec<&YearReport> = reports.iter().filter(|r| r.cat_events == 0).collect();
        assert!(!benign.is_empty(), "the run has a benign year to read");
        for r in benign {
            assert!(r.written_premium > 0.0, "year {} wrote premium", r.year);
            assert!(
                (r.premium_net_of_expenses - r.written_premium * (1.0 - 0.15)).abs() < 1e-9,
                "year {}: premium net of expenses {} is written {} less the 15% expense ratio",
                r.year,
                r.premium_net_of_expenses,
                r.written_premium
            );
        }
        assert!(header_has("written_premium"));
    }

    #[test]
    fn the_emission_splits_the_years_insured_loss_into_catastrophe_and_attritional() {
        // C1, C2 and C4 read the loss by peril. A catastrophe loss arises only in a
        // year with an event; with the cat process switched off every loss is
        // attritional; and neither can exceed the aggregate cover bound (each
        // layer carries one reinstatement, so twice its placed limit).
        let reports = small_market(3).run(15);
        assert!(
            reports
                .iter()
                .any(|r| r.cat_events > 0 && r.cat_losses > 0.0),
            "some cat year carries a catastrophe loss"
        );
        assert!(
            reports.iter().any(|r| r.attritional_losses > 0.0),
            "attritional losses arise"
        );
        for r in &reports {
            if r.cat_events == 0 {
                assert_eq!(r.cat_losses, 0.0, "year {} has no event", r.year);
            }
            assert!(r.cat_losses >= 0.0 && r.attritional_losses >= 0.0);
            assert!(
                r.cat_losses + r.attritional_losses <= 2.0 * r.limit_bound + 1e-9,
                "year {}: the insured loss stays within the aggregate cover",
                r.year
            );
        }

        let cat_free = small_market(3).with_cat_frequency_scale(0.0).run(10);
        assert!(cat_free.iter().all(|r| r.cat_losses == 0.0));
        assert!(cat_free.iter().any(|r| r.attritional_losses > 0.0));

        assert!(header_has("cat_losses") && header_has("attritional_losses"));
    }

    #[test]
    fn the_emission_carries_the_central_funds_levy_balance_and_payments() {
        // The levy is CENTRAL_FUND_RATE on the year's gross written premium, the
        // balance carries over and moves by levy less payments (plus any release
        // from a syndicate on the floor), and a market with
        // no failure draws nothing on the fund.
        let reports = small_market(3).run(8);
        let mut balance = 0.0;
        for r in &reports {
            assert!(r.written_premium > 0.0, "year {} wrote premium", r.year);
            assert!(
                (r.central_fund_levy - CENTRAL_FUND_RATE * r.written_premium).abs() < 1e-9,
                "year {}: levy {} is the rate on GWP {}",
                r.year,
                r.central_fund_levy,
                r.written_premium
            );
            balance += r.central_fund_levy - r.central_fund_payments + r.central_fund_releases;
            assert!(
                (r.central_fund_balance - balance).abs() < 1e-9,
                "year {}: the balance carries over",
                r.year
            );
            if r.insolvencies == 0 && r.solvent_count > 0 {
                assert!(r.central_fund_payments >= 0.0 && r.central_fund_unpaid >= 0.0);
            }
        }
        for column in [
            "central_fund_balance",
            "central_fund_levy",
            "central_fund_payments",
            "central_fund_unpaid",
        ] {
            assert!(header_has(column), "{column} is emitted");
        }
    }

    #[test]
    fn the_central_fund_pays_a_failed_syndicates_claims_in_the_running_market() {
        // S10's stressed market puts founders on the floor. Their unpaid shares
        // on in-force layers go to the Central Fund: it pays what it holds, the
        // rest is reported unpaid, and nothing else in the market changes for it.
        let beliefs = CatBeliefPopulation {
            centre: test_genome(0.5).cat_model,
            heterogeneity_spread: 0.02,
            shared_bias: -0.6,
        };
        let mut market = small_market(1)
            .with_capital_scale(0.25)
            .with_cat_beliefs(beliefs);
        let reports = market.run(10);
        assert!(
            reports.iter().any(|r| r.insolvencies > 0),
            "the stressed market drives a syndicate to the floor"
        );
        let drawn: f64 = reports
            .iter()
            .map(|r| r.central_fund_payments + r.central_fund_unpaid)
            .sum();
        assert!(drawn > 0.0, "a failed syndicate leaves claims on the fund");
        assert!(
            reports.iter().any(|r| r.central_fund_payments > 0.0),
            "the fund pays out of what the levy has built"
        );
        for r in &reports {
            assert!(
                r.central_fund_balance >= 0.0,
                "the fund never goes negative"
            );
            if r.central_fund_unpaid > 0.0 {
                assert!(
                    r.central_fund_balance < 1e-9,
                    "year {}: a remainder is unpaid only once the fund is dry",
                    r.year
                );
            }
        }
        assert!((market.central_fund_balance() - reports[9].central_fund_balance).abs() < 1e-12);
    }

    #[test]
    fn a_floored_syndicates_release_goes_to_the_central_fund() {
        // The floor is absorbing, so what a syndicate in runoff would have been
        // credited (investment income, a favourable reserve movement, a
        // recovery or a reinstatement) goes to the Central Fund that stands
        // behind its in-force layers, and the fund's balance moves by levy less
        // payments plus releases.
        let beliefs = CatBeliefPopulation {
            centre: test_genome(0.5).cat_model,
            heterogeneity_spread: 0.02,
            shared_bias: -0.6,
        };
        let reports = small_market(1)
            .with_capital_scale(0.25)
            .with_cat_beliefs(beliefs)
            .run(10);
        assert!(
            reports.iter().any(|r| r.central_fund_releases > 0.0),
            "a syndicate on the floor releases something to the fund"
        );
        let mut balance = 0.0;
        for r in &reports {
            assert!(r.central_fund_releases >= 0.0);
            balance += r.central_fund_levy - r.central_fund_payments + r.central_fund_releases;
            assert!(
                (r.central_fund_balance - balance).abs() < 1e-9,
                "year {}: the balance is levy less payments plus releases",
                r.year
            );
        }
        assert!(
            header_has("central_fund_releases"),
            "the releases are emitted"
        );
    }

    #[test]
    fn the_emission_reads_the_attritional_loss_ratio_on_net_earned_premium() {
        // C4's base is §6's: Lloyd's states its attritional loss ratio on net
        // earned premium, the combined ratio's base: `premium_net_of_expenses` (premium
        // after the 15% expense ratio) with the expenses added back.
        let reports = small_market(3).run(8);
        for r in &reports {
            let nep = r.premium_net_of_expenses + 0.15 * r.written_premium;
            assert!(nep > 0.0, "year {} earned premium", r.year);
            assert!(
                (r.attritional_loss_ratio - r.attritional_losses / nep).abs() < 1e-12,
                "year {}: attritional loss over net earned premium",
                r.year
            );
        }
        assert!(header_has("attritional_loss_ratio"));
    }

    #[test]
    fn the_emission_carries_net_earned_premium_the_base_of_every_ratio() {
        // The major-cat split reads cat_losses over net earned premium, so the
        // emission carries NEP itself: `premium_net_of_expenses` with the
        // expenses (15% of what the insureds paid) added back, the base of every
        // ratio, so each ratio can be checked by hand against the emitted NEP.
        let reports = small_market(3).run(8);
        for r in &reports {
            let expenses = 0.15 * r.written_premium;
            let nep = r.premium_net_of_expenses + expenses;
            assert!(
                (r.net_earned_premium - nep).abs() < 1e-9,
                "year {}: {} against {nep}",
                r.year,
                r.net_earned_premium
            );
            assert!(
                (r.combined_ratio * r.net_earned_premium - (r.incurred_losses + expenses)).abs()
                    < 1e-9,
                "year {}: the combined ratio is on the emitted NEP",
                r.year
            );
            assert!(
                (r.loss_ratio * r.net_earned_premium - r.incurred_losses).abs() < 1e-9,
                "year {}: the loss ratio is on the emitted NEP",
                r.year
            );
            assert!(
                (r.attritional_loss_ratio * r.net_earned_premium - r.attritional_losses).abs()
                    < 1e-9,
                "year {}: the attritional loss ratio is on the emitted NEP",
                r.year
            );
        }
        assert!(header_has("net_earned_premium"));
        assert!(header_has("premium_net_of_expenses"));
        assert!(
            !header_has("gross_premium"),
            "no column called gross_premium holds premium after expenses"
        );
    }

    #[test]
    fn the_emission_carries_the_solvent_syndicates_capital_and_their_one_in_two_hundred_net_loss() {
        // C11 reads the market's solvency ratio: the solvent syndicates' capital
        // over their 1-in-200 net loss, each summed across them. The capital is
        // the roster's at the year end, after distributions; the tail loss is
        // each syndicate's own believed one-year aggregate over its book.
        let mut market = small_market(3);
        let reports = market.run(8);
        let last = reports.last().unwrap();
        let capital: f64 = market
            .capitals
            .iter()
            .filter(|c| c.is_solvent())
            .map(|c| c.capital())
            .sum();
        assert!(capital > 0.0);
        assert!(
            (last.solvent_capital - capital).abs() < 1e-9,
            "{} against the roster's {capital}",
            last.solvent_capital
        );
        for r in &reports {
            assert!(r.solvent_tail_loss.is_finite() && r.solvent_tail_loss >= 0.0);
            if r.placements > 0 && r.solvent_count > 0 {
                assert!(r.solvent_tail_loss > 0.0, "year {} wrote a book", r.year);
            }
        }
        assert!(header_has("solvent_capital"));
        assert!(header_has("solvent_tail_loss"));
    }

    #[test]
    fn a_written_line_carries_its_premium_and_its_attritional_exposure_into_the_requirement() {
        // The running market writes each subscription onto the book with the
        // premium it brought in and the insured asset it covers, so the
        // requirement, the headroom and the emission read premium risk. In a
        // market no catastrophe can reach, believed or true, the books still
        // carry a tail: the large single losses their lines can take.
        let mut market = small_market(3);
        for tm in market.territories.iter_mut() {
            tm.peril.annual_frequency = 0.0;
            // A budget that pays for the first band of the year, which carries
            // one risk's whole attritional 1-in-200 in its loading.
            for insured in tm.insureds.iter_mut() {
                insured.risk_aversion = 3.0;
            }
        }
        for agent in market.agents.iter_mut() {
            agent.genome.cat_model.annual_frequency = 0.0;
        }
        let assets: Vec<Asset> = market
            .territories
            .iter()
            .flat_map(|tm| tm.insureds.iter().map(|i| i.asset))
            .collect();
        let reports = market.run(3);
        for agent in &market.agents {
            assert!(
                (agent.book.net_premium() - agent.premium).abs() <= 1e-9 * agent.premium.max(1.0),
                "the book carries the premium the syndicate was credited"
            );
            for line in &agent.book.lines {
                if let Some(a) = line.attritional {
                    let asset = assets[a.asset];
                    assert_eq!(asset.territory, line.territory, "the line's own asset");
                    assert_eq!(a.sum_insured, asset.sum_insured);
                    assert!((a.share * a.layer.limit - line.net_limit).abs() < 1e-9);
                    assert!(a.scale > 0.0);
                }
            }
            // With no catastrophe the excess band is free to write (nothing can
            // reach it), so it is the primary bands that bring premium in.
            if !agent.book.lines.is_empty() {
                assert!(agent.book.net_premium() > 0.0);
            }
            assert!(
                agent.book.lines.iter().all(|l| l.attritional.is_some()),
                "every band written is a share of one asset's tower"
            );
        }
        assert!(reports.iter().all(|r| r.cat_losses == 0.0));
        assert!(
            reports.iter().all(|r| r.solvent_tail_loss > 0.0),
            "no catastrophe, and still a tail: {:?}",
            reports
                .iter()
                .map(|r| r.solvent_tail_loss)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_emission_carries_the_solvent_syndicates_capital_requirement_on_their_books() {
        // #172 reads how much of its capital a syndicate's book requires: the
        // requirement its writing limit and headroom read, 1.35 ×
        // buffer × the 1-in-200 on its year-end book. The fixture's syndicates
        // share one buffer, so the summed requirement is that multiple of the
        // summed tail loss.
        let mut market = small_market(3);
        let reports = market.run(8);
        let multiple = LLOYDS_UPLIFT * test_genome(0.5).exposure.buffer;
        for r in &reports {
            assert!(
                (r.solvent_requirement - multiple * r.solvent_tail_loss).abs()
                    <= 1e-9 * r.solvent_requirement.max(1.0),
                "year {}: {} against {multiple} × {}",
                r.year,
                r.solvent_requirement,
                r.solvent_tail_loss
            );
        }
        assert!(reports.iter().any(|r| r.solvent_requirement > 0.0));
        assert!(header_has("solvent_requirement"));
    }

    #[test]
    fn the_emission_carries_what_the_solvent_syndicates_opened_with_and_their_opening_books_require()
     {
        // #172 splits capital over requirement into what each syndicate opened
        // with, what its opening book required, and what its actual book
        // requires. Founders and entrants alike count at their own opening
        // book under their own genome; entrants open on the entrant capital.
        let mut market = demonstration_market(11);
        let entrant_capital = market.capital_supply().unwrap().entrant_capital;
        let reports = market.run(8);
        assert!(
            reports.iter().any(|r| r.entrants > 0),
            "the run admits entrants"
        );
        assert!(reports.iter().all(|r| r.insolvencies == 0));
        let roster = reports.last().unwrap().solvent_count;
        let ids = (0..roster).map(SyndicateId);
        let opening_capital: f64 = ids
            .clone()
            .map(|id| market.opening_capital(&market.genome(id)))
            .sum();
        let opening_requirement: f64 = ids
            .clone()
            .map(|id| market.opening_requirement(&market.genome(id)))
            .sum();
        let founders = 10;
        let founders_capital: f64 = (0..founders)
            .map(|i| market.opening_capital(&market.genome(SyndicateId(i))))
            .sum();
        let entrants: usize = reports.iter().map(|r| r.entrants).sum();
        let last = reports.last().unwrap();
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(1.0);
        assert!(
            close(
                last.solvent_opening_capital,
                founders_capital + entrants as f64 * entrant_capital
            ),
            "{} against founders {founders_capital} and {entrants} entrants at {entrant_capital}",
            last.solvent_opening_capital
        );
        assert!(
            !close(last.solvent_opening_capital, opening_capital),
            "entrants open on the entrant capital, not their own rule"
        );
        assert!(
            close(last.solvent_opening_requirement, opening_requirement),
            "{} against {opening_requirement}",
            last.solvent_opening_requirement
        );
        assert!(header_has("solvent_opening_capital"));
        assert!(header_has("solvent_opening_requirement"));
    }

    #[test]
    fn solvent_capital_grows_by_entry_and_the_years_retained_result_while_nobody_fails() {
        // #172 splits capital growth between the capital entrants bring and the
        // result the market keeps: underwriting (premium net of expenses less
        // incurred, which carries development and the booking) less the Central
        // Fund levy, plus investment income, less distributions and releases.
        // With no insolvency and no reinsurance the emission reconciles exactly.
        // Releases are emitted apart from distributions: capital leaving that
        // was never paid out of a result.
        let reports = demonstration_market(11).run(8);
        assert!(reports.iter().all(|r| r.insolvencies == 0));
        assert!(reports.iter().all(|r| r.ceded_premium == 0.0));
        assert!(reports.iter().any(|r| r.entrant_capital > 0.0));
        assert!(reports.iter().any(|r| r.releases > 0.0));
        assert!(reports.iter().any(|r| r.distributions > 0.0));
        let mut before = reports[0].solvent_opening_capital - reports[0].entrant_capital;
        for r in &reports {
            let growth = r.entrant_capital + r.premium_net_of_expenses
                - r.incurred_losses
                - r.central_fund_levy
                + r.investment_income
                - r.distributions
                - r.releases;
            assert!(
                (r.solvent_capital - before - growth).abs() <= 1e-6 * r.solvent_capital,
                "year {}: capital moved {} against flows of {growth}",
                r.year,
                r.solvent_capital - before
            );
            before = r.solvent_capital;
        }
        assert!(header_has("entrant_capital"));
        assert!(header_has("releases"));
    }

    #[test]
    fn the_emitted_combined_ratio_is_the_loss_ratio_plus_the_expense_ratio_over_nep() {
        // §6 defines the combined ratio as loss ratio + expense ratio, both over
        // net earned premium, and NEP as gross written premium less outward
        // reinsurance: the expenses are a cost read against NEP, not a deduction
        // from it. The syndicates keep premium after the 15% expense ratio
        // (`premium_net_of_expenses`), so §6's NEP adds the expenses back.
        let reports = small_market(3).run(12);
        for r in &reports {
            let expenses = 0.15 * r.written_premium;
            let nep = r.premium_net_of_expenses + expenses;
            assert!(nep > 0.0, "year {} earned premium", r.year);
            assert!(
                (r.loss_ratio - r.incurred_losses / nep).abs() < 1e-12,
                "year {}: the loss ratio is incurred loss over NEP",
                r.year
            );
            assert!(
                (r.combined_ratio - (r.loss_ratio + expenses / nep)).abs() < 1e-12,
                "year {}: the combined ratio is the loss ratio plus the expense ratio",
                r.year
            );
        }
        // With no reinstatement premium and no reinsurance, NEP is what the
        // insureds paid, and the expense ratio reads exactly the model's 15%.
        let benign: Vec<&YearReport> = reports.iter().filter(|r| r.cat_events == 0).collect();
        assert!(!benign.is_empty(), "the run has a benign year to read");
        for r in benign {
            assert!(
                (r.combined_ratio - r.loss_ratio - 0.15).abs() < 1e-9,
                "year {}: a benign year's expense ratio is 15%",
                r.year
            );
        }
        assert!(header_has("combined_ratio") && header_has("loss_ratio"));
    }

    #[test]
    fn renewal_retention_is_the_share_of_last_years_lines_the_same_syndicate_writes_again() {
        // C8 and P5 read renewal retention: of the lines written last year (a
        // syndicate's share of an insured's band), the share the same syndicate
        // writes again this year on the same band. The first year has nothing
        // expiring and reads zero.
        let reports = small_market(3).run(15);
        assert_eq!(
            reports[0].renewal_retention, 0.0,
            "nothing expires in year 0"
        );
        for r in &reports[1..] {
            assert!(
                (0.0..=1.0).contains(&r.renewal_retention),
                "year {}: retention {} is a share",
                r.year,
                r.renewal_retention
            );
        }
        assert!(
            reports[1..].iter().any(|r| r.renewal_retention > 0.0),
            "some lines renew with the syndicate that wrote them"
        );
        assert!(
            reports[1..].iter().any(|r| r.renewal_retention < 1.0),
            "and some are lost: a band shed or a syndicate replaced"
        );

        // With one syndicate and a pool that buys everything it is shown, every
        // line renews with the only syndicate there is.
        let territory = |t: u32| TerritoryMarket {
            territory: Territory(t),
            peril: CatastrophePeril {
                annual_frequency: 0.4,
                min_damage_fraction: 0.05,
                tail_alpha: 1.5,
            },
            insureds: (0..6)
                .map(|_| MarketInsured {
                    asset: Asset::new(100.0, Territory(t)),
                    risk_aversion: 20.0,
                    broker: BrokerId(0),
                    loss_record: LossRecord::UNRATED,
                })
                .collect(),
        };
        let mut sole = Market::new(
            vec![SyndicateAgent::new(1_000_000.0, test_genome(0.5))],
            vec![Broker::new(vec![1.0], 0.85)],
            vec![territory(0), territory(1)],
            AttritionalPeril {
                occurrence_probability: 0.2,
                mean_damage_fraction: 0.05,
            },
            0.15,
            1,
            Rng::seeded(5),
        );
        let sole_reports = sole.run(6);
        assert!(sole_reports[0].placements > 0, "the sole syndicate writes");
        for r in &sole_reports[1..] {
            assert_eq!(
                r.renewal_retention, 1.0,
                "year {} renews everything",
                r.year
            );
        }

        assert!(header_has("renewal_retention"));
    }

    #[test]
    fn band_renewal_is_the_share_of_last_years_lines_whose_band_is_bound_again_by_anyone() {
        // Renewal retention splits into demand churn (was the band bound
        // again at all?) and panel churn (by the same syndicate?). Band renewal
        // is the first part, counted per line so that renewal retention over
        // band renewal is exactly the retention on renewed bands.
        let reports = small_market(3).run(15);
        assert_eq!(reports[0].band_renewal, 0.0, "nothing expires in year 0");
        for r in &reports[1..] {
            assert!(
                (0.0..=1.0).contains(&r.band_renewal),
                "year {}: band renewal {} is a share",
                r.year,
                r.band_renewal
            );
            assert!(
                r.renewal_retention <= r.band_renewal,
                "year {}: a line kept by its syndicate sits on a renewed band ({} > {})",
                r.year,
                r.renewal_retention,
                r.band_renewal
            );
        }
        assert!(
            reports[1..]
                .iter()
                .any(|r| r.band_renewal > r.renewal_retention),
            "some renewed bands change panel"
        );

        // One syndicate, a pool that buys everything: every band renews.
        let territory = |t: u32| TerritoryMarket {
            territory: Territory(t),
            peril: CatastrophePeril {
                annual_frequency: 0.4,
                min_damage_fraction: 0.05,
                tail_alpha: 1.5,
            },
            insureds: (0..6)
                .map(|_| MarketInsured {
                    asset: Asset::new(100.0, Territory(t)),
                    risk_aversion: 20.0,
                    broker: BrokerId(0),
                    loss_record: LossRecord::UNRATED,
                })
                .collect(),
        };
        let mut sole = Market::new(
            vec![SyndicateAgent::new(1_000_000.0, test_genome(0.5))],
            vec![Broker::new(vec![1.0], 0.85)],
            vec![territory(0), territory(1)],
            AttritionalPeril {
                occurrence_probability: 0.2,
                mean_damage_fraction: 0.05,
            },
            0.15,
            1,
            Rng::seeded(5),
        );
        for r in &sole.run(6)[1..] {
            assert_eq!(r.band_renewal, 1.0, "year {} renews every band", r.year);
        }

        assert!(header_has("band_renewal"));
    }

    #[test]
    fn a_yield_process_reverts_toward_its_long_run_mean() {
        // The market yield is EXOGENOUS and mean-reverting — a macro input the
        // market responds to, never a phenomenon the market generates. With the
        // shock silenced, the AR(1) recursion is pure reversion: each step closes
        // `1 - persistence` of the gap to the long-run mean, and the level walks
        // monotonically toward it without ever overshooting.
        let process = YieldProcess {
            mean: 0.05,
            persistence: 0.8,
            volatility: 0.0,
            initial: 0.01,
            seed: 7,
        };
        let mut rng = Rng::seeded(1);

        let mut rate = process.initial;
        let mut previous_gap = process.mean - rate;
        for _ in 0..25 {
            rate = next_yield(rate, &process, &mut rng);
            let gap = process.mean - rate;
            assert!(
                gap > -1e-12,
                "the level never overshoots the mean it reverts to: {rate}"
            );
            assert!(
                gap < previous_gap,
                "each step closes part of the gap: {gap} !< {previous_gap}"
            );
            assert!(
                (gap - process.persistence * previous_gap).abs() < 1e-12,
                "the gap decays by exactly `persistence`"
            );
            previous_gap = gap;
        }
        assert!(
            (rate - process.mean).abs() < 1e-3,
            "the level settles at the long-run mean: {rate}"
        );
    }

    #[test]
    fn a_volatile_yield_path_is_stationary_around_its_mean_and_reproducible_from_its_seed() {
        // With the shock live the path is a stationary AR(1) — it wanders on
        // both sides of the long-run mean, its sample mean sits near it, and its
        // dispersion matches the stationary standard deviation
        // `volatility / sqrt(1 - persistence^2)`. Being seeded, the whole macro
        // environment is reproducible: the same scenario input gives the same path.
        let process = YieldProcess {
            mean: 0.04,
            persistence: 0.7,
            volatility: 0.015,
            initial: 0.04,
            seed: 11,
        };
        let path = |seed: u64| {
            let mut rng = Rng::seeded(seed);
            let mut rate = process.initial;
            (0..4_000)
                .map(|_| {
                    rate = next_yield(rate, &process, &mut rng);
                    rate
                })
                .collect::<Vec<f64>>()
        };

        let p = path(process.seed);
        assert_eq!(
            p,
            path(process.seed),
            "the same seed reproduces the same macro path"
        );
        assert!(
            p.iter().any(|&r| r > process.mean) && p.iter().any(|&r| r < process.mean),
            "the path wanders both sides of its mean"
        );

        let sample_mean = p.iter().sum::<f64>() / p.len() as f64;
        assert!(
            (sample_mean - process.mean).abs() < 0.002,
            "sample mean sits at the long-run mean: {sample_mean}"
        );

        let stationary_sd =
            process.volatility / (1.0 - process.persistence * process.persistence).sqrt();
        let sample_sd =
            (p.iter().map(|r| (r - sample_mean).powi(2)).sum::<f64>() / p.len() as f64).sqrt();
        assert!(
            (sample_sd / stationary_sd - 1.0).abs() < 0.1,
            "dispersion matches the stationary sd: {sample_sd} vs {stationary_sd}"
        );
    }

    /// Total capital across the whole roster — the base the market's own realised
    /// return on capital is measured over.
    fn roster_capital(market: &Market) -> f64 {
        (0..market.roster_size())
            .map(|i| market.capital(SyndicateId(i)))
            .sum()
    }

    #[test]
    fn capital_and_float_earn_an_investment_return_at_the_exogenous_yield() {
        // Tracer: wire an exogenous yield onto the market and capital earns on
        // it. Two runs of the SAME market off the SAME seed differ in nothing but
        // the macro environment — the yield path has its own stream, so every
        // underwriting draw is identical — and the invested market ends richer.
        // The year's rate and the income it credited are reported diagnostics.
        let flat = YieldProcess {
            mean: 0.06,
            persistence: 0.0,
            volatility: 0.0,
            initial: 0.06,
            seed: 3,
        };

        let mut uninvested = small_market(7);
        let dry = uninvested.run(3);
        let mut invested = small_market(7).with_yield_process(flat);
        let wet = invested.run(3);

        for (year, r) in wet.iter().enumerate() {
            assert!(
                (r.yield_rate - flat.mean).abs() < 1e-12,
                "year {year} earns at the exogenous yield: {}",
                r.yield_rate
            );
            assert!(
                r.investment_income > 0.0,
                "year {year} credits investment income: {}",
                r.investment_income
            );
        }
        for r in &dry {
            assert_eq!(
                r.yield_rate, 0.0,
                "a market with no yield process wired earns nothing"
            );
            assert_eq!(r.investment_income, 0.0, "and credits no investment income");
        }

        assert!(
            roster_capital(&invested) > roster_capital(&uninvested),
            "investment income credits capital: {} !> {}",
            roster_capital(&invested),
            roster_capital(&uninvested)
        );
    }

    #[test]
    fn distributions_release_profit_on_the_total_return_not_underwriting_alone() {
        // The profitability capital providers are paid out of is underwriting
        // PLUS investment return. Over a single year the two runs' underwriting is
        // bit-identical (the yield path has its own stream), so the ONLY difference
        // is the income credited. Were distributions blind to it, every penny of
        // income would be retained and the capital gap would equal the income
        // exactly; because they read the total return, part of it is released.
        // The release is gated by RITC (P13), so the run is carried to the close of
        // the first underwriting year account before the capital gap is read.
        let flat = YieldProcess {
            mean: 0.08,
            persistence: 0.0,
            volatility: 0.0,
            initial: 0.08,
            seed: 3,
        };

        let mut uninvested = small_market(7);
        uninvested.run(OPEN_PERIOD_YEARS);
        let mut invested = small_market(7).with_yield_process(flat);
        let reports = invested.run(OPEN_PERIOD_YEARS);
        let income: f64 = reports.iter().map(|r| r.investment_income).sum();

        let retained = roster_capital(&invested) - roster_capital(&uninvested);
        assert!(income > 0.0, "the run credited investment income");
        assert!(
            retained > 0.0,
            "some of the income is retained as capital: {retained}"
        );
        assert!(
            retained < income - 1e-9,
            "and some is distributed out on the total return once the year closes: retained {retained} !< income {income}"
        );
    }

    #[test]
    fn a_high_yield_regime_alone_draws_no_capital_into_the_market() {
        // Investment income meets entry (P6): the return fresh capital reads off
        // the supply curve is the market's total return IN EXCESS of the year's
        // yield, because capital earns the yield whether or not it underwrites.
        // With the hurdle's spread set above what this market's underwriting ever
        // earns, no capital commits in a zero-yield world, and none commits under
        // a high-yield regime either: the yield the capital would earn anyway is
        // not a reason to underwrite (#172 found it inflating the roster twentyfold).
        let supply = || CapitalSupply {
            hurdle_spread: 0.05,
            marginal_return_slope: 0.00001,
            formation_lag: 1,
            entrant_capital: 400.0,
            population: GenomePopulation::new(test_genome(0.5), 0.25),
            inheritance: None,
        };
        let high_yield = YieldProcess {
            mean: 0.08,
            persistence: 0.0,
            volatility: 0.0,
            initial: 0.08,
            seed: 3,
        };

        let dry = small_market(7).with_capital_supply(supply()).run(8);
        let wet = small_market(7)
            .with_capital_supply(supply())
            .with_yield_process(high_yield)
            .run(8);

        assert!(
            dry.iter().all(|r| r.entrants == 0),
            "underwriting alone never clears the hurdle, so no capital commits"
        );
        assert!(
            wet.iter().any(|r| r.investment_income > 0.0),
            "the high-yield regime credits investment income"
        );
        assert!(
            wet.iter().all(|r| r.entrants == 0),
            "the yield on capital does not lift the return over the hurdle, so no capital commits"
        );
    }

    #[test]
    fn entry_counts_the_income_on_the_premium_float_but_not_the_yield_on_capital() {
        // Capital earns the yield whether or not it underwrites, so the yield on
        // the capital itself drops out of the return entry reads. The premium
        // float is money capital only holds by underwriting, so its income stays.
        let capital = 1_000.0;
        for rate in [0.0, 0.03, 0.08] {
            let idle = investment_income(rate, capital, 0.0);
            assert!(
                excess_return(0.0, idle, capital, rate).abs() < 1e-12,
                "a market that only earns the yield at {rate} earns nothing in excess of it"
            );
        }
        let underwriting = 50.0;
        let dry = excess_return(underwriting, 0.0, capital, 0.0);
        let rate = 0.08;
        let income = investment_income(rate, capital, underwriting);
        let wet = excess_return(underwriting, income, capital, rate);
        assert!((dry - underwriting / capital).abs() < 1e-12);
        assert!(
            (wet - dry - rate * FLOAT_EARNING_FRACTION * underwriting / capital).abs() < 1e-12,
            "the float's income is what the yield adds: {wet} against {dry}"
        );
    }

    #[test]
    fn at_a_fixed_yield_a_better_underwriting_result_commits_more_capital_along_the_curve() {
        // The hurdle is a spread above the yield: at any one yield, what the
        // underwriting adds over it is read off the same rising supply curve, so
        // a better result commits more, by exactly the curve's slope.
        let supply = CapitalSupply {
            hurdle_spread: 0.05,
            marginal_return_slope: 0.0002,
            formation_lag: 1,
            entrant_capital: 400.0,
            population: GenomePopulation::new(test_genome(0.5), 0.25),
            inheritance: None,
        };
        let capital = 1_000.0;
        let rate = 0.04;
        let committed = |underwriting: f64| {
            let income = investment_income(rate, capital, underwriting);
            committed_capital(excess_return(underwriting, income, capital, rate), &supply)
        };
        assert_eq!(committed(40.0), 0.0, "below the spread nothing commits");
        let (good, better) = (committed(80.0), committed(120.0));
        assert!(good > 0.0 && better > good, "{better} !> {good} > 0");
        let excess = |u: f64| excess_return(u, investment_income(rate, capital, u), capital, rate);
        assert!(
            ((better - good) * supply.marginal_return_slope - (excess(120.0) - excess(80.0))).abs()
                < 1e-12,
            "the extra commitment is the extra excess return over the slope"
        );
    }

    /// Reads P1.3 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_a_high_yield_regime_leaves_syndicates_softer_than_a_zero_yield_one() {
        // The yield channel, at the agent's own local state: investment income credits
        // capital, capital is what capacity headroom is measured against, and AvT
        // is re-set off post-distribution headroom. So a richer macro environment
        // reaches the ask the ONLY legitimate way — through each syndicate's own
        // balance sheet — with no coordinator and no cycle-phase variable. Held
        // against an identical zero-yield run, the high-yield market carries more
        // headroom and asks less over the floor.
        //
        // Read across a spread of seeds: one market's fifteen years is a small
        // sample against the cat noise, and the claim is about the channel, not
        // about any one history.
        let high_yield = YieldProcess {
            mean: 0.09,
            persistence: 0.0,
            volatility: 0.0,
            initial: 0.09,
            seed: 3,
        };
        let mean = |rs: &[YearReport], f: fn(&YearReport) -> f64| {
            rs.iter().map(f).sum::<f64>() / rs.len() as f64
        };
        // Each seed is one controlled pair: the same small market with and
        // without the yield, so each seed gives one signed difference.
        let mut headroom = Vec::new();
        let mut avt = Vec::new();
        for &seed in &CYCLE_SEEDS {
            let dry = small_market(seed).run(15);
            let wet = small_market(seed).with_yield_process(high_yield).run(15);
            headroom.push(mean(&wet, |r| r.mean_headroom) - mean(&dry, |r| r.mean_headroom));
            avt.push(mean(&wet, |r| r.mean_avt) - mean(&dry, |r| r.mean_avt));
        }

        let mut reader = Reader::new(
            "P1.3",
            "slow_a_high_yield_regime_leaves_syndicates_softer_than_a_zero_yield_one",
            Rule::Directional,
            &CYCLE_SEEDS,
            15,
            "mean headroom, high yield less zero yield, per seed",
        )
        .per_seed(&headroom);
        reader.direction("headroom, high yield less zero", &headroom, Sign::Positive);
        reader.direction("mean AvT, high yield less zero", &avt, Sign::Negative);
        reader.record();
    }

    /// The cycle's shape read off a run's rate index: its **amplitude** (dispersion
    /// about the run's own mean) and its **period** (twice the mean gap between
    /// crossings of that mean). Both are measured *after the fact* from an emitted
    /// diagnostic — nothing in the model knows either number.
    fn cycle_shape(reports: &[YearReport]) -> (f64, f64) {
        let rate: Vec<f64> = reports.iter().map(|r| r.rate_index).collect();
        let mean = rate.iter().sum::<f64>() / rate.len() as f64;
        // Amplitude is the swing AROUND the market's slow level, not the level's own
        // drift: a market that softens steadily over fifty years has a wide spread
        // about its run mean without swinging at all, and how soft it runs is the
        // separate claim above. So the local level — a centred eleven-year mean — is
        // taken out first, and the amplitude is the RMS of what is left.
        let window = 11usize;
        let local = |i: usize| {
            let lo = i.saturating_sub(window / 2);
            let hi = (i + window / 2 + 1).min(rate.len());
            rate[lo..hi].iter().sum::<f64>() / (hi - lo) as f64
        };
        let residual: Vec<f64> = rate.iter().enumerate().map(|(i, r)| r - local(i)).collect();
        let amplitude =
            (residual.iter().map(|d| d * d).sum::<f64>() / residual.len() as f64).sqrt();
        let crossings = reports
            .windows(2)
            .filter(|w| (w[0].rate_index - mean) * (w[1].rate_index - mean) < 0.0)
            .count();
        let period = if crossings == 0 {
            f64::INFINITY
        } else {
            2.0 * reports.len() as f64 / crossings as f64
        };
        (amplitude, period)
    }

    /// Reads P1.4 (`docs/system-design/end-state.md`), an exploration: no source
    /// shows the yield regime setting the cycle's period or swing at Lloyd's, so
    /// it reads shown or not shown, never support for a Lloyd's phenomenon.
    #[test]
    fn slow_a_high_yield_regime_lengthens_and_damps_the_cycle_against_a_low_yield_one() {
        // The yield regime's effect on the cycle, CONTROLLED: the reference market,
        // the same seeds, every parameter identical — the ONLY difference is the
        // long-run mean of the exogenous yield. Because the yield path runs off its
        // own generator, the low- and high-yield worlds share their underwriting
        // draws exactly, so the comparison is genuinely other-things-equal.
        //
        // What we observe: the high-yield market runs SOFTER (investment income
        // carries part of the cost of capital, so less has to come out of
        // underwriting), its cycle is LONGER (each hard phase is relieved sooner
        // and rebuilt capital re-softens over more years), and its rate index
        // swings LESS. The cycle is still fully emergent — no phase variable
        // anywhere; the yield only ever credits an agent's own capital.
        let regime = |mean: f64| YieldProcess {
            mean,
            initial: mean,
            ..BASELINE_YIELD
        };
        let run = |mean: f64, seed: u64| {
            demonstration_market(seed)
                .with_yield_process(regime(mean))
                .run(50)
        };
        // (amplitude, period, mean AvT) of one run.
        let shape = |mean: f64, seed: u64| {
            let reports = run(mean, seed);
            let (amplitude, period) = cycle_shape(&reports);
            let avt = reports.iter().map(|r| r.mean_avt).sum::<f64>() / reports.len() as f64;
            (amplitude, period, avt)
        };

        // Each seed is one controlled pair, so each gives one signed difference
        // per quantity, 3% less 0%. A run that never crosses its mean has an
        // infinite period, and its difference reads nothing.
        let mut amplitude = Vec::new();
        let mut period = Vec::new();
        let mut avt = Vec::new();
        for &seed in &CYCLE_SEEDS {
            let low = shape(0.0, seed);
            let high = shape(0.03, seed);
            amplitude.push(high.0 - low.0);
            period.push(high.1 - low.1);
            avt.push(high.2 - low.2);
        }

        let mut reader = Reader::new(
            "P1.4",
            "slow_a_high_yield_regime_lengthens_and_damps_the_cycle_against_a_low_yield_one",
            Rule::Directional,
            &CYCLE_SEEDS,
            50,
            "mean AvT, 3% yield less 0%, per seed (period and amplitude are in the lines)",
        )
        .per_seed(&avt)
        .exploration();
        reader.direction("mean AvT, 3% less 0%", &avt, Sign::Negative);
        reader.direction("period, 3% less 0%", &period, Sign::Positive);
        reader.direction("amplitude, 3% less 0%", &amplitude, Sign::Negative);
        reader.record();
    }

    #[test]
    fn opening_capital_earns_the_full_year_and_premium_float_only_the_part_it_is_held() {
        // What actually earns. Capital is on the balance sheet from day one and
        // earns the whole year; the year's net underwriting flow is written and run
        // off across the year, so it earns the float fraction of it. A loss year
        // deep enough to consume the float earns nothing rather than paying a
        // negative return on a negative balance.
        let rate = 0.05;
        assert!(
            (investment_income(rate, 1_000.0, 0.0) - 50.0).abs() < 1e-12,
            "opening capital earns the full year"
        );
        assert!(
            (investment_income(rate, 1_000.0, 200.0)
                - rate * (1_000.0 + FLOAT_EARNING_FRACTION * 200.0))
                .abs()
                < 1e-12,
            "the year's float earns the part-year it was held"
        );
        assert!(
            investment_income(rate, 1_000.0, 200.0) < investment_income(rate, 1_200.0, 0.0),
            "float written mid-year earns less than the same money held from the start"
        );
        assert_eq!(
            investment_income(rate, 100.0, -5_000.0),
            0.0,
            "a wiped-out balance earns nothing, never a negative base"
        );
        assert!(
            investment_income(-0.01, 1_000.0, 0.0) < 0.0,
            "a negative macro rate charges for holding capital"
        );
        assert_eq!(
            investment_income(0.0, 1_000.0, 200.0),
            0.0,
            "a zero-yield environment credits nothing"
        );
    }

    #[test]
    fn a_claim_splits_into_a_near_term_settled_part_and_an_ibnr_reserve() {
        let claim = 1_000.0;
        let outstanding = ibnr_outstanding(claim);
        let settled = claim - outstanding;
        assert!(
            settled > 0.0 && outstanding > 0.0,
            "both halves of the split are real"
        );
        assert!(
            (settled + outstanding - claim).abs() < 1e-9,
            "the split is exhaustive: settled + IBNR outstanding is the whole claim"
        );
        // An unbiased reserver books exactly the true outstanding.
        assert!(
            (booked_reserve(outstanding, 0.0) - outstanding).abs() < 1e-9,
            "an unbiased estimate of ultimate equals the true outstanding"
        );
    }

    #[test]
    fn reserving_bias_makes_the_booked_reserve_optimistic_or_conservative() {
        let truth = 500.0;
        let optimistic = booked_reserve(truth, -0.2);
        let conservative = booked_reserve(truth, 0.2);
        assert!(
            optimistic < truth,
            "an optimistic reserver under-books its liability"
        );
        assert!(
            conservative > truth,
            "a conservative reserver over-books it"
        );
        assert_eq!(
            booked_reserve(truth, -5.0),
            0.0,
            "however optimistic, a reserve is never a negative liability"
        );
    }

    #[test]
    fn the_three_year_account_develops_toward_the_true_ultimate_and_ritc_closes_it() {
        // An optimistic reserver opens the year under-booked: its estimate sits
        // below the true outstanding, so the development still owed is adverse.
        let truth = 1_000.0;
        let mut account = UnderwritingYearAccount::open(7, truth, -0.3);
        assert_eq!(account.underwriting_year, 7);
        assert!(
            account.booked_reserve() < truth,
            "opened optimistically under-booked"
        );
        assert!(!account.is_closed(), "the year opens open");

        let mut movements = Vec::new();
        while !account.is_closed() {
            movements.push(account.develop());
        }

        assert_eq!(
            movements.len(),
            OPEN_PERIOD_YEARS - 1,
            "development runs over the open period"
        );
        assert!(
            movements.iter().all(|m| *m > 0.0),
            "under-reserving develops adversely: every movement strengthens, {movements:?}"
        );
        assert!(
            movements[0] < movements.iter().sum::<f64>(),
            "the shock is lagged across development years, not all at age 1"
        );
        assert!(
            (account.booked_reserve() - truth).abs() < 1e-9,
            "RITC crystallises the estimate onto the true ultimate"
        );
        assert!(
            (movements.iter().sum::<f64>() - (truth - booked_reserve(truth, -0.3))).abs() < 1e-9,
            "cumulative development is exactly the initial estimation error"
        );
    }

    #[test]
    fn reserving_bias_is_a_selectable_genome_trait_drawn_across_the_population() {
        let centre = demonstration_genome();
        let population = GenomePopulation::new(centre, 0.2);
        let mut rng = Rng::seeded(11);
        let biases: Vec<f64> = (0..40)
            .map(|_| population.sample(&mut rng).reserving_bias)
            .collect();
        let min = biases.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = biases.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            max > min,
            "the population carries a spread of reserving bias for selection to act on"
        );
        assert!(
            biases.iter().any(|b| *b < centre.reserving_bias)
                && biases.iter().any(|b| *b > centre.reserving_bias),
            "the spread straddles the population's central bias: optimists and conservatives both"
        );
        assert!(
            biases
                .iter()
                .all(|b| (b - centre.reserving_bias).abs() <= 0.2 + 1e-9),
            "bias jitters additively within the population spread, {min} to {max}"
        );
    }

    #[test]
    fn ibnr_reserving_defers_loss_impact_without_changing_the_true_total() {
        // Other things equal — same seed, same population — only the reserving
        // bias differs.
        let mut optimistic = demonstration_market(4).with_reserving_bias(-0.35);
        let mut unbiased = demonstration_market(4).with_reserving_bias(0.0);
        let opt = optimistic.run(10);
        let base = unbiased.run(10);

        // Every founder books the truth, so nothing develops while the market is
        // the founders. (Entrants are a separate matter: inheritance mutates the
        // bias additively off its parent's, so the first entrant's own years do
        // develop a little. That is P12 working, not a reserving artefact — the
        // claim here is about the reserver, so it is read before entry.)
        let first_entrant = base
            .iter()
            .position(|r| r.entrants > 0)
            .unwrap_or(base.len());
        assert!(
            base[..first_entrant]
                .iter()
                .all(|r| r.reserve_development.abs() < 1e-9),
            "an unbiased reserver's estimate is already the truth: nothing develops"
        );
        let stray: f64 = base.iter().map(|r| r.reserve_development.abs()).sum();
        let biased: f64 = opt.iter().map(|r| r.reserve_development.abs()).sum();
        assert!(
            stray < 0.01 * biased,
            "and what an entrant's mutated bias develops is noise beside the optimist's: {stray} vs {biased}"
        );
        assert!(
            opt.iter().map(|r| r.reserve_development).sum::<f64>() > 0.0,
            "under-reserving comes back as adverse development"
        );
        assert!(
            opt.iter().any(|r| r.outstanding_reserves > 0.0),
            "the market carries booked IBNR on its open underwriting years"
        );
        // The first year is identical in everything but the reserving: same seed,
        // same placements, same true claims — so the deferral shows cleanly.
        assert!(
            opt[0].incurred_losses < base[0].incurred_losses,
            "the occurrence year books less: {} !< {}",
            opt[0].incurred_losses,
            base[0].incurred_losses
        );
        assert!(
            opt[0].combined_ratio < base[0].combined_ratio,
            "and the optimist's headline combined ratio flatters it in year one"
        );
    }

    #[test]
    fn ritc_close_gates_the_underwriting_years_final_distribution() {
        // An open year's profit cannot be released: nothing is distributed until
        // the first underwriting year account reaches RITC at the end of its open
        // period, however profitable the intervening years were.
        let reports = demonstration_market(2).run(6);
        for report in &reports[..OPEN_PERIOD_YEARS - 1] {
            assert_eq!(
                report.distributions, 0.0,
                "year {} is still inside every open account's period, nothing may be released",
                report.year
            );
        }
        assert!(
            reports[OPEN_PERIOD_YEARS - 1].distributions > 0.0,
            "the first account closes and releases its crystallised profit"
        );
        assert!(
            reports
                .iter()
                .skip(OPEN_PERIOD_YEARS - 1)
                .any(|r| r.distributions > 0.0),
            "closed years keep releasing thereafter"
        );
    }

    #[test]
    fn adverse_development_hardens_a_cat_free_year_with_no_fresh_catastrophe() {
        // P13: the second shock. A catastrophe lands in year 0 and the syndicate
        // under-reserves the IBNR half of it. The next two years see NO fresh
        // catastrophe at all — yet the estimate's true-up debits capital again,
        // collapsing headroom further and lifting the AvT target the syndicate
        // will ask next renewal. The hard market extends with no new event.
        let bias = -0.4;
        let policy = ExposurePolicy {
            return_period: 200.0,
            buffer: 1.0 / (LLOYDS_UPLIFT * 0.45),
            line_fraction: 0.5,
            tail_trials: 200,
        };
        let model = CatModel {
            annual_frequency: 0.4,
            min_damage_fraction: 0.07,
            tail_alpha: 1.35,
        };
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 300.0)],
        };
        let mut rng = Rng::seeded(31);
        let headroom =
            |s: &Syndicate, rng: &mut Rng| policy.capacity_headroom(s, &book, &model, rng);

        // Year 0: the catastrophe claim is paid, then split — the near-term part
        // stays paid and the rest is re-booked as this syndicate's biased IBNR.
        let claim = 600.0;
        let mut optimist = Syndicate::with_capital(1_400.0);
        let mut honest = Syndicate::with_capital(1_400.0);
        optimist.settle(claim);
        honest.settle(claim);
        let true_outstanding = ibnr_outstanding(claim);
        let mut opt_account = UnderwritingYearAccount::open(0, true_outstanding, bias);
        let mut honest_account = UnderwritingYearAccount::open(0, true_outstanding, 0.0);
        // Under-booking hands capital back now: an optimist leaves the cat year
        // stronger than the truth warrants.
        optimist.credit(true_outstanding - opt_account.booked_reserve());
        assert!(
            optimist.capital() > honest.capital(),
            "optimism flatters the cat year's balance sheet"
        );

        let after_cat = headroom(&optimist, &mut rng);
        let ask_after_cat = headroom_target(after_cat);
        let capital_after_cat = optimist.capital();

        // Years 1 and 2: no catastrophe, no attritional loss, no premium — nothing
        // happens except the reserve developing toward the truth.
        let mut charges = Vec::new();
        while !opt_account.is_closed() {
            let movement = opt_account.develop();
            honest_account.develop();
            assert!(
                movement > 0.0,
                "the true-up on an under-reserved year is adverse"
            );
            optimist.settle(movement);
            charges.push(movement);
        }
        assert_eq!(
            charges.len(),
            OPEN_PERIOD_YEARS - 1,
            "the shock arrives over the open period, not at once"
        );

        let after_development = headroom(&optimist, &mut rng);
        assert!(
            optimist.capital() < capital_after_cat,
            "a cat-free year still debits capital: {} !< {capital_after_cat}",
            optimist.capital()
        );
        assert!(
            after_development < after_cat,
            "headroom tightens again with no fresh catastrophe: {after_development} !< {after_cat}"
        );
        assert!(
            headroom_target(after_development) > ask_after_cat,
            "and the AvT target the syndicate will ask rises: {} !> {ask_after_cat}",
            headroom_target(after_development)
        );
        // RITC crystallises: the deferral changed the timing, never the total.
        assert!(
            (optimist.capital() - honest.capital()).abs() < 1e-9,
            "over the account's life the optimist pays exactly the true ultimate"
        );
    }

    #[test]
    fn the_market_carries_adverse_development_into_years_with_no_catastrophe() {
        // The same lagged shock as it shows up in the running market: years with no
        // catastrophe at all whose entire incurred loss is prior-year development.
        // Long enough that a catastrophe-free year is all but certain (about one
        // year in six is one, at the reference market's frequency).
        let reports = demonstration_market(1).with_reserving_bias(-0.4).run(25);
        let quiet: Vec<&YearReport> = reports
            .iter()
            .filter(|r| r.cat_events == 0 && r.year > 0)
            .collect();
        assert!(!quiet.is_empty(), "the run contains catastrophe-free years");
        assert!(
            quiet.iter().all(|r| r.reserve_development > 0.0),
            "every quiet year still carries an adverse charge from prior underwriting years"
        );
    }

    /// Reads P13 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_optimistic_reserving_masks_the_bad_year_then_steps_the_combined_ratio_up() {
        // Reserve development, other things equal: same seeds, same population, same everything —
        // only the reserving bias moves. Around each run's worst catastrophe year:
        //   * the optimist's headline combined ratio is FLATTERED in the loss year
        //     (apparent profit released by under-booking the IBNR), and
        //   * it STEPS UP in the following year, when the true-up lands with no
        //     fresh loss to hide behind — the releases exhausting.
        let (mut masked, mut stepped, mut trials) = (0, 0, 0);
        for seed in 0..20u64 {
            let optimist = demonstration_market(seed).with_reserving_bias(-0.4).run(8);
            let honest = demonstration_market(seed).with_reserving_bias(0.0).run(8);
            let worst = (0..6)
                .max_by_key(|&i| honest[i].cat_events)
                .expect("a non-empty window");
            if honest[worst].cat_events < 2 {
                continue; // no real shock this seed: nothing to mask
            }
            trials += 1;
            if optimist[worst].combined_ratio < honest[worst].combined_ratio {
                masked += 1;
            }
            if optimist[worst + 1].combined_ratio > honest[worst + 1].combined_ratio {
                stepped += 1;
            }
        }
        let seeds: Vec<u64> = (0..20).collect();
        let mut reader = Reader::new(
            "P13",
            "slow_optimistic_reserving_masks_the_bad_year_then_steps_the_combined_ratio_up",
            Rule::TestLine,
            &seeds,
            8,
            "share of counted seeds on which the optimist's loss-year combined ratio is lower",
        )
        .value(if trials > 0 {
            masked as f64 / trials as f64
        } else {
            f64::NAN
        });
        reader.check(format!("{trials} seeds count (at least 12)"), trials >= 12);
        reader.check(
            format!("the loss year is masked on {masked} of {trials} (at least three quarters)"),
            masked * 4 >= trials * 3,
        );
        // The step-up is a majority effect rather than a near-universal one: the
        // true-up competes with whatever else the following year brings, and with
        // the price-herding channel live the following year's book is itself
        // moved by which followers subscribed. Measured over a wide seed set so the
        // claim is about the population of runs, not one trajectory.
        reader.check(
            format!("the year after steps up on {stepped} of {trials} (more than half)"),
            stepped * 2 > trials,
        );
        reader.record();
    }

    #[test]
    fn lagged_development_still_respects_the_hard_zero_floor() {
        // Adverse development is a capital debit like any other: an exhausted
        // syndicate in runoff cannot pay it, the balance floors at zero, and the
        // remainder is an unrecovered shortfall — never redistributed to
        // co-subscribers (several, not joint). It is not a claim on the Central
        // Fund: the claims were debited in full when they occurred, and
        // development only reverses the optimist's earlier booking credit.
        let mut spent = Syndicate::with_capital(40.0);
        let mut account = UnderwritingYearAccount::open(0, 1_000.0, -0.9);
        spent.credit(1_000.0 - account.booked_reserve()); // the optimist's booking
        spent.settle(spent.capital() - 40.0); // ... and then the year wipes it out
        assert_eq!(spent.capital(), 40.0);

        let mut shortfall = 0.0;
        while !account.is_closed() {
            let before = spent.capital();
            let movement = account.develop();
            let settlement = spent.settle(movement);
            assert_eq!(
                s6_settle(before, movement, settlement, spent.capital()),
                None
            );
            shortfall += settlement.shortfall;
        }
        assert_eq!(spent.capital(), 0.0, "capital floors at zero, never below");
        assert!(
            shortfall > 0.0,
            "the unpayable development is an unrecovered shortfall"
        );
        assert!(!spent.is_solvent(), "and the syndicate stays in runoff");

        // The market's own engine holds the same line over a full run.
        let reports = demonstration_market(3).with_reserving_bias(-0.6).run(10);
        assert!(
            reports.iter().all(|r| r.outstanding_reserves >= 0.0),
            "a reserve is never a negative liability"
        );
    }

    #[test]
    fn a_treaty_recovers_the_layer_of_the_primarys_aggregate_portfolio_loss() {
        // A reinsurance treaty is structurally a LAYER on a primary's aggregate
        // portfolio loss — no bespoke machinery, the same attachment/limit form
        // the substrate already owns. Below the retention nothing recovers; above
        // it the treaty pays the excess up to its limit and no further.
        let mut reinsurers = vec![Syndicate::with_capital(1_000.0)];
        let treaty = ReinsuranceTreaty {
            layer: Layer {
                attachment: 100.0,
                limit: 200.0,
            },
            panel: Panel::subscribe(&[SyndicateId(0)], 1.0),
        };

        // Under the retention: the primary keeps the whole loss.
        assert_eq!(treaty.recover(80.0, &mut reinsurers).recovered, 0.0);
        // Into the layer: the excess over the retention recovers.
        let mid = treaty.recover(250.0, &mut reinsurers);
        assert!((mid.recovered - 150.0).abs() < 1e-9);
        assert_eq!(mid.shortfall, 0.0);
        // Above the top: capped at the limit — the primary retains the rest.
        let top = treaty.recover(1_000.0, &mut reinsurers);
        assert!((top.recovered - 200.0).abs() < 1e-9);
        // The reinsurer's capital carried both recoveries.
        assert!((reinsurers[0].capital() - (1_000.0 - 350.0)).abs() < 1e-9);
    }

    #[test]
    fn a_reinsurer_that_cannot_pay_leaves_the_shortfall_with_the_ceding_primary() {
        // The zero floor and SEVERAL liability survive on the reinsurance panel:
        // a thin reinsurer pays min(share, capital) and the remainder is a
        // shortfall the CEDING PRIMARY retains — never redistributed to the
        // solvent co-reinsurer. This is the different path from primary
        // insolvency, where the Central Fund meets the shortfall: a reinsurer
        // is not a Lloyd's member here, so its failure is outside the fund.
        let mut reinsurers = vec![
            Syndicate::with_capital(40.0),
            Syndicate::with_capital(1_000.0),
        ];
        let treaty = ReinsuranceTreaty {
            layer: Layer {
                attachment: 100.0,
                limit: 400.0,
            },
            panel: Panel::subscribe(&[SyndicateId(0), SyndicateId(1)], 1.0),
        };

        // A 500 aggregate loss pierces the whole layer: 400 due, 200 per share.
        let recovery = treaty.recover(500.0, &mut reinsurers);
        assert!((treaty.recovery_due(500.0) - 400.0).abs() < 1e-9);
        assert!(
            (recovery.recovered - 240.0).abs() < 1e-9,
            "40 from the thin one, 200 from the deep one"
        );
        assert!(
            (recovery.shortfall - 160.0).abs() < 1e-9,
            "the primary retains what the thin reinsurer could not pay"
        );
        assert_eq!(
            reinsurers[0].capital(),
            0.0,
            "the thin reinsurer is exhausted, not negative"
        );
        assert!(
            !reinsurers[0].is_solvent(),
            "an exhausted reinsurer is in runoff"
        );
        assert!(
            (reinsurers[1].capital() - 800.0).abs() < 1e-9,
            "the solvent co-reinsurer paid only its own share"
        );
    }

    #[test]
    fn the_portfolio_tail_measure_reads_net_of_the_treaty() {
        // Gross vs net: the treaty is a layer on the primary's portfolio loss, so
        // it applies INSIDE the tail measure — each simulated year's aggregate is
        // ceded before the return-period quantile is read. The net tail is the
        // gross tail less the layer's recovery on it, and exhausting the treaty's
        // limit is exactly where the net figure stops improving.
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 500.0)],
        };
        let model = CatModel {
            annual_frequency: 0.8,
            min_damage_fraction: 0.05,
            tail_alpha: 1.3,
        };

        let mut rng = Rng::seeded(11);
        let gross = portfolio_tail_loss(&book, &model, 100.0, 400, &mut rng);
        let mut rng = Rng::seeded(11);
        let net = net_portfolio_tail_loss(
            &book,
            &model,
            Some(&Layer {
                attachment: 50.0,
                limit: 200.0,
            }),
            100.0,
            400,
            &mut rng,
        );
        assert!(gross > 0.0);
        assert!(
            net < gross,
            "cession reduces the retained tail: net {net} vs gross {gross}"
        );

        // No treaty is the gross measure, exactly — the same draws, the same answer.
        let mut rng = Rng::seeded(11);
        let none = net_portfolio_tail_loss(&book, &model, None, 100.0, 400, &mut rng);
        assert!((none - gross).abs() < 1e-12);
    }

    #[test]
    fn exposure_limits_bind_on_the_net_figure_so_reinsurance_buys_headroom() {
        // Structural commitment #1: the regulatory exposure limits are computed on
        // a NET (post-reinsurance) basis. A risk the syndicate must decline on its
        // gross cat aggregate becomes writable once a treaty caps the aggregate —
        // and the headroom the AvT multiplier reads widens the same way. The gross
        // figure is still there; it is simply not what the limit binds on.
        let policy = ExposurePolicy {
            return_period: 100.0,
            buffer: 1.0 / (LLOYDS_UPLIFT * 0.4),
            line_fraction: 0.9,
            tail_trials: 300,
        };
        let syndicate = Syndicate::with_capital(500.0);
        let model = CatModel {
            annual_frequency: 0.9,
            min_damage_fraction: 0.06,
            tail_alpha: 1.3,
        };
        let book = NetBook {
            lines: vec![NetLine::new(Territory(0), 400.0)],
        };
        let candidate = NetLine::new(Territory(0), 300.0);
        let treaty = Layer {
            attachment: 120.0,
            limit: 800.0,
        };

        let mut rng = Rng::seeded(7);
        assert_eq!(
            policy.assess(&syndicate, &book, &model, candidate, &mut rng),
            UnderwritingDecision::Decline(DeclineReason::CatAggregate),
            "gross, the accumulation breaches the cat aggregate"
        );
        let mut rng = Rng::seeded(7);
        assert_eq!(
            policy.assess_net(
                &syndicate,
                &book,
                &model,
                Some(&treaty),
                candidate,
                &mut rng
            ),
            UnderwritingDecision::Accept,
            "net of the treaty the same accumulation is coverable"
        );

        let mut rng = Rng::seeded(7);
        let gross_headroom = policy.capacity_headroom(&syndicate, &book, &model, &mut rng);
        let mut rng = Rng::seeded(7);
        let net_headroom =
            policy.capacity_headroom_net(&syndicate, &book, &model, Some(&treaty), &mut rng);
        assert!(
            net_headroom > gross_headroom,
            "net {net_headroom} vs gross {gross_headroom}"
        );
    }

    #[test]
    fn a_primary_tracks_gross_and_net_incurred_separately() {
        // The gross/net distinction is intrinsic to the accounting, not something
        // that only appears once reinsurance is bought. With no outward cover the
        // two figures coincide — and both are real, non-zero readings.
        let reports = demonstration_market(5).run(6);
        assert!(
            reports.iter().any(|r| r.gross_incurred_losses > 0.0),
            "the reference market incurs losses"
        );
        for r in &reports {
            assert!(
                (r.gross_incurred_losses - r.incurred_losses).abs() < 1e-9,
                "unreinsured, gross and net incurred are the same figure"
            );
            assert_eq!(r.reinsurance_recoveries, 0.0);
            assert_eq!(r.ceded_premium, 0.0);
        }
    }

    #[test]
    fn a_treaty_bought_with_no_prior_book_is_priced_on_the_opening_book() {
        // In year 0 no primary has a prior book, yet its treaty recovers on the
        // book it writes during the year. The treaty is priced on the book the
        // primary sets out to write, its opening book, so a treaty that can
        // recover in a year costs something in that year.
        let reinsurers: Vec<SyndicateAgent> = (0..3)
            .map(|_| SyndicateAgent::new(900.0, demonstration_genome()))
            .collect();
        let programme = ReinsuranceProgramme {
            retention_fraction: 0.15,
            limit_fraction: 0.6,
            panel_size: 2,
            reinsurer_line: 0.5,
        };
        let mut market = demonstration_market(5).with_reinsurance(programme, reinsurers);
        let first = market.step_year();
        let held: Vec<usize> = (0..market.roster_size())
            .filter(|&i| market.treaty(SyndicateId(i)).is_some())
            .collect();
        assert!(!held.is_empty(), "primaries buy treaties in year 0");
        assert!(
            first.ceded_premium > 0.0,
            "year 0's treaties cost something: ceded {}, recovered {}",
            first.ceded_premium,
            first.reinsurance_recoveries
        );
    }

    #[test]
    fn a_reinsured_market_cedes_premium_and_recovers_on_its_aggregate() {
        // The market engine places each primary's treaty at renewal, cedes the
        // reinsurance premium out of net earned premium, and settles recoveries on
        // the aggregate once the year's losses are in. Reinsurers reuse the
        // syndicate substrate wholesale — they are `SyndicateAgent`s over a capital
        // roster of their own.
        let reinsurers: Vec<SyndicateAgent> = (0..3)
            .map(|_| SyndicateAgent::new(900.0, demonstration_genome()))
            .collect();
        let programme = ReinsuranceProgramme {
            retention_fraction: 0.15,
            limit_fraction: 0.6,
            panel_size: 2,
            reinsurer_line: 0.5,
        };
        let mut market = demonstration_market(5).with_reinsurance(programme, reinsurers);
        // Long enough for the true cat process to throw a shock that pierces the
        // retention on this seed: a treaty that never responds proves nothing, and
        // how long the market waits for one is a property of the cat process, not
        // of the recovery mechanism under test.
        let reports = market.run(24);

        assert_eq!(market.reinsurer_count(), 3);
        assert!(
            reports.iter().all(|r| r.solvent_reinsurers > 0),
            "well-capitalised reinsurers survive a benign run"
        );
        assert!(
            reports.iter().all(|r| r.ceded_premium > 0.0),
            "every year cedes premium out, the first included"
        );
        assert!(
            reports.iter().any(|r| r.reinsurance_recoveries > 0.0),
            "a cat year recovers on the aggregate"
        );
        for r in &reports {
            assert!(
                r.gross_incurred_losses >= r.incurred_losses - 1e-9,
                "net incurred never exceeds gross"
            );
        }
        // The reinsurers took on real risk: at least one of them paid something out.
        let paid_out = (0..3).any(|i| market.reinsurer_capital(SyndicateId(i)) != 900.0);
        assert!(
            paid_out,
            "reinsurer capital moves with the premium it earns and the claims it pays"
        );
    }

    #[test]
    fn a_reinsurer_reprices_off_its_own_headroom_like_any_syndicate() {
        // Reinsurers reuse the AvT machinery too: a reinsurer whose capital is thin
        // against the treaty limits it has taken on runs a filled book, reads low
        // headroom, and lifts its ask — so reinsurance hardens after a cat with no
        // cycle-phase variable and no broadcast signal anywhere. A well-capitalised
        // pool over the same market does not.
        let programme = ReinsuranceProgramme {
            retention_fraction: 0.15,
            limit_fraction: 0.6,
            panel_size: 2,
            reinsurer_line: 0.5,
        };
        let ask = |capital: f64| {
            let reinsurers: Vec<SyndicateAgent> = (0..3)
                .map(|_| SyndicateAgent::new(capital, demonstration_genome()))
                .collect();
            let mut market = demonstration_market(5).with_reinsurance(programme, reinsurers);
            market.run(6);
            market.reinsurer_avt(SyndicateId(0))
        };
        // Thin against the treaty limits the primaries cede: a few per cent of
        // the deep pool. The market's scale is set by its hazard (each treaty's
        // limit is a fraction of a primary's capital), so this figure follows it.
        let thin = ask(4.0);
        let deep = ask(4_000.0);
        assert!(
            thin > deep,
            "the stretched reinsurer asks more: thin {thin} vs deep {deep}"
        );
        assert!(
            deep > 0.0 && thin > 1.0,
            "the stretched reinsurer sits above its technical floor, the idle one softens below it"
        );
    }

    #[test]
    fn reinsurers_are_shared_across_primaries() {
        // The treaty panels drawn from the pool OVERLAP: a single reinsurer sits on
        // several primaries' programmes at once. That sharing is what lets one
        // failure reach several cedents — with a private reinsurer per primary it
        // would be a purely local event.
        let reinsurers: Vec<SyndicateAgent> = (0..3)
            .map(|_| SyndicateAgent::new(900.0, demonstration_genome()))
            .collect();
        let programme = ReinsuranceProgramme {
            retention_fraction: 0.15,
            limit_fraction: 0.6,
            panel_size: 2,
            reinsurer_line: 0.5,
        };
        let mut market = demonstration_market(5).with_reinsurance(programme, reinsurers);
        market.run(1);

        let mut cedents_of = vec![0usize; 3];
        for i in 0..market.roster_size() {
            if let Some(treaty) = market.treaty(SyndicateId(i)) {
                for entry in &treaty.panel.entries {
                    cedents_of[entry.syndicate.0] += 1;
                }
            }
        }
        assert!(
            cedents_of.iter().all(|&c| c > 1),
            "every reinsurer covers more than one primary: {cedents_of:?}"
        );
    }

    #[test]
    fn a_shared_reinsurers_insolvency_strips_recoveries_from_several_primaries_at_once() {
        // A shared reinsurer's failure, at the treaty level. Two primaries cede to the
        // SAME reinsurer. A bad year exhausts it on the first primary's treaty, and
        // the second — whose GROSS book was well controlled, comfortably inside its
        // own capital once the recovery it had bought is counted — is left holding
        // a loss it never retained and goes insolvent.
        let mut reinsurers = vec![Syndicate::with_capital(50.0)];
        let layer = Layer {
            attachment: 100.0,
            limit: 400.0,
        };
        let treaty = |p: SyndicateId| ReinsuranceTreaty {
            layer,
            panel: Panel::subscribe(&[p], 1.0),
        };

        // Primary A: a heavy gross year, deep capital — it survives either way.
        let a = treaty(SyndicateId(0)).recover(500.0, &mut reinsurers);
        assert!(
            (a.recovered - 50.0).abs() < 1e-9,
            "the reinsurer pays what it has and no more"
        );
        assert!((a.shortfall - 350.0).abs() < 1e-9);
        assert!(
            !reinsurers[0].is_solvent(),
            "the shared reinsurer is exhausted and in runoff"
        );

        // Primary B: a modest gross year of 300 against 120 of capital. It bought
        // cover attaching at 100, so its intended NET retention was 100 — well
        // inside its capital. The recovery is simply not there.
        let mut primary_b = Syndicate::with_capital(120.0);
        let b = treaty(SyndicateId(0)).recover(300.0, &mut reinsurers);
        assert_eq!(b.recovered, 0.0, "nothing is left for the second cedent");
        assert!(
            (b.shortfall - 200.0).abs() < 1e-9,
            "the whole due recovery is stripped"
        );

        let intended_net = 300.0 - treaty(SyndicateId(0)).recovery_due(300.0);
        assert!(
            intended_net < primary_b.capital(),
            "gross was well controlled: intended net {intended_net} inside capital"
        );
        primary_b.settle(300.0 - b.recovered);
        assert!(
            !primary_b.is_solvent(),
            "the counterparty failure, not its own book, put B into runoff"
        );
    }

    #[test]
    fn a_reinsured_syndicate_that_survives_net_of_its_recoveries_is_not_floored() {
        // #145: Lloyd's tests a member net of the recoveries due on its claims (a
        // cash call is made only when the premiums trust fund, which receives
        // them, is short). A cedent whose gross claims took it to the floor in the
        // year, but whose recovery covers what it could not pay, is solvent: the
        // recovery repays the fund's advance and the rest is its capital.
        let mut cedent = Syndicate::with_capital(100.0);
        cedent.settle(130.0); // gross claims: 100 paid, 30 short
        let net = recover_net(&mut cedent, true, 50.0, 30.0, 0.0);
        assert!(cedent.is_solvent(), "solvent net of its recovery");
        assert!((cedent.capital() - 20.0).abs() < 1e-12);
        assert!((net.repaid_to_fund - 30.0).abs() < 1e-12);
        assert_eq!(net.release, 0.0);
    }

    #[test]
    fn a_reinsured_syndicate_that_fails_net_of_its_recoveries_is_still_floored() {
        // The same cedent with a recovery smaller than what it could not pay is on
        // the floor net of it: it keeps nothing and the whole recovery is its
        // release to the fund that stands behind its claims.
        let mut cedent = Syndicate::with_capital(100.0);
        cedent.settle(130.0);
        let net = recover_net(&mut cedent, true, 20.0, 25.0, 5.0);
        assert!(!cedent.is_solvent(), "short net of its recovery");
        assert_eq!(net.kept, 0.0);
        assert_eq!(net.repaid_to_fund, 0.0);
        assert!((net.release - 20.0).abs() < 1e-12);

        // A recovery that covers what the fund paid but not what it left unpaid
        // is still short: the insureds' unpaid claims are the cedent's too.
        let mut cedent = Syndicate::with_capital(100.0);
        cedent.settle(130.0);
        let net = recover_net(&mut cedent, true, 28.0, 25.0, 5.0);
        assert!(!cedent.is_solvent());
        assert!((net.release - 28.0).abs() < 1e-12);

        // One on the floor since an earlier year is in runoff for good: this
        // year's recovery never revives it, whatever its size.
        let mut runoff = Syndicate::with_capital(0.0);
        let net = recover_net(&mut runoff, false, 500.0, 10.0, 0.0);
        assert!(!runoff.is_solvent(), "the floor stays absorbing");
        assert!((net.release - 500.0).abs() < 1e-12);
    }

    #[test]
    fn a_net_rescues_repayment_meets_the_years_unpaid_claims_before_refilling_the_fund() {
        // #173: A fails on gross claims and the fund advances its whole balance;
        // B fails later in the year and the dry fund leaves 50 of its claims
        // unpaid. At year-end A's recovery rescues it, and the 30 it repays goes
        // to B's unpaid claims, not to the balance: the year closes with 30 paid
        // (B's, A's advance reversed), 20 unpaid and the fund dry.
        let mut fund = CentralFund::with_balance(30.0);
        fund.open_year();
        let a = fund.meet(30.0);
        assert!((a.paid - 30.0).abs() < 1e-12);
        let b = fund.meet(50.0);
        assert!((b.unpaid - 50.0).abs() < 1e-12);
        let mut cedent_a = Syndicate::with_capital(100.0);
        cedent_a.settle(130.0);
        let net = recover_net(&mut cedent_a, true, 60.0, a.paid, a.unpaid);
        assert!(cedent_a.is_solvent(), "A survives net of its recovery");
        fund.repay(net.repaid_to_fund, net.unpaid_met);
        fund.close_year();
        assert!((fund.paid() - 30.0).abs() < 1e-12, "paid {}", fund.paid());
        assert!(
            (fund.unpaid() - 20.0).abs() < 1e-12,
            "unpaid {}",
            fund.unpaid()
        );
        assert!(fund.balance().abs() < 1e-12, "the fund stays dry");

        // A repayment beyond the year's unpaid claims meets them all and
        // refills the balance with the rest. Here A itself was left 10 unpaid,
        // which its recovery meets directly, and B 15.
        let mut fund = CentralFund::with_balance(30.0);
        fund.open_year();
        let a = fund.meet(40.0);
        let b = fund.meet(15.0);
        assert!((a.unpaid - 10.0).abs() < 1e-12 && (b.unpaid - 15.0).abs() < 1e-12);
        let mut cedent_a = Syndicate::with_capital(100.0);
        cedent_a.settle(140.0);
        let net = recover_net(&mut cedent_a, true, 60.0, a.paid, a.unpaid);
        fund.repay(net.repaid_to_fund, net.unpaid_met);
        fund.close_year();
        assert!((fund.paid() - 15.0).abs() < 1e-12, "paid {}", fund.paid());
        assert!(fund.unpaid().abs() < 1e-12, "unpaid {}", fund.unpaid());
        assert!((fund.balance() - 15.0).abs() < 1e-12);
    }

    #[test]
    fn the_running_market_tests_a_cedents_floor_net_of_its_recoveries() {
        // S10's stressed market (thin capital, a shared optimistic belief) puts
        // founders on the floor. Give every primary an aggregate treaty from
        // reinsurers too deep to fail: a cedent's retained loss is then its
        // retention, and none fails net of its recoveries, though its gross
        // claims in a bad year run far past its capital.
        let beliefs = CatBeliefPopulation {
            centre: test_genome(0.5).cat_model,
            heterogeneity_spread: 0.02,
            shared_bias: -0.6,
        };
        let reinsurers: Vec<SyndicateAgent> = (0..3)
            .map(|_| SyndicateAgent::new(1.0e12, demonstration_genome()))
            .collect();
        let programme = ReinsuranceProgramme {
            retention_fraction: 0.10,
            limit_fraction: 2.0,
            panel_size: 3,
            reinsurer_line: 1.0 / 3.0,
        };
        let reports = small_market(1)
            .with_capital_scale(0.25)
            .with_cat_beliefs(beliefs)
            .with_reinsurance(programme, reinsurers)
            .run(10);
        // On this seed a cat year takes a cedent's gross claims past its
        // capital: tested gross, it reached the floor, the fund met its
        // shortfall and took its recovery. Tested net, it never fails.
        assert!(
            reports.iter().any(|r| r.reinsurance_recoveries > 0.0),
            "a cat year recovers on the aggregate"
        );
        let mut balance = 0.0;
        for r in &reports {
            assert_eq!(r.insolvencies, 0, "year {}: no cedent fails net", r.year);
            assert!(r.central_fund_payments.abs() < 1e-9, "year {}", r.year);
            assert!(r.central_fund_unpaid.abs() < 1e-9, "year {}", r.year);
            balance += r.central_fund_levy - r.central_fund_payments + r.central_fund_releases;
            assert!(
                (r.central_fund_balance - balance).abs() < 1e-9,
                "year {}: the balance is levy less payments plus releases",
                r.year
            );
        }
    }

    #[test]
    fn a_reinsured_stressed_market_leaves_claims_unpaid_only_once_the_fund_is_dry() {
        // #173: the shared-reinsurer market puts primaries on the floor in cat
        // years, some rescued net of their recoveries and some not, with a fund
        // too young to meet every shortfall. What the fund receives after it ran
        // dry (a rescued cedent's repayment, a failed one's release) meets the
        // year's unpaid claims before it refills the balance, so no year closes
        // with a balance beside unpaid claims. Seeds 6 to 8 each have such a
        // year (6's year 1, 8's year 0) with treaties priced from year 0 (#177);
        // seed 5's year 2 was the case before that.
        let mut dry_years_with_recoveries = 0;
        for seed in 6..=8 {
            let reports = shared_reinsurer_market(seed, 1.0).run(10);
            for r in &reports {
                if r.central_fund_unpaid > 0.0 {
                    assert!(
                        r.central_fund_balance < 1e-9,
                        "seed {seed} year {}: unpaid {} beside a balance of {}",
                        r.year,
                        r.central_fund_unpaid,
                        r.central_fund_balance
                    );
                    if r.reinsurance_recoveries > 0.0 && r.central_fund_releases > 0.0 {
                        dry_years_with_recoveries += 1;
                    }
                }
            }
        }
        assert!(
            dry_years_with_recoveries > 0,
            "the fund runs dry in a year some cedent recovers and the fund receives a release"
        );
    }

    /// A market whose shared reinsurers fail in the running engine: primaries
    /// close enough to the edge that a lost recovery matters, a heavy-tailed cat
    /// process (frequency 0.5, tail 1.0), and a **small shared pool** of
    /// reinsurers whose cat model understates the truth (thin tail, low
    /// frequency), so they underprice the treaties they write. The reinsurers'
    /// capital is the lever.
    fn shared_reinsurer_market(seed: u64, reinsurer_capital: f64) -> Market {
        let (primary_capital, alpha, freq) = (100.0, 1.0, 0.5);
        let n = 8usize;
        let primaries: Vec<SyndicateAgent> = (0..n)
            .map(|i| {
                SyndicateAgent::new(
                    primary_capital,
                    SyndicateGenome {
                        avt: AvtParams {
                            headroom_responsiveness: 0.35 + 0.1 * (i % 3) as f64,
                            feedback_responsiveness: 0.25,
                            share_appetite: 0.35 + 0.05 * (i % 5) as f64,
                        },
                        // Only eight thinly-capitalised primaries, most of which
                        // decline on their own exposure limits, so this fixture
                        // needs a bigger line than the reference market for a
                        // layer to fill at all: lead 0.6, followers 0.3.
                        target_line: 0.30,
                        ..demonstration_genome()
                    },
                )
            })
            .collect();
        let brokers = vec![
            Broker::new(vec![1.0; n], 0.85),
            Broker::new((0..n).map(|i| 1.0 - 0.05 * i as f64).collect(), 0.88),
        ];
        let territory = |t: u32, count: usize| TerritoryMarket {
            territory: Territory(t),
            peril: CatastrophePeril {
                annual_frequency: freq,
                min_damage_fraction: 0.07,
                tail_alpha: alpha,
            },
            insureds: (0..count)
                .map(|i| MarketInsured {
                    asset: Asset::new(100.0, Territory(t)),
                    risk_aversion: 2.0,
                    broker: BrokerId(i % 2),
                    loss_record: LossRecord::UNRATED,
                })
                .collect(),
        };
        // The reinsurers' cat model is systematically optimistic against the truth
        // (frequency 0.15 against 0.4, tail alpha 2.2 against 1.15) — an ordinary
        // cat-model error, not a special reinsurer rule.
        let reinsurer_genome = SyndicateGenome {
            cat_model: CatModel {
                annual_frequency: 0.15,
                min_damage_fraction: 0.05,
                tail_alpha: 2.2,
            },
            ..demonstration_genome()
        };
        let reinsurers: Vec<SyndicateAgent> = (0..2)
            .map(|_| SyndicateAgent::new(reinsurer_capital, reinsurer_genome))
            .collect();
        Market::new(
            primaries,
            brokers,
            vec![territory(0, 16), territory(1, 14)],
            AttritionalPeril {
                occurrence_probability: 0.25,
                mean_damage_fraction: 0.06,
            },
            0.15,
            4,
            Rng::seeded(seed),
        )
        .with_reinsurance(
            ReinsuranceProgramme {
                retention_fraction: 0.10,
                limit_fraction: 0.9,
                panel_size: 2,
                reinsurer_line: 0.5,
            },
            reinsurers,
        )
    }

    #[test]
    fn a_failed_reinsurers_unpaid_recoveries_stay_with_its_cedents_in_the_running_market() {
        // P11 is retired (§5 #11: the contagion shown at Lloyd's is the LMX
        // spiral), but the shared-reinsurer substrate stays, and this is its
        // check in the running engine: what a failed reinsurer can't pay is
        // reported as the year's shortfall, lands on its cedents and nowhere
        // else, and the reinsurer itself never goes below zero or comes back.
        // The treaty-level tests above check one settlement; this checks the
        // engine's wiring of many. The reinsurers hold almost no capital, so any
        // treaty that pays at all exhausts them; whether one pays on a given
        // seed is the run's, so these are identities, read whatever it holds.
        // That a reinsurer short of the payment leaves a shortfall is exact at
        // treaty level (`a_reinsurer_that_cannot_pay_leaves_the_shortfall_with_the_ceding_primary`).
        const PRIMARIES: usize = 8;
        let mut market = shared_reinsurer_market(1, 1.0);
        let reports = market.run(10);

        let reported: f64 = reports.iter().map(|r| r.reinsurance_shortfall).sum();
        let retained: f64 = (0..PRIMARIES)
            .map(|i| market.retained_shortfall(SyndicateId(i)))
            .sum();
        assert!(
            (reported - retained).abs() <= 1e-9 * reported.max(1.0),
            "every unpaid recovery stays with a cedent: reported {reported}, retained {retained}"
        );
        for r in &reports {
            assert!(r.reinsurance_shortfall >= 0.0);
            assert!(r.cedents_short <= PRIMARIES);
            assert_eq!(
                r.cedents_short > 0,
                r.reinsurance_shortfall > 0.0,
                "a year's shortfall is some cedent's: {r:?}"
            );
        }
        for i in 0..market.reinsurer_count() {
            assert!(market.reinsurer_capital(SyndicateId(i)) >= 0.0);
        }
        let solvent: Vec<usize> = reports.iter().map(|r| r.solvent_reinsurers).collect();
        assert!(
            solvent.windows(2).all(|w| w[1] <= w[0]),
            "a failed reinsurer stays failed: {solvent:?}"
        );
    }

    // --- Cat-model homogeneity as systemic risk (P14) ------------------------

    #[test]
    fn a_calibrated_belief_population_draws_the_centre_exactly() {
        // The reference calibration: belief centred on the truth, no shared bias,
        // no heterogeneity. Every syndicate then holds the same, correct model.
        let truth = CatModel {
            annual_frequency: 0.4,
            min_damage_fraction: 0.07,
            tail_alpha: 1.35,
        };
        let population = CatBeliefPopulation::calibrated(truth);
        let mut rng = Rng::seeded(1);
        for _ in 0..8 {
            let belief = population.sample(&mut rng);
            assert!(
                (belief.annual_frequency - truth.annual_frequency).abs() < 1e-9
                    && (belief.min_damage_fraction - truth.min_damage_fraction).abs() < 1e-9
                    && (belief.tail_alpha - truth.tail_alpha).abs() < 1e-9,
                "no spread and no bias leaves belief at the centre: {belief:?}"
            );
        }
    }

    #[test]
    fn an_optimistic_shared_bias_offsets_the_whole_population_from_the_truth() {
        // The bias is a *shared* error: every syndicate's belief lands on the same
        // side of the truth. Optimism is rarer, smaller, lighter-tailed cats.
        let truth = CatModel {
            annual_frequency: 0.4,
            min_damage_fraction: 0.07,
            tail_alpha: 1.35,
        };
        let population = CatBeliefPopulation {
            centre: truth,
            heterogeneity_spread: 0.05,
            shared_bias: -0.3,
        };
        let mut rng = Rng::seeded(7);
        for _ in 0..20 {
            let belief = population.sample(&mut rng);
            assert!(
                belief.annual_frequency < truth.annual_frequency,
                "believes cats arrive less often"
            );
            assert!(
                belief.min_damage_fraction < truth.min_damage_fraction,
                "believes cats are smaller"
            );
            assert!(
                belief.tail_alpha > truth.tail_alpha,
                "believes the tail is lighter"
            );
        }
    }

    #[test]
    fn the_heterogeneity_spread_scatters_belief_and_zero_spread_makes_it_homogeneous() {
        let truth = CatModel {
            annual_frequency: 0.4,
            min_damage_fraction: 0.07,
            tail_alpha: 1.35,
        };
        let draw = |spread: f64| {
            let population = CatBeliefPopulation {
                centre: truth,
                heterogeneity_spread: spread,
                shared_bias: 0.0,
            };
            let mut rng = Rng::seeded(11);
            (0..40)
                .map(|_| population.sample(&mut rng).annual_frequency)
                .collect::<Vec<f64>>()
        };
        let homogeneous = draw(0.0);
        let scattered = draw(0.4);
        let dispersion = |v: &[f64]| {
            let m = v.iter().sum::<f64>() / v.len() as f64;
            population_std(v, m)
        };
        assert!(
            dispersion(&homogeneous) < 1e-12,
            "zero spread is perfect homogeneity"
        );
        assert!(
            dispersion(&scattered) > 0.05,
            "a wide spread scatters belief: {}",
            dispersion(&scattered)
        );
    }

    #[test]
    fn the_cat_belief_spread_is_independent_of_the_general_genome_spread() {
        // The experiment demands belief dispersion move with every other trait held
        // fixed, so the two spreads are separate knobs on the population.
        let centre = test_genome(0.5);
        let sample_n = |genome_spread: f64, belief_spread: f64| {
            let population = GenomePopulation {
                spread: genome_spread,
                cat_belief: CatBeliefPopulation {
                    centre: centre.cat_model,
                    heterogeneity_spread: belief_spread,
                    shared_bias: 0.0,
                },
                ..GenomePopulation::new(centre, genome_spread)
            };
            let mut rng = Rng::seeded(3);
            (0..12)
                .map(|_| population.sample(&mut rng))
                .collect::<Vec<SyndicateGenome>>()
        };

        // Belief scatters while the rest of the genome is pinned.
        let beliefs_only = sample_n(0.0, 0.4);
        assert!(
            beliefs_only
                .iter()
                .any(|g| g.cat_model != beliefs_only[0].cat_model),
            "a wide belief spread scatters cat models"
        );
        assert!(
            beliefs_only.iter().all(|g| g.pricing.hurdle_rate
                == beliefs_only[0].pricing.hurdle_rate
                && g.avt.share_appetite == beliefs_only[0].avt.share_appetite
                && g.target_line == beliefs_only[0].target_line),
            "a zero genome spread leaves every other trait identical"
        );

        // And the converse: the general genome spread does not disturb belief.
        let traits_only = sample_n(0.3, 0.0);
        assert!(
            traits_only.iter().all(|g| g.cat_model == centre.cat_model),
            "a zero belief spread leaves every syndicate holding the same model"
        );
        assert!(
            traits_only
                .iter()
                .any(|g| g.avt.share_appetite != traits_only[0].avt.share_appetite),
            "the general genome spread still scatters the other traits"
        );
    }

    #[test]
    fn the_belief_population_governs_founders_as_well_as_entrants() {
        let truth = demonstration_genome().cat_model;

        // Homogeneous and biased: every founder holds the same, optimistic model.
        let homogeneous = CatBeliefPopulation {
            centre: truth,
            heterogeneity_spread: 0.0,
            shared_bias: -0.4,
        };
        let market = demonstration_market(1).with_cat_beliefs(homogeneous);
        let founders: Vec<CatModel> = (0..market.roster_size())
            .map(|i| market.cat_model(SyndicateId(i)))
            .collect();
        assert!(
            founders.iter().all(|b| *b == homogeneous.biased_centre()),
            "a homogeneous population gives every founder one model"
        );
        assert!(
            founders[0].annual_frequency < truth.annual_frequency,
            "and it sits on the optimistic side of the truth"
        );
        assert_eq!(
            market.capital_supply().unwrap().population.cat_belief,
            homogeneous,
            "entrants are drawn from the same belief population as the founders"
        );

        // Scattered and unbiased: founders' beliefs straddle the truth.
        let scattered = CatBeliefPopulation {
            centre: truth,
            heterogeneity_spread: 0.45,
            shared_bias: 0.0,
        };
        let market = demonstration_market(1).with_cat_beliefs(scattered);
        let founders: Vec<CatModel> = (0..market.roster_size())
            .map(|i| market.cat_model(SyndicateId(i)))
            .collect();
        assert!(
            founders
                .iter()
                .any(|b| b.annual_frequency > truth.annual_frequency),
            "some founders are pessimistic"
        );
        assert!(
            founders
                .iter()
                .any(|b| b.annual_frequency < truth.annual_frequency),
            "others optimistic"
        );
    }

    #[test]
    fn the_year_report_counts_insolvencies_and_they_reconcile_with_the_solvent_roster() {
        let mut market = demonstration_market(2024);
        let reports = market.run(30);
        let failed: usize = reports.iter().map(|r| r.insolvencies).sum();
        assert_eq!(
            reports.last().unwrap().solvent_count,
            market.roster_size() - failed,
            "the roster less every syndicate that hit the zero floor is the solvent count"
        );
        // The calibration fact this issue starts from: with belief centred exactly
        // on the truth, the reference market never puts a syndicate on the floor.
        assert_eq!(
            failed, 0,
            "the correctly calibrated reference market produces no insolvency"
        );
    }

    #[test]
    fn the_homogeneity_sweep_reports_one_row_per_arm_per_seed() {
        let sweep = HomogeneitySweep {
            years: 12,
            seeds: vec![1, 2],
            capital_scale: 1.0,
            arms: vec![
                HomogeneityArm {
                    name: "homogeneous_calibrated".into(),
                    heterogeneity_spread: 0.02,
                    shared_bias: 0.0,
                    herding: None,
                },
                HomogeneityArm {
                    name: "scattered_calibrated".into(),
                    heterogeneity_spread: 0.40,
                    shared_bias: 0.0,
                    herding: None,
                },
            ],
        };
        let rows = run_homogeneity_sweep(&sweep);
        assert_eq!(rows.len(), 4, "one row per arm per seed");
        assert_eq!(rows[0].arm, "homogeneous_calibrated");
        assert_eq!(rows[0].seed, 1);
        // A calibrated population is not biased against the truth, whatever its
        // spread: the market's mean belief carries the true cat load.
        for row in &rows {
            assert!(
                (row.belief_load_ratio - 1.0).abs() < 0.15,
                "{} believes {:.2}x the true cat load",
                row.arm,
                row.belief_load_ratio
            );
            assert_eq!(
                row.insolvencies, 0,
                "a calibrated market puts nobody on the floor"
            );
        }
    }

    /// The arms the systemic-risk tests below share: everything equal but belief.
    fn belief_arm(name: &str, spread: f64, bias: f64, herding: Option<f64>) -> HomogeneityArm {
        HomogeneityArm {
            name: name.to_string(),
            heterogeneity_spread: spread,
            shared_bias: bias,
            herding,
        }
    }

    /// Seeds a belief arm produced at least one insolvency at, over `SWEEP_YEARS`.
    const SWEEP_SEEDS: [u64; 2] = [1, 2];
    /// The seed panel the systemic-risk contrast is read over. The claim is about
    /// a *population* of runs rather than a single trajectory, so it is read over
    /// twelve seeds fixed in advance — every seed in the panel counted, in both
    /// the price-herded and the price-independent form of the experiment, so the
    /// two are directly comparable.
    const FAILURE_SEEDS: [u64; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    /// The seeds the price-herding sweep is read over. Wider than `SWEEP_SEEDS`,
    /// because the sweep's claim — that the price channel reaches the insolvency
    /// count — is about a population of runs.
    const HERDING_SEEDS: [u64; 5] = [1, 2, 3, 4, 5];
    const SWEEP_YEARS: usize = 25;
    /// How thickly capitalised the market the belief experiment runs in is: a
    /// scale of what founders and entrants open at (their opening capital,
    /// under the calibrated belief, set before belief moves). Not part of the
    /// experiment — it is applied identically to every arm, so the contrast
    /// between them is untouched — but it sets whether a shared shock is
    /// survivable at all. Since the requirement became premium risk (#175) the
    /// requirement, not the per-risk line, sets the reference market's opening
    /// capital, so 0.65 of it is 0.65 of the requirement; the stressed market
    /// still places business. The end state's P14 text describing the
    /// per-risk line as setting it is from before, and is left for the owner.
    const FAILURE_CAPITAL_SCALE: f64 = 0.65;
    fn seeds_with_failure_over(seeds: &[u64], arm: &HomogeneityArm) -> usize {
        seeds
            .iter()
            .filter(|&&seed| {
                run_homogeneity_arm(arm, seed, SWEEP_YEARS, FAILURE_CAPITAL_SCALE).insolvencies > 0
            })
            .count()
    }
    fn seeds_with_failure(arm: &HomogeneityArm) -> usize {
        SWEEP_SEEDS
            .iter()
            .filter(|&&seed| {
                run_homogeneity_arm(arm, seed, SWEEP_YEARS, FAILURE_CAPITAL_SCALE).insolvencies > 0
            })
            .count()
    }

    #[test]
    fn a_shared_bias_underprices_the_tail_in_unison_and_a_calibrated_population_does_not() {
        // Correlated MISPRICING, before any loss arrives: the whole population
        // believes catastrophe costs a fraction of what it does, and — being
        // homogeneous — they all believe the same fraction. The knob is exactly
        // cubic in the believed load, so the mispricing is legible from the row.
        let biased = run_homogeneity_arm(
            &belief_arm("homogeneous_biased", 0.02, -0.6, None),
            1,
            4,
            1.0,
        );
        assert!(
            biased.belief_load_ratio < 0.1,
            "the biased market believes {:.3}x the true cat load",
            biased.belief_load_ratio
        );
        assert!(
            biased.belief_dispersion < 0.02,
            "and it agrees with itself: dispersion {:.3}",
            biased.belief_dispersion
        );

        let calibrated = run_homogeneity_arm(
            &belief_arm("scattered_calibrated", 0.45, 0.0, None),
            1,
            4,
            1.0,
        );
        assert!(
            (calibrated.belief_load_ratio - 1.0).abs() < 0.2,
            "an unbiased population carries the true load on average: {:.3}",
            calibrated.belief_load_ratio
        );
        assert!(
            calibrated.belief_dispersion > 0.1,
            "while scattering widely around it: {:.3}",
            calibrated.belief_dispersion
        );
    }

    /// Reads P14 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_a_homogeneous_and_biased_market_fails_where_a_correctly_calibrated_one_never_does() {
        // The systemic-risk condition. Same seeds, same true cat process, same
        // insureds, same capital: only belief differs.
        // The claim is about a population of runs, not one trajectory: over a
        // spread of seeds the biased market reaches the zero floor again and again
        // while the calibrated ones never do once.
        let biased = seeds_with_failure_over(
            &FAILURE_SEEDS,
            &belief_arm("homogeneous_biased", 0.02, -0.6, None),
        );
        let mut reader = Reader::new(
            "P14",
            "slow_a_homogeneous_and_biased_market_fails_where_a_correctly_calibrated_one_never_does",
            Rule::TestLine,
            &FAILURE_SEEDS,
            SWEEP_YEARS,
            "seeds on which the homogeneous, biased market reaches the zero floor",
        )
        .value(biased as f64);
        reader.check(
            format!("the biased market reaches the floor on {biased} of 12 seeds (at least 4)"),
            biased >= 4,
        );

        // Homogeneity ALONE is harmless — this is the control that makes the claim
        // about shared *error*, not about agreement.
        let homogeneous_and_right = seeds_with_failure_over(
            &FAILURE_SEEDS,
            &belief_arm("homogeneous_calibrated", 0.02, 0.0, None),
        );
        reader.check(
            format!(
                "the homogeneous calibrated market reaches the floor on {homogeneous_and_right} seeds (none)"
            ),
            homogeneous_and_right == 0,
        );

        // And a population scattered AROUND the truth diversifies its error away.
        let scattered_and_right = seeds_with_failure_over(
            &FAILURE_SEEDS,
            &belief_arm("scattered_calibrated", 0.45, 0.0, None),
        );
        reader.check(
            format!(
                "the scattered calibrated market reaches the floor on {scattered_and_right} seeds (none)"
            ),
            scattered_and_right == 0,
        );
        reader.record();
    }

    /// Reads P14.1 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_the_belief_effect_survives_with_the_price_herding_channel_switched_off() {
        // P3 is convergence on a shared PRICE; P14 is convergence on a shared MODEL.
        // With herding susceptibility pinned at zero every follower quotes its own
        // blind price and anchors toward nobody — and the belief effect is untouched.
        //
        // Read over the WHOLE seed panel the systemic-risk claim itself uses, and
        // in the same form: the claim is that the biased market reaches the floor
        // repeatedly while the calibrated one never does, with the price channel
        // removed entirely. Same panel, same threshold, same controls as the
        // herded experiment — so "survives" is a like-for-like comparison of two
        // failure rates rather than a floor the price-off arm only has to clear.
        let biased = seeds_with_failure_over(
            &FAILURE_SEEDS,
            &belief_arm("homogeneous_biased", 0.02, -0.6, Some(0.0)),
        );
        let mut reader = Reader::new(
            "P14.1",
            "slow_the_belief_effect_survives_with_the_price_herding_channel_switched_off",
            Rule::TestLine,
            &FAILURE_SEEDS,
            SWEEP_YEARS,
            "seeds on which the homogeneous, biased market reaches the zero floor, herding off",
        )
        .value(biased as f64);
        reader.check(
            format!("the biased market reaches the floor on {biased} of 12 seeds (at least 4)"),
            biased >= 4,
        );
        let calibrated = seeds_with_failure_over(
            &FAILURE_SEEDS,
            &belief_arm("homogeneous_calibrated", 0.02, 0.0, Some(0.0)),
        );
        reader.check(
            format!(
                "the homogeneous calibrated market reaches the floor on {calibrated} seeds (none)"
            ),
            calibrated == 0,
        );
        reader.record();
    }

    /// Reads P3.1 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_varying_price_herding_at_fixed_belief_moves_outcomes_without_reproducing_the_belief_effect()
     {
        // The other direction of the orthogonality claim. The herding weight sits
        // on the follower's ACCEPTANCE THRESHOLD, so the sweep moves the market —
        // while still not reproducing the BELIEF effect.
        let mut quiet_failures = 0;
        let mut herded_failures = 0;
        let mut moves: Vec<f64> = Vec::new();
        for seed in HERDING_SEEDS {
            let quiet = run_homogeneity_arm(
                &belief_arm("fixed_belief", 0.02, -0.6, Some(0.0)),
                seed,
                SWEEP_YEARS,
                1.0,
            );
            let herded = run_homogeneity_arm(
                &belief_arm("fixed_belief", 0.02, -0.6, Some(0.95)),
                seed,
                SWEEP_YEARS,
                1.0,
            );
            assert_eq!(quiet.herding, 0.0);
            assert_eq!(herded.herding, 0.95);
            quiet_failures += quiet.insolvencies;
            herded_failures += herded.insolvencies;

            moves.push((herded.final_capital - quiet.final_capital).abs() / quiet.final_capital);
        }
        // Read distributionally over the panel, not seed by seed. The two arms
        // share their random stream, so what separates them is the channel
        // itself, and the channel is emphatic on most seeds and near-neutral on
        // the odd one. A per-seed threshold on that is a claim about a seed; the
        // panel is the claim.
        let mut sorted = moves.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let median = sorted[sorted.len() / 2];
        let mut reader = Reader::new(
            "P3.1",
            "slow_varying_price_herding_at_fixed_belief_moves_outcomes_without_reproducing_the_belief_effect",
            Rule::TestLine,
            &HERDING_SEEDS,
            SWEEP_YEARS,
            "relative move in final capital, herding 0.95 against 0 at fixed belief, per seed",
        )
        .per_seed(&moves)
        .note(&format!(
            "the calibrated half reads seeds {SWEEP_SEEDS:?} with founders and entrants at {FAILURE_CAPITAL_SCALE} of their opening capital"
        ));
        reader.check(format!("the median move {median:.4} > 0.05"), median > 0.05);
        let moved = moves.iter().filter(|&&m| m > 0.05).count();
        reader.check(
            format!(
                "{moved} of {} seeds move by more than 0.05 (at least 4)",
                HERDING_SEEDS.len()
            ),
            moved >= HERDING_SEEDS.len() - 1,
        );
        reader.check(
            format!(
                "the insolvency totals differ: {quiet_failures} independent vs {herded_failures} herded"
            ),
            quiet_failures != herded_failures,
        );

        // What it does NOT do is reproduce the belief effect: a correctly
        // calibrated population never reaches the zero floor however hard its
        // followers herd. Shared error is what kills, not shared price.
        let herded_and_right =
            seeds_with_failure(&belief_arm("fixed_belief", 0.02, 0.0, Some(0.95)));
        reader.check(
            format!("the herded, calibrated market fails on {herded_and_right} seeds (none)"),
            herded_and_right == 0,
        );
        reader.record();
    }

    #[test]
    fn herding_makes_followers_write_below_their_own_view_and_independence_never_does() {
        // The propagation counter: a subscription the follower accepted at a firm
        // order BELOW its own technical view — the lead's price, written on the
        // strength of who set it. With herding pinned off nobody ever concedes;
        // with it on, concessive subscriptions are a standing feature of the book.
        let mut independent = demonstration_market(2024).with_herding_susceptibility(0.0);
        let quiet = independent.run(10);
        let conceded_quiet: usize = quiet.iter().map(|r| r.concessive_subscriptions).sum();
        assert_eq!(
            conceded_quiet, 0,
            "an independent market never writes below its own view"
        );

        let mut herded = demonstration_market(2024).with_herding_susceptibility(0.9);
        let loud = herded.run(10);
        let conceded_loud: usize = loud.iter().map(|r| r.concessive_subscriptions).sum();
        assert!(
            conceded_loud > 0,
            "herding followers accept firm orders below their own price, got {conceded_loud}"
        );
    }

    #[test]
    fn the_sweep_emission_is_machine_readable_and_csv_and_json_agree() {
        let rows = vec![
            run_homogeneity_arm(
                &belief_arm("homogeneous_biased", 0.02, -0.6, Some(0.0)),
                1,
                3,
                1.0,
            ),
            run_homogeneity_arm(
                &belief_arm("scattered_calibrated", 0.45, 0.0, Some(0.0)),
                1,
                3,
                1.0,
            ),
        ];

        let csv = homogeneity_rows_to_csv(&rows);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3, "one header line then one row per arm-seed");
        assert_eq!(
            lines[0],
            HomogeneityRow::CSV_HEADER,
            "the first line is the documented header"
        );
        let width = HomogeneityRow::CSV_HEADER.split(',').count();
        for line in &lines[1..] {
            assert_eq!(
                line.split(',').count(),
                width,
                "every row has the header's width: {line}"
            );
        }
        assert!(
            lines[1].starts_with("homogeneous_biased,1,"),
            "the arm and its seed lead the row: {}",
            lines[1]
        );

        // JSON renders the same cells through the same columns, so the two emissions
        // cannot drift: every CSV cell appears verbatim in the JSON object.
        let json = homogeneity_rows_to_json(&rows);
        assert!(json.starts_with('[') && json.ends_with(']'));
        assert!(
            json.contains("\"arm\":\"homogeneous_biased\""),
            "the one string field is quoted: {json}"
        );
        for (i, line) in lines[1..].iter().enumerate() {
            for (cell, (key, _)) in line.split(',').zip(rows[i].columns().iter()) {
                let rendered = if *key == "arm" {
                    format!("\"{key}\":\"{cell}\"")
                } else {
                    format!("\"{key}\":{cell}")
                };
                assert!(
                    json.contains(&rendered),
                    "JSON carries the CSV cell {rendered}"
                );
            }
        }
    }

    // --- Selection over the genome: inheritance + mutation (P12) -------------

    #[test]
    fn an_entrant_genome_is_inherited_from_a_profitable_incumbent_not_the_prior() {
        // P12: new capacity adopts the parameters of incumbents that are making
        // money — capital follows what works. With mutation switched off and a
        // single profitable incumbent, the entrant is that incumbent's genome,
        // NOT a draw from the population prior it would have come from without inheritance.
        let winner = test_genome(0.9);
        let prior = GenomePopulation::new(test_genome(0.2), 0.0);
        let inheritance = Inheritance {
            mutation_rate: 0.0,
            selection_strength: 1.0,
        };
        let mut rng = Rng::seeded(3);

        let child = inheritance.draw(&[(winner, 0.15)], &prior, &mut rng);

        assert_eq!(
            child, winner,
            "the entrant inherits the profitable incumbent's genome wholesale"
        );
    }
    #[test]
    fn a_loss_making_incumbent_is_never_a_parent_and_an_unprofitable_market_falls_back_to_the_prior()
     {
        // P12: inheritance is success-weighted, so a genome that lost money cannot
        // seed new capacity however common it is. And when NOTHING in the market is
        // making money there is no success to imitate — the entrant comes off the
        // population prior rather than copying a failure.
        let winner = test_genome(0.9);
        let loser = test_genome(0.2);
        let centre = test_genome(0.35);
        let prior = GenomePopulation::new(centre, 0.0);
        let inheritance = Inheritance {
            mutation_rate: 0.0,
            selection_strength: 1.0,
        };
        let mut rng = Rng::seeded(11);

        let pool = [(loser, -0.2), (winner, 0.1), (loser, -0.05)];
        for _ in 0..50 {
            assert_eq!(
                inheritance.draw(&pool, &prior, &mut rng),
                winner,
                "only the profitable incumbent can be a parent"
            );
        }

        let all_losing = [(loser, -0.2), (winner, -0.01)];
        let child = inheritance.draw(&all_losing, &prior, &mut rng);
        assert_eq!(
            child, centre,
            "with no profitable incumbent to imitate, the entrant comes off the prior"
        );
    }

    #[test]
    fn inheritance_weighting_controls_how_hard_the_draw_crowds_onto_the_best_performer() {
        // P12: `selection_strength` is the market-level knob on how sharply capital
        // chases the winners. At zero the profitable pool is imitated uniformly;
        // raised, the draw crowds onto the incumbent with the strongest realised
        // return — the same pool, a different selection pressure.
        let strong = test_genome(0.9);
        let weak = test_genome(0.4);
        let prior = GenomePopulation::new(test_genome(0.1), 0.0);
        let pool = [(weak, 0.02), (strong, 0.20)];

        let share = |strength: f64| {
            let inheritance = Inheritance {
                mutation_rate: 0.0,
                selection_strength: strength,
            };
            let mut rng = Rng::seeded(29);
            (0..400)
                .filter(|_| inheritance.draw(&pool, &prior, &mut rng) == strong)
                .count() as f64
                / 400.0
        };

        let flat = share(0.0);
        let sharp = share(40.0);
        assert!(
            (flat - 0.5).abs() < 0.1,
            "zero selection strength imitates the profitable pool uniformly, got {flat}"
        );
        assert!(
            sharp > 0.9,
            "a strong weighting crowds the draw onto the best performer, got {sharp}"
        );
        assert!(
            sharp > flat,
            "raising the weighting concentrates selection: {sharp} !> {flat}"
        );
    }

    #[test]
    fn mutation_varies_the_whole_inherited_genome_without_moving_it_off_the_parent() {
        // P12: inheritance without mutation is copying, and a population of clones
        // gives selection nothing left to act on. Mutation perturbs EVERY selectable
        // trait — pricing, exposure, AvT, distribution, herding, reserving bias and
        // the cat model — by a bounded fraction around the parent's value, so the
        // child resembles its parent without being it.
        let parent = test_genome(0.6);
        let prior = GenomePopulation::new(test_genome(0.1), 0.0);
        let rate = 0.2;
        let inheritance = Inheritance {
            mutation_rate: rate,
            selection_strength: 1.0,
        };
        let mut rng = Rng::seeded(5);

        let children: Vec<SyndicateGenome> = (0..200)
            .map(|_| inheritance.draw(&[(parent, 0.1)], &prior, &mut rng))
            .collect();
        assert!(
            children.iter().any(|c| *c != parent),
            "mutation makes a child differ from its parent"
        );

        let varies = |f: fn(&SyndicateGenome) -> f64| {
            let values: Vec<f64> = children.iter().map(f).collect();
            let lo = values.iter().cloned().fold(f64::INFINITY, f64::min);
            let hi = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            (lo, hi)
        };
        let within = |(lo, hi): (f64, f64), base: f64| {
            assert!(
                lo < base && hi > base,
                "the trait mutates in both directions around {base}: [{lo}, {hi}]"
            );
            assert!(
                lo >= base - base.abs() * rate - 1e-9 && hi <= base + base.abs() * rate + 1e-9,
                "mutation stays bounded: [{lo}, {hi}] around {base}"
            );
        };
        within(
            varies(|g| g.pricing.hurdle_rate),
            parent.pricing.hurdle_rate,
        );
        within(
            varies(|g| g.pricing.credibility_k),
            parent.pricing.credibility_k,
        );
        within(varies(|g| g.avt.share_appetite), parent.avt.share_appetite);
        within(
            varies(|g| g.avt.headroom_responsiveness),
            parent.avt.headroom_responsiveness,
        );
        within(varies(|g| g.exposure.buffer), parent.exposure.buffer);
        within(
            varies(|g| g.distribution.payout_fraction),
            parent.distribution.payout_fraction,
        );
        within(
            varies(|g| g.herding_susceptibility),
            parent.herding_susceptibility,
        );
        within(varies(|g| g.target_line), parent.target_line);
        within(
            varies(|g| g.cat_model.annual_frequency),
            parent.cat_model.annual_frequency,
        );

        // The reserving bias is a signed error centred near zero, so it mutates
        // ADDITIVELY — a fractional mutation of a zero bias would never move.
        let (lo, hi) = varies(|g| g.reserving_bias);
        assert!(
            lo < parent.reserving_bias && hi > parent.reserving_bias,
            "a zero reserving bias still mutates: [{lo}, {hi}]"
        );
        assert!(
            lo >= parent.reserving_bias - rate - 1e-9 && hi <= parent.reserving_bias + rate + 1e-9,
            "additive mutation stays bounded: [{lo}, {hi}]"
        );

        // Non-selectable numerical calibration is carried across, never mutated.
        assert!(
            children
                .iter()
                .all(|c| c.exposure.tail_trials == parent.exposure.tail_trials),
            "Monte-Carlo trial counts are calibration, not traits"
        );
    }

    #[test]
    fn wired_entry_draws_an_entrant_genome_from_the_incumbents_rather_than_the_prior() {
        // P12 end-to-end: with inheritance wired, capacity that forms adopts the
        // parameters of the incumbents that made money. The prior is deliberately
        // set to a genome no incumbent holds, so an entrant that resembles the
        // incumbents cannot have come off the prior.
        let alien = SyndicateGenome {
            target_line: 0.9,
            ..test_genome(0.5)
        };
        let supply = |inheritance| CapitalSupply {
            hurdle_spread: 0.002,
            marginal_return_slope: 0.00001,
            formation_lag: 2,
            entrant_capital: 400.0,
            population: GenomePopulation::new(alien, 0.0),
            inheritance,
        };

        let mut inherited = small_market(5).with_capital_supply(supply(Some(Inheritance {
            mutation_rate: 0.05,
            selection_strength: 5.0,
        })));
        let incumbents = inherited.roster_size();
        inherited.run(10);
        assert!(inherited.roster_size() > incumbents, "capacity forms");
        for i in incumbents..inherited.roster_size() {
            let line = inherited.genome(SyndicateId(i)).target_line;
            let incumbent_line = test_genome(0.5).target_line;
            // Generous against 0.9: later entrants inherit from earlier entrants,
            // so mutation compounds a little down the generations.
            assert!(
                (line - incumbent_line).abs() < incumbent_line * 0.15,
                "entrant {i} inherits the incumbents' target line, got {line}"
            );
        }

        // Control: the same market with inheritance switched off replenishes from
        // the fixed prior, which is exactly what P12 says cannot converge.
        let mut from_prior = small_market(5).with_capital_supply(supply(None));
        let incumbents = from_prior.roster_size();
        from_prior.run(10);
        assert!(
            from_prior.roster_size() > incumbents,
            "capacity forms in the control too"
        );
        for i in incumbents..from_prior.roster_size() {
            let line = from_prior.genome(SyndicateId(i)).target_line;
            assert!(
                (line - 0.9).abs() < 1e-9,
                "without inheritance the entrant comes off the prior, got {line}"
            );
        }
    }

    #[test]
    fn a_syndicates_track_record_starts_empty_and_accumulates_from_its_own_total_return() {
        // P12: the success measure inheritance weights on is the syndicate's OWN
        // total-return signal, accumulated slowly. A syndicate that has not traded
        // a year yet has no record at all, so fresh capacity cannot seed further
        // capacity off a track record it has not earned.
        let supply = CapitalSupply {
            hurdle_spread: 0.002,
            marginal_return_slope: 0.00001,
            formation_lag: 2,
            entrant_capital: 400.0,
            population: GenomePopulation::new(test_genome(0.5), 0.2),
            inheritance: Some(Inheritance {
                mutation_rate: 0.05,
                selection_strength: 8.0,
            }),
        };
        let mut market = small_market(5).with_capital_supply(supply);
        let founders = market.roster_size();
        for i in 0..founders {
            assert_eq!(
                market.realised_return(SyndicateId(i)),
                0.0,
                "a founder opens with no track record"
            );
        }

        let mut entrant: Option<SyndicateId> = None;
        for _ in 0..10 {
            let report = market.step_year();
            if report.entrants > 0 && entrant.is_none() {
                let id = SyndicateId(market.roster_size() - 1);
                assert_eq!(
                    market.realised_return(id),
                    0.0,
                    "an entrant's first year is its first record, not an inherited one"
                );
                entrant = Some(id);
            }
        }
        let entrant = entrant.expect("capacity forms");
        assert!(
            market.realised_return(entrant) != 0.0,
            "once it has traded, the entrant carries its own record"
        );
        assert!(
            (0..founders).any(|i| market.realised_return(SyndicateId(i)) > 0.0),
            "incumbents that made money carry a positive track record for capital to imitate"
        );
    }

    /// The cross-sectional mean and dispersion of one genome trait across the
    /// market's **solvent** syndicates — the genome distribution selection is
    /// acting on, read at a point in time.
    fn genome_distribution(market: &Market, trait_of: fn(&SyndicateGenome) -> f64) -> (f64, f64) {
        let values: Vec<f64> = (0..market.roster_size())
            .map(SyndicateId)
            .filter(|&id| market.capital(id) > 0.0)
            .map(|id| trait_of(&market.genome(id)))
            .collect();
        if values.is_empty() {
            return (0.0, 0.0);
        }
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        (mean, population_std(&values, mean))
    }

    #[test]
    fn the_buffer_is_jittered_across_the_population_and_never_below_lloyds_line() {
        // The buffer is a genome trait: drawn across the population's spread
        // like any other, and inherited with mutation. Lloyd's 1.35 is the floor
        // under it, so no draw and no mutation takes a buffer below 1.
        let mut rng = Rng::seeded(11);
        let population = GenomePopulation::new(demonstration_genome(), 0.25);
        let buffers: Vec<f64> = (0..200)
            .map(|_| population.sample(&mut rng).exposure.buffer)
            .collect();
        let centre = demonstration_genome().exposure.buffer;
        assert!(buffers.iter().any(|&b| b < centre) && buffers.iter().any(|&b| b > centre));

        let on_the_line = SyndicateGenome {
            exposure: ExposurePolicy {
                buffer: 1.0,
                ..demonstration_genome().exposure
            },
            ..demonstration_genome()
        };
        let population = GenomePopulation::new(on_the_line, 0.25);
        let inheritance = Inheritance {
            mutation_rate: 0.2,
            selection_strength: 1.0,
        };
        for _ in 0..200 {
            assert!(population.sample(&mut rng).exposure.buffer >= 1.0);
            let child = inheritance.draw(&[(on_the_line, 0.1)], &population, &mut rng);
            assert!(child.exposure.buffer >= 1.0);
        }
    }

    #[test]
    fn the_release_level_is_drawn_and_inherited_like_the_buffer_and_never_below_one() {
        // The release level is a genome trait: drawn across the population's
        // spread, inherited with fractional mutation, and never below 1, since
        // Lloyd's lets a member release only what sits above its requirement.
        let mut rng = Rng::seeded(11);
        let population = GenomePopulation::new(demonstration_genome(), 0.25);
        let levels: Vec<f64> = (0..200)
            .map(|_| population.sample(&mut rng).distribution.release_level)
            .collect();
        let centre = demonstration_genome().distribution.release_level;
        assert!(levels.iter().any(|&l| l < centre) && levels.iter().any(|&l| l > centre));

        let parent = demonstration_genome();
        let inheritance = Inheritance {
            mutation_rate: 0.1,
            selection_strength: 1.0,
        };
        let children: Vec<f64> = (0..200)
            .map(|_| {
                inheritance
                    .draw(&[(parent, 0.1)], &population, &mut rng)
                    .distribution
                    .release_level
            })
            .collect();
        assert!(children.iter().any(|&l| l < centre) && children.iter().any(|&l| l > centre));
        assert!(
            children
                .iter()
                .all(|&l| (l - centre).abs() <= centre * 0.1 + 1e-9)
        );

        let at_one = SyndicateGenome {
            distribution: DistributionParams {
                release_level: 1.0,
                ..parent.distribution
            },
            ..parent
        };
        let population = GenomePopulation::new(at_one, 0.25);
        for _ in 0..200 {
            assert!(population.sample(&mut rng).distribution.release_level >= 1.0);
            let child = inheritance.draw(&[(at_one, 0.1)], &population, &mut rng);
            assert!(child.distribution.release_level >= 1.0);
        }
    }

    #[test]
    fn the_release_level_draws_off_its_own_stream_so_every_other_trait_draws_as_before() {
        // Adding a trait must not move the seeded trajectories of every other:
        // whatever the release level's centre, a founder's and a child's other
        // traits are the same draws, and the generator is left where it was.
        let with_centre = |level: f64| SyndicateGenome {
            distribution: DistributionParams {
                release_level: level,
                ..demonstration_genome().distribution
            },
            ..demonstration_genome()
        };
        let other_traits = |g: SyndicateGenome| SyndicateGenome {
            distribution: DistributionParams {
                release_level: 0.0,
                ..g.distribution
            },
            ..g
        };
        let inheritance = Inheritance {
            mutation_rate: 0.2,
            selection_strength: 1.0,
        };
        let draw = |level: f64| {
            let population = GenomePopulation::new(with_centre(level), 0.25);
            let mut rng = Rng::seeded(7);
            let founder = population.sample(&mut rng);
            let child = inheritance.draw(&[(with_centre(level), 0.1)], &population, &mut rng);
            (other_traits(founder), other_traits(child), rng.uniform())
        };
        assert_eq!(draw(1.2), draw(3.0));
    }

    #[test]
    fn each_founder_opens_at_or_above_its_requirement_on_its_opening_book() {
        // Founding capital is an initial condition, not a calibration: each
        // founder opens covering its own capital requirement on its opening
        // book, and the capital entry funds a syndicate with follows the same
        // rule for the population's central genome. No fixed currency figure
        // remains. (Where its largest line needs more, it opens there: see the
        // per-risk test below.)
        let market = demonstration_market(3);
        for i in 0..market.roster_size() {
            let genome = market.genome(SyndicateId(i));
            let requirement = market.opening_requirement(&genome);
            assert!(requirement > 0.0);
            assert!(
                market.capital(SyndicateId(i)) >= requirement,
                "founder {i} opens covering its requirement"
            );
        }
        let supply = market.capital_supply().expect("entry is wired");
        assert!(
            supply.entrant_capital >= market.opening_requirement(&supply.population.centre),
            "an entrant's fresh capital follows the same rule"
        );
    }

    #[test]
    fn a_founder_opens_able_to_write_its_opening_books_largest_line_under_its_per_risk_limit() {
        // The opening book has to be writable under both of the founder's
        // writing limits, not only the cat aggregate: a founder whose capital
        // covered its 1-in-200 but not its largest line could not lead the risk
        // (a lead's band line is its target line on the whole value). So it opens
        // at its requirement, or at its largest opening line over its line
        // fraction where that is more; entry's capital follows the same rule.
        let market = demonstration_market(3);
        let need = |genome: &SyndicateGenome| {
            let largest = market
                .opening_book(genome)
                .lines
                .iter()
                .map(|l| l.net_limit)
                .fold(0.0, f64::max);
            (largest / genome.exposure.line_fraction).max(market.opening_requirement(genome))
        };
        for i in 0..market.roster_size() {
            let genome = market.genome(SyndicateId(i));
            assert_eq!(
                market.capital(SyndicateId(i)),
                need(&genome),
                "founder {i} opens able to write its opening book"
            );
            assert_eq!(market.opening_capital(&genome), need(&genome));
        }
        let supply = market.capital_supply().expect("entry is wired");
        assert_eq!(supply.entrant_capital, need(&supply.population.centre));
    }

    #[test]
    fn the_opening_requirement_scales_with_the_buffer_and_the_target_line() {
        // The opening book is the founder's target line on every risk in the
        // market, so a wider line needs more capital, and the requirement on it is
        // Lloyd's 1.35 × the founder's own buffer × its 1-in-200.
        let market = demonstration_market(3);
        let base = demonstration_genome();
        let at = |buffer: f64, target_line: f64| {
            market.opening_requirement(&SyndicateGenome {
                exposure: ExposurePolicy {
                    buffer,
                    ..base.exposure
                },
                target_line,
                ..base
            })
        };
        let one = at(1.0, 0.1);
        assert!((at(2.0, 0.1) - 2.0 * one).abs() < 1e-9 * one);
        assert!(at(1.0, 0.2) > one, "a wider line needs more capital");
        let book = market.opening_book(&base);
        let total: f64 = book.lines.iter().map(|l| l.net_limit).sum();
        let tiv: f64 = market.insureds().map(|i| i.asset.sum_insured).sum();
        assert!((total - base.target_line * tiv).abs() < 1e-9 * tiv);
    }

    #[test]
    fn the_opening_requirement_is_premium_risk_on_the_opening_book() {
        // The opening book's requirement reads the same premium-risk measure as
        // the book written: with no catastrophe believed, the large single
        // losses its lines can take still need capital. Each line is the
        // founder's target line on the whole of one asset's tower, and the
        // opening book carries no premium: none has been written.
        let mut market = demonstration_market(3);
        for tm in market.territories.iter_mut() {
            tm.peril.annual_frequency = 0.0;
        }
        let mut genome = demonstration_genome();
        genome.cat_model.annual_frequency = 0.0;
        assert!(market.opening_requirement(&genome) > 0.0);
        let book = market.opening_book(&genome);
        let assets: Vec<Asset> = market.insureds().map(|i| i.asset).collect();
        assert_eq!(book.lines.len(), assets.len());
        for line in &book.lines {
            let a = line.attritional.expect("each opening line covers an asset");
            assert_eq!(a.layer, Layer::full_value(assets[a.asset].sum_insured));
            assert_eq!(a.share, genome.target_line);
            assert_eq!(line.net_premium, 0.0);
        }
    }

    #[test]
    fn the_reference_market_evolves_its_genome_by_default() {
        // The configuration both slow genome tests below rest on, kept in the
        // fast lane so it blocks: entry inherits from survivors (P12).
        let inheritance = demonstration_market(7)
            .capital_supply()
            .expect("the reference market has entry wired")
            .inheritance;
        assert!(inheritance.is_some());
    }

    /// Reads P12 (`docs/system-design/end-state.md`).
    #[test]
    fn slow_over_two_centuries_the_genome_distribution_settles_on_an_attractor_rather_than_diffusing()
     {
        // Pricing-rule evolution under selection. Over a 200+ year horizon,
        // insolvency culling and success-weighted inheritance together hold the
        // genome distribution somewhere the market found for itself: the
        // population mean is stationary between the last two half-centuries, and
        // its dispersion is bounded rather than diffusing. The control is the SAME
        // market replenishing entrants from the fixed prior — a distribution
        // refilled from a source no market outcome can move, which is why culling
        // alone only prunes. A reading outside the line is a finding, not a test
        // to relax.
        let years = 205;
        let evolutionary = demonstration_market(7)
            .capital_supply()
            .expect("the reference market has entry wired")
            .inheritance;
        assert!(
            evolutionary.is_some(),
            "the reference market evolves its genome by default (P12)"
        );

        // The traits are read together: selection acts on the WHOLE genome, so the
        // claim is about the genome distribution, not one lucky parameter.
        type Trait = (&'static str, fn(&SyndicateGenome) -> f64);
        let traits: [Trait; 6] = [
            ("hurdle rate", |g| g.pricing.hurdle_rate),
            ("reserving bias", |g| g.reserving_bias),
            ("herding susceptibility", |g| g.herding_susceptibility),
            ("target line", |g| g.target_line),
            ("payout fraction", |g| g.distribution.payout_fraction),
            ("buffer", |g| g.exposure.buffer),
        ];

        let track = |inheritance| {
            let mut market = demonstration_market(7).with_inheritance(inheritance);
            let mut path: Vec<Vec<(f64, f64)>> = Vec::with_capacity(years);
            for _ in 0..years {
                market.step_year();
                path.push(
                    traits
                        .iter()
                        .map(|&(_, f)| genome_distribution(&market, f))
                        .collect(),
                );
            }
            path
        };
        let evolved = track(evolutionary);
        let replenished = track(None);

        // The mean and the dispersion of one trait, averaged over a window of years.
        let window = |path: &[Vec<(f64, f64)>], t: usize, from: usize, to: usize| {
            let n = (to - from) as f64;
            let mean = path[from..to].iter().map(|row| row[t].0).sum::<f64>() / n;
            let dispersion = path[from..to].iter().map(|row| row[t].1).sum::<f64>() / n;
            (mean, dispersion)
        };

        // How tight the evolved distribution sits against the prior-fed control,
        // trait by trait.
        let mut tightening: Vec<(&str, f64)> = Vec::new();
        let mut stationary: Vec<String> = Vec::new();
        let mut bounded: Vec<String> = Vec::new();
        let (mut all_stationary, mut all_bounded) = (true, true);
        for (t, (name, _)) in traits.iter().enumerate() {
            let (mid_mean, mid_spread) = window(&evolved, t, 105, 155);
            let (late_mean, late_spread) = window(&evolved, t, 155, 205);
            let (_, control_spread) = window(&replenished, t, 155, 205);

            // Stationary: the last half-century sits where the one before it did.
            let settled = (late_mean - mid_mean).abs() < 0.15 * late_spread;
            all_stationary &= settled;
            stationary.push(format!(
                "{name} {:.4} of {late_spread:.4}",
                (late_mean - mid_mean).abs()
            ));
            // Not diffusing: mutation feeds variation in, selection takes it back
            // out, and the width of the distribution stops moving.
            let not_widening = late_spread < mid_spread * 1.3 + 1e-9;
            all_bounded &= not_widening;
            bounded.push(format!("{name} {mid_spread:.4} then {late_spread:.4}"));
            // And it is genuinely SELECTED: a population that inherits from what
            // worked is tighter than one refilled from the prior, because selection
            // keeps removing the tails mutation keeps producing.
            tightening.push((*name, late_spread / control_spread));
        }

        // The tightness claim is about the GENOME — selection acts on the whole
        // vector — so it is read across the traits together.
        //
        // The line allows one trait of six to end no tighter than the control,
        // because the **hurdle rate** sits under weaker selection than the rest:
        // with placement across a panel of many followers, a follower's own price
        // doesn't decide whether it writes — its acceptance threshold does — so
        // the price-forming traits of followers are selected less hard than the
        // capacity and payout traits.
        let tighter = tightening.iter().filter(|(_, ratio)| *ratio < 1.0).count();
        let pooled: f64 = tightening.iter().map(|(_, r)| r).sum::<f64>() / tightening.len() as f64;
        let mut reader = Reader::new(
            "P12",
            "slow_over_two_centuries_the_genome_distribution_settles_on_an_attractor_rather_than_diffusing",
            Rule::TestLine,
            &[7],
            years,
            "mean over six traits of the evolved spread over the prior-fed control's, years 155-205 (one seed: no interval)",
        )
        .value(pooled)
        .exploration();
        reader.check(
            format!(
                "every trait's mean moves less than 0.15 of its spread between the windows: {}",
                stationary.join(", ")
            ),
            all_stationary,
        );
        reader.check(
            format!(
                "every trait's later spread is below 1.3 x the earlier: {}",
                bounded.join(", ")
            ),
            all_bounded,
        );
        reader.check(
            format!(
                "{tighter} of {} traits end tighter than the control (at least 5): {}",
                traits.len(),
                tightening
                    .iter()
                    .map(|(n, r)| format!("{n} {r:.4}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            tighter >= traits.len() - 1,
        );
        reader.check(format!("the mean ratio {pooled:.4} < 0.75"), pooled < 0.75);
        reader.record();

        // What this test does NOT claim is a DIRECTION — which trait selection
        // favours, and which way. P12 states none; direction is explored over a
        // fixed seed panel in
        // `slow_which_way_selection_moves_the_reserving_bias_across_the_seed_panel` (P12.1).
        // The claims above are about where the distribution sits and how wide it
        // is, not about which way it was pushed.
    }

    /// The seed panel the directional-selection exploration is read over, fixed
    /// in advance and every seed in it counted. Eight contiguous seeds, with the
    /// attractor test's seed 7 *inside* the panel rather than being it.
    const DIRECTIONAL_SELECTION_SEEDS: [u64; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    /// The horizon each arm of the panel is run over. Shorter than the attractor
    /// test's 205 years, on eight times as many trajectories: the question here
    /// is whether selection has a consistent *direction*, not where one
    /// population happens to end up.
    const DIRECTIONAL_SELECTION_YEARS: usize = 100;

    #[test]
    fn slow_which_way_selection_moves_the_reserving_bias_across_the_seed_panel() {
        // The DIRECTION of selection, read the only way a direction can honestly
        // be read: over a panel of seeds fixed in advance, by rule D on the
        // per-seed gap. P12 states no direction, so this is the exploration
        // P12.1: it records what the panel shows and asserts nothing on it.
        // Any change to the model moves every trajectory, and with them which
        // way the panel leans; a lean is a finding, not a failure.
        let evolutionary = demonstration_market(DIRECTIONAL_SELECTION_SEEDS[0])
            .capital_supply()
            .expect("the reference market has entry wired")
            .inheritance;
        assert!(
            evolutionary.is_some(),
            "the reference market evolves its genome by default (P12)"
        );

        // The population's mean reserving bias, averaged over the run's second
        // half so the reading is of the settled population, not the founders.
        let settled_mean_bias = |seed: u64, inheritance| {
            let mut market = demonstration_market(seed).with_inheritance(inheritance);
            let half = DIRECTIONAL_SELECTION_YEARS / 2;
            let mut total = 0.0;
            for year in 0..DIRECTIONAL_SELECTION_YEARS {
                market.step_year();
                if year >= half {
                    total += genome_distribution(&market, |g| g.reserving_bias).0;
                }
            }
            total / (DIRECTIONAL_SELECTION_YEARS - half) as f64
        };

        // Positive means the evolved population reserves MORE conservatively than
        // the same market replenishing its entrants from the fixed prior.
        let gaps: Vec<f64> = DIRECTIONAL_SELECTION_SEEDS
            .iter()
            .map(|&seed| settled_mean_bias(seed, evolutionary) - settled_mean_bias(seed, None))
            .collect();
        let mut reader = Reader::new(
            "P12.1",
            "slow_which_way_selection_moves_the_reserving_bias_across_the_seed_panel",
            Rule::Directional,
            &DIRECTIONAL_SELECTION_SEEDS,
            DIRECTIONAL_SELECTION_YEARS,
            "settled mean reserving bias, evolved less prior-fed control, per seed",
        )
        .per_seed(&gaps)
        .exploration();
        reader.direction("reserving-bias gap", &gaps, Sign::Positive);
        // No assertion on the reading: it reports what the model shows.
        reader.record();
    }

    #[test]
    fn the_year_report_carries_the_genome_distribution_so_convergence_can_be_read() {
        // P12 is closed by a human read of where the genome distribution goes, so
        // the per-year emission has to carry it: the population mean of the traits
        // selection acts on, and the width of the distribution around them.
        let mut market = demonstration_market(4);
        let report = market.step_year();

        let solvent: Vec<SyndicateId> = (0..market.roster_size())
            .map(SyndicateId)
            .filter(|&id| market.capital(id) > 0.0)
            .collect();
        let mean = |f: fn(&SyndicateGenome) -> f64| {
            solvent.iter().map(|&id| f(&market.genome(id))).sum::<f64>() / solvent.len() as f64
        };
        assert!(
            (report.mean_hurdle_rate - mean(|g| g.pricing.hurdle_rate)).abs() < 1e-9,
            "the row carries the population's mean hurdle rate"
        );
        assert!(
            (report.mean_share_appetite - mean(|g| g.avt.share_appetite)).abs() < 1e-9,
            "and its mean share-appetite"
        );
        assert!(
            (report.mean_reserving_bias - mean(|g| g.reserving_bias)).abs() < 1e-9,
            "and its mean reserving bias"
        );
        assert!(
            (report.mean_herding_susceptibility - mean(|g| g.herding_susceptibility)).abs() < 1e-9,
            "and its mean herding susceptibility"
        );
        assert!(
            (report.mean_release_level - mean(|g| g.distribution.release_level)).abs() < 1e-9,
            "and its mean release level"
        );
        assert!(
            report.hurdle_rate_spread > 0.0,
            "the founders are heterogeneous, so the distribution has width"
        );

        for column in [
            "mean_hurdle_rate",
            "hurdle_rate_spread",
            "mean_share_appetite",
            "mean_reserving_bias",
            "mean_herding_susceptibility",
            "mean_release_level",
        ] {
            assert!(
                YearReport::CSV_HEADER.split(',').any(|c| c == column),
                "{column} is emitted in the documented header"
            );
        }
    }
}
