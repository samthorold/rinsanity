# Specialty Insurance Market — Domain Source Material

*Unopinionated domain knowledge mined from the `rins` project docs (`market-mechanics.md`, `phenomena.md`, `calibration.md`). This is reference material for a ground-up redesign. It records what the domain **is** — institutional facts, real-world anchors, target phenomena, and the points where a model must make a choice. It deliberately omits `rins`-specific implementation, code locations, and the project's own design critiques. Where a number comes from the real world it is marked as an anchor; where it was a `rins` modelling choice it is flagged as such.*

---

## 1. Domain glossary (ubiquitous language)

**Lloyd's of London** — a subscription insurance market (not a single insurer). Specialist **syndicates** compete to cover risks brought to them by **brokers** on behalf of clients. Risks are placed on a **subscription** basis: a lead sets terms, followers subscribe.

**Insured / Asset owner** — the party seeking coverage. Owns one or more **assets** with economic value; requests coverage (typically annually); evaluates quotes against a private willingness-to-pay.

**Asset** — a unit of economic value owned by an insured. Characterised by: `sum_insured` (total replacement value; ceiling on any single-occurrence physical loss), `territory` (geographic/peril zone), and the set of perils it is exposed to.

**Sum insured (SI)** — total replacement value of an asset; the maximum physical loss a single occurrence can inflict on it.

**Total Insured Value (TIV)** — sum of `sum_insured` across all insureds; the market's total exposure base.

**Peril** — a hazard category. Two structurally different classes:
- **Attritional** — many small, statistically *independent* occurrences (minor fire, water damage, equipment failure). Predictable in aggregate; aggregate variance compresses as the pool grows.
- **Catastrophe (cat)** — rare, large occurrences (hurricane, earthquake, flood). A single physical event strikes *all* exposed assets in a territory simultaneously → losses are *correlated by construction*. Dominant source of year-to-year capital volatility.

**Occurrence** — a single physical event of a peril, with an intensity expressed as a **damage fraction** ∈ [0, 1].

**Ground-up loss (GUL)** — physical damage independent of any insurance: `GUL = damage_fraction × sum_insured`. Hard invariant: `GUL ≤ sum_insured`.

**Policy** — an insurance contract covering a defined tranche (**layer**) of ground-up loss for a period (Lloyd's standard: annual).

**Layer [attachment, attachment + limit]** — the band of loss a policy covers:
- `gross = min(GUL, limit)`
- `net (insured loss) = gross − attachment` (0 if `GUL ≤ attachment`)
- The insured retains losses below **attachment** (the deductible) and above **attachment + limit** (uncovered excess).

**Programme / tower** — a vertical stack of consecutive layers, each an independent contract with its own attachment, limit, premium, and panel. Used when required limit exceeds a single placement.

**Rate on line (ROL)** — `premium / limit`. Decreases as attachment height rises (fewer events penetrate higher layers).

**Quote** — a syndicate's offered premium for a risk. May be declined (e.g. exposure limits breached, insolvency).

**Panel** — the set of syndicates subscribing to a single risk, each taking a share (in basis points). Net insured loss is pro-rated across the panel.

**Lead / Follow** — in the subscription market, the **lead** syndicate sets terms and price (quotes blind); **followers** subscribe on those terms, observing the lead quote.

**Premium** — price paid for coverage. Layered as:
- **ATP (Actuarial Technical Price)** — actuarially required premium given expected loss and a target loss ratio.
- **TP (Technical Premium)** — ATP plus profit/cost-of-capital loading; the long-run actuarial floor.
- **AP (Actual Premium)** — market-clearing price; TP scaled by the cycle position.

**Loss ratio (LR)** — claims incurred / premiums earned.
**Expense ratio** — acquisition + management costs as a fraction of premium.
**Combined ratio (CR)** — `loss_ratio + expense_ratio`. < 100% = underwriting profit; > 100% = underwriting loss.

**Capital** — a syndicate's loss-absorbing funds. Premiums credit it; claims debit it. Governs maximum exposure. When exhausted → **insolvent**.

**Exposure limits** — capital-linked caps a syndicate places on what it will write:
- **Per-risk line size** — max retained exposure on any single risk.
- **Cat aggregate (per peril zone)** — max summed exposure across correlated risks, bounded by the requirement that an extreme-return-period loss stays coverable within capital.

**Burning cost** — realised losses / exposure; the empirical loss-cost signal used to update pricing.

**ELF (Expected Loss Fraction)** — expected loss as a fraction of sum insured. Split into an attritional component and a cat component.

**Insolvency / runoff** — when capital is exhausted, a syndicate stops writing new business but continues settling claims on in-force policies until they expire (**runoff**).

---

## 2. Real-world institutional facts (Lloyd's)

These are facts about how the actual market operates — the institutional backdrop any model is approximating.

### Market structure
- **Subscription market**: lead sets terms; followers subscribe. A risk is placed across a **panel** of syndicates, each taking a share.
- **Broker intermediation**: Lloyd's brokers place risks with syndicates. Relationships (built over years) drive routing; switching costs are real.
- **Coverholders / binding authorities**: ~45% of Lloyd's premium is written through coverholders (delegated authority), which carry higher acquisition costs (a ceding commission, a broker fee, and managing-agent overhead all levied on the same premium).

### Capital & solvency framework
- **Funds at Lloyd's (FAL)** — member capital lodged as security for underwriting. Minimum 40% of stamp capacity (max NPI).
- **SCR (Solvency Capital Requirement)** — set at the 99.5th percentile (1-in-200-year) of ultimate total claims (Solvency II).
- **ECA (Economic Capital Assessment)** = `SCR × 1.35` — a 35% buffer above the Solvency II minimum that Lloyd's applies.
- **Solvency ratio target** ≥ 140%; **Lloyd's actual 2024: 206%** (≈ 1.5× excess capital).
- **Central Fund** — a mutual fund financed by annual contributions from members; at the Council of Lloyd's discretion it meets valid claims that a *member* cannot meet from its own resources (insolvency at Lloyd's is a member's, not a syndicate's: see §6 *Insolvency and capital calls*). A welfare mechanism, not a cycle mechanism.

### Exposure-management rules (Lloyd's Franchise Guidelines, Market Bulletin Y5375, 2022)
- **Per-risk net line** ≤ 30% of ECA + profit. **Gross line** ≤ min(25% of GWP, £200M).
- **Cat aggregate** bounded so the 1-in-200 loss is coverable within ECA.
- **Tail constraint**: the 1-in-500 loss must not exceed 135% × the 1-in-200 loss (a distribution-shape constraint, preventing thin-tail/cliff-edge books).
- Constraints apply to **net** (post-reinsurance) figures; syndicates can write larger gross lines by ceding outward reinsurance.
- These are regulatory hard floors — exceeding them requires a dispensation.

### Pricing discipline (Lloyd's Minimum Standards MS3 — *Price and Rate Monitoring*, 2021; strengthened 2022)
- Syndicates must track **Actual-vs-Technical premium (AvT)** = AP / TP. AvT < 1.0 means pricing below technical premium and must be justified.
- The **Technical Premium must include modelled cat loading derived from a cat model, not from recent experience** (2022 hard-floor + retrospective-testing rules were added specifically to prevent experience-driven cat-rate erosion during benign periods).
- **Cost-of-capital loading** must be included in the technical price and grounded in actual capital allocation. Representative: ~5% for primary/working layers; up to ~30% for upper/cat-exposed excess layers (which consume far more risk capital per unit of limit).

### Accounting & timing
- **Annual contracts**: 12-month policies; the Lloyd's standard placement cycle. Premiums earned in one year do not carry forward.
- **3-year account**: an underwriting year is held open ~3 years to let IBNR (Incurred But Not Reported) claims emerge before being **reinsured-to-close (RITC)**.
- **Names distributions**: when a year closes, net profit is crystallised and distributable to Names (capital providers), who choose whether to recommit or withdraw. This prevents indefinite capital accumulation.
- **Solvency II distribution constraint**: distributions are prohibited if they would breach the SCR; an eroded syndicate must retain profit to rebuild before distributing.

### Renewal seasonality (quarter-day calendar)
Commercial policies cluster at four standard renewal dates:

| Inception | Approx. share | Primary drivers |
|---|---|---|
| 1 January | ~40% | Reinsurance, European corporate, international programmes |
| 1 April | ~20% | Japan, South Korea, Asia-Pacific, UK mid-market |
| 1 July | ~25% | US cat-exposed (Florida/SE wind), Australia, NZ, mid-year |
| 1 October | ~15% | Fiscal-year-driven accounts, US inland property, residual |

Concentration at 1 January gives that round outsized signalling power; rate moves propagate to later renewals.

### Brokerage / premium flow
Typical brokerage rates: XoL reinsurance ~15%; direct specialty 10–20%; facultative reinsurance 5–10%; large treaty reinsurance 1–5%; coverholder ceding commission 25–35%.

Premium flow: Insured pays gross premium → broker deducts brokerage → net enters the ring-fenced Premium Trust Fund → distributed to syndicates pro-rata → syndicate books full gross as GWP, brokerage appears as an acquisition cost → syndicate pays outward reinsurance premium.

**Net Earned Premium (NEP)** = GWP − outward reinsurance ceded, adjusted for unearned-premium movements; the denominator for Lloyd's ratio calculations.

---

## 3. The annual market lifecycle

A simulated year, at the domain level:

1. **Coverage request** — insureds request coverage for their assets (annually).
2. **Routing** — a broker routes each request to a shortlist of syndicates, favouring established relationships.
3. **Pricing & quoting** — each solicited syndicate prices the risk (its loss-cost estimate, capital position, and read on the market) and either quotes or declines (e.g. exposure limit breached, insolvent).
4. **Placement** — the broker presents the best/assembled quote(s); the insured accepts or rejects based on willingness to pay. If accepted, a **policy is bound** — coverage is live.
5. **Losses occur** — throughout the year: attritional (small, frequent, independent) and occasionally catastrophe (rare, large, correlated across a territory).
6. **Claims settle** — insurers pay; capital shrinks. An insurer that exhausts capital becomes insolvent and goes into runoff.
7. **Year-end learning & adjustment** — insurers update pricing models from experience; brokers adjust relationship scores; profits may be distributed; capital carries over; if the market is profitable, **new capacity enters**; policies expire and are re-underwritten at renewal.

Repeat over many years → emergent macro patterns (Section 5).

---

## 4. Domain mechanics

### 4.1 Risk transfer & layers
Insurance transfers a defined tranche of ground-up loss from insured to market. The three loss layers per occurrence:

| Layer | Meaning | Quantity |
|---|---|---|
| Asset value | Total economic value exposed | `sum_insured` |
| Ground-up loss (GUL) | Physical damage, insurance-independent | `damage_fraction × sum_insured` |
| Insured loss | Market's share after policy terms | `min(GUL, limit) − attachment` |

### 4.2 Attritional vs catastrophe (the central structural distinction)
- **Attritional**: independent draws per policy. Aggregate variance compresses as `1/√N` (Law of Large Numbers). Pooling works.
- **Catastrophe**: a *single shared occurrence* strikes all exposed assets in a territory at once. Adding more risks in the same territory does **not** reduce the CV of the cat component — the dominant variance is event-level severity, perfectly correlated across the exposed pool. Only diversification *across uncorrelated perils and territories* reduces cat variance.

This is why catastrophe-exposed books stay volatile regardless of size, and why cat loading in premium is structurally different from attritional loading.

### 4.3 Pricing
Actuarial loss-cost estimate blended with market signal:
- **ATP** = `E[loss] / target_loss_ratio` (built-in profit margin when target LR < 1).
- Loss cost splits into **attritional ELF** (updated from realised burning cost — high frequency, one year is informative) and **cat ELF** (anchored to a cat model, *not* updated from experience — a quiet decade is a benign sample, not evidence the hazard changed; experience-updating cat ELF causes systematic soft-market rate erosion, the dominant cycle failure mode).
- **Expense loading is multiplicative**, not additive: `gross = pure_premium / (1 − expense_ratio)`. (Additive loading systematically underprices, because each unit of loading must itself be covered.)
- **Credibility weighting**: a syndicate blends its own loss experience with the industry benchmark; weight on own experience rises with volume (low-volume syndicates lean on the benchmark; specialists trust their own data). The actuarially correct form (Bühlmann-Straub) makes credibility a function of information content (within- vs between-syndicate variance), not just years or volume.

### 4.4 Exposure management
Two capital-linked limits, recomputed from current capital at quote time:
- **Per-risk line**: `max_line ≈ line_capacity_fraction × capital`.
- **Cat aggregate**: `max_cat_aggregate = solvency_capital_fraction × capital / pml_damage_fraction_at_1in200`, where the 1-in-200 damage fraction is derived from the cat model.

Because both scale with capital, a post-cat capital drawdown tightens both **simultaneously** for the syndicate it struck — its capacity crunch and the subsequent price hardening are two consequences of the same depletion, reinforcing each other. The market's capacity need not fall: at Lloyd's it rose for the next year after every natural catastrophe with a figure, by 7% for 2006 with £1.2bn of new money (§6 *By major-cat year*).

### 4.5 Capital & solvency dynamics
- **Persistent capital**: premiums credit, claims debit, year-end balance carries over; no annual re-endowment. Capital floors at zero → insolvency.
- **Distributions**: profit released to capital providers prevents indefinite accumulation; suppressed in loss years and when capital is below a solvency floor (so an impaired syndicate rebuilds rather than distributing into a death spiral).
- **Entry**: elevated returns (AP/TP above a threshold) attract new capacity (new syndicates, ILS, sidecars). Real-world formation lag 12–18 months; new entrants then take 2–3 years to build broker relationships before reaching material panel share (the combined lag sustains hard markets). Capital supply has a **rising supply curve**: easiest capital deploys first; marginal capital needs progressively higher expected returns.
- **Exit**: full class exit is rare (heavy relational + regulatory cost). The real soft-market levers are *gradual*: reducing participation/line fractions, pricing discipline (rates above market, letting business route elsewhere), and terms tightening (higher deductibles, exclusions). Continuous line-fraction reduction, not binary exit, is the realistic withdrawal mechanism.

### 4.6 Loss settlement cascade
`Occurrence → ground-up loss → apply policy terms (attachment/limit) → claim settled → capital debited (insurer pays min(amount, capital); insolvency on first crossing zero)`. Panel claims are pro-rated by share; the sum of settled amounts equals the net insured loss (up to rounding).

Settlement invariants: `GUL ≤ sum_insured`; no claim below attachment; insured loss ≤ limit; settled amounts sum to insured loss; expired policies generate no claims.

### 4.7 Investment income (a cycle co-driver)
Syndicates earn returns on the Premium Trust Fund and FAL. High yields (e.g. 2022–24: 4–5%) let syndicates tolerate CRs above 100% on total return, softening the hard-market signal; near-zero yields (2010–21) force the full cost of capital from underwriting alone, making hard markets sharper and longer. Venezian (1985) and Cummins & Outreville (1987) identify the interest-rate channel as a co-driver of cycle *period* — the empirical 5–10-year cycle aligns with the interest-rate cycle, not purely with cat frequency. Lloyd's 2024 investment return ≈ 4.5% of the balance sheet.

### 4.8 Reserve development / IBNR (a lagged capital shock)
Under the 3-year account, reserves develop after the loss year:
- **Adverse development** (strengthening): additional capital charges 12–24 months post-event — a secondary, lagged shock that sustains hard markets beyond the triggering year (e.g. post-Katrina strengthening through 2007–08).
- **Favourable development** (release): in benign years, releasing excess reserves inflates reported profit and masks deteriorating underwriting quality; when releases exhaust, the true CR steps up abruptly — a hardening trigger with no new catastrophe (e.g. Lloyd's 1988–92; US P&C ~2001).

### 4.9 Reinstatement premiums
After a cat claim exhausts a layer, a **reinstatement premium** (typically 100% of the original layer premium, pro-rated) restores the limit for the rest of the year. Effects: (1) additional premium income in the same year as the loss, partly offsetting capital impact; (2) automatic within-year hardening — a second event costs an additional reinstatement, a non-linear penalty for cat frequency absent from flat annual premiums. Lloyd's quoted ROL includes the reinstatement cost.

### 4.10 Outward reinsurance
The primary tail-risk-management mechanism: a syndicate cedes a tranche of gross exposure for a reinsurance premium, reducing net retained loss in large cat years. Gross vs net is fundamental to capacity accounting (regulatory limits apply to net). Reinsurance is *simultaneously* stabilising (dampens individual-firm first-order cat losses) and destabilising (a reinsurer insolvency removes expected cession recoveries from multiple primaries at once — a correlated secondary shock).

Stances in the ABM literature on modelling reinsurance:
1. **Omit it** — rely on capital constraints + exposure limits as the sole capacity mechanism (a noted gap).
2. **Parametric net retention** — each insurer retains a fixed fraction of each gross loss; reinsurance is a balance-sheet multiplier, no reinsurer agents.
3. **Reinsurers as agents** — finite-capital reinsurers with their own balance sheets, XoL contracts, cat-bond fallback; enables counterparty-contagion study.
4. **Exogenous reinsurance price index** — reinsurance as a time-series price signal feeding primary loss ratios (no reinsurer agents).

---

## 5. Target emergent phenomena

The macro behaviours a first-principles model aims to reproduce *without hardcoding them*. Each is a domain phenomenon with a real-world basis; the "mechanism" column is the agent-level story believed to generate it.

| # | Phenomenon | What it is / why it matters |
|---|---|---|
| 0 | **Risk Pooling (LLN)** | Aggregate attritional losses predictable (CV ~ 1/√N); cat losses do *not* compress with pool size (shared occurrence). Validates the loss architecture. |
| 1 | **Underwriting Cycle** | Multi-year oscillation of premium rates (Lloyd's: 5–10 yr peak-to-peak). Soft (capital abundant, rates → ATP, CR → 100%) → shock (cat/reserve depletes capital) → hard (capacity scarce, rates rise, CR < 100%, capital rebuilds) → capital entry → soft. *The most robust stylised fact in property-cat reinsurance.* Drivers: capital depletion, capital entry lag, investment income, reserve development, reinstatement, demand elasticity, competitive/herding pricing. |
| 2 | **Catastrophe-Amplified Capital Crisis** (not shown at Lloyd's; shown in a thinner-capitalised market) | A large cat forces simultaneous losses beyond the capital of the writers exposed to it → a cluster of insolvencies. **At Lloyd's the sources read show no such crisis**: the Central Fund's use did not rise in the natural-cat years 2005, 2017 and 2022 or the two years after each, and capacity rose for the next year in every year with a figure; the one rise, 2001–02, began before 11 September (§6 *By major-cat year*). **The crisis is shown in Florida's property market after Hurricane Andrew (1992)**: Andrew "resulted in the insolvency of ten insurers" and the state guaranty association expected a shortfall of about $500m [Florida Senate 2000]; the seven Florida insurers that failed in 1992–93 were "small players", with about 80,000 policies between them [R Street 2022]. Capital decides it: a 1999 Wharton study found Florida's insurers of 1997 could pay at least 99% of a $20bn hurricane, against 94% at their 1991 capitalisation [Florida Senate 2000]. So it is a phenomenon of writers whose capital one event exceeds, not of Lloyd's in the years read. Driver: cross-writer correlation of held risk from shared occurrence, meeting thin capital. |
| 3 | **Broker-Syndicate Network Herding** | Followers converge on a credible lead quote even when their own estimates differ → clustered pricing, amplified mispricing in both directions. Channel for both information transmission and error propagation; which dominates depends on relationship-network topology. |
| 4 | **Specialist vs Generalist Divergence** | Narrow-specialism syndicates outperform in stable periods but are more exposed to correlated shocks in their line. Tests whether heterogeneity produces realistic performance dispersion vs portfolio convergence. |
| 5 | **Relationship-Driven Placement Stickiness** | Brokers keep routing to established partners despite cheaper/newer capacity available; market share adjusts slowly. Damps competitive adjustment, lengthens cycles. A behavioural friction with empirical counterparts. |
| 6 | **Counter-cyclical Capacity Supply** | After shocks, new syndicates enter (attracted by returns), restoring capacity with a multi-year lag; in soft markets / post-cat, capacity exits. Prevents permanent post-cat oligopolisation. The entry lag is what lets hard markets sustain elevated rates long enough to attract capital. |
| 8 | **Geographic / Peril Accumulation Risk** | A single event strikes all syndicates holding exposure in the struck region at once. Routing + specialism produce systematic accumulation of correlated exposure. Effective diversification depends on *spread*, not size. Creates selection pressure toward diversification from capital constraints, not a hardcoded goal. Exists on the demand side too (an insured with many assets in one territory accumulates correlated GUL). |
| 9 | **Experience Rating & Insured Risk Quality** | Underwriters surcharge/restrict/decline insureds by loss history → the insured pool self-selects; chronic loss-generators pushed to specialist markets or out. A shrinking pool in hard markets damps apparent hard-market profitability. |
| 10 | **Layer-Position Premium Gradient** | ROL decreases with attachment height (working layers 15–30%, upper/remote 1–8%), emerging from each layer's expected-loss distribution. Post-cat hardening is non-uniform: primary-layer rates spike more than upper-layer. Adds a vertical (layer) specialism dimension orthogonal to line-of-business. |
| 11 | **Reinsurance Contagion Cascade** | A reinsurer insolvency makes multiple primaries lose expected cession recovery simultaneously → correlated secondary shock, can trigger primary insolvencies even with well-controlled gross exposure. Requires finite-capital reinsurer agents + shared reinsurers. |
| 12 | **Pricing-Rule Evolution Under Selection Pressure** | Over long horizons (200+ yr), syndicates with miscalibrated pricing sensitivities underperform/go insolvent; the surviving parameter distribution converges to a natural equilibrium — making market behaviour a *finding* rather than an assumption. |
| 13 | **Reserve Development / Adverse Loss Reserve** | Reserves develop after the loss year (3-year account): adverse development = lagged capital shock extending hard markets; release exhaustion = abrupt hardening trigger with no new cat. |
| 14 | **Cat-Model Homogeneity as Systemic Risk** | When all syndicates use the same vendor cat model, they misprice the same events in the same direction (e.g. Andrew 1992, Harvey 2017, Ida 2021). Distinct from behavioural herding: independent agents arrive at the same *wrong* answer through shared structural assumptions. |

*Evidence note (#2).* The Lloyd's side of the row follows §6 *Insolvency and capital calls*, *By major-cat year* and *Insolvent corporate members by year first named*, and their sources. Read in full, from the PDF's extracted text: the Florida Senate Committee on Banking and Insurance's Interim Project Summary 2001-001, *Whether Florida's insurance laws are adequate to respond to the next major hurricane* (October 2000), which also reports the 1999 Wharton study and A.M. Best's concern that "thinly capitalized, opportunistic insurers" taking Florida's riskiest properties "would not survive a single catastrophic event". Read only as a fetch tool's extract, with the passages quoted: R Street's *Florida's failing insurers: who's next?* (May 2022) and AXA XL's *Remembering Hurricane Andrew's lessons, 30 years later* (August 2022). The counts of Andrew's insolvencies differ by source and scope: ten insurers [Florida Senate 2000], seven Florida insurers in 1992–93 [R Street 2022], and "at least 16 insurance companies" [AXA XL 2022]; none gives the failed insurers' capital ratios, so "thinly capitalised" rests on their size and on the Wharton comparison, not on a measured ratio. Where the sources disagree with recall: recall placed the crisis at Lloyd's; the sources don't show it there, and place it in a thinner-capitalised market.

Sources: [Florida Senate 2000](https://flsenate.gov/UserContent/Committees/Publications/InterimWorkProgram/2001/pdf/2001-001bi.pdf); [R Street 2022](https://www.rstreet.org/2022/05/12/floridas-failing-insurers-whos-next/); [AXA XL 2022](https://axaxl.com/fast-fast-forward/articles/remembering-hurricane-andrews-lessons-30-years-later).

**Not a phenomenon here: concentration rising after a catastrophe.** The table has no row 7. Concentration (the share of capacity held by the largest syndicates or managing agents) is not shown to rise after a major catastrophe at Lloyd's and then erode as new capacity enters; in the one catastrophe year with a series on both sides, it fell.

- **2022 (Ian): the largest syndicates' share fell.** The fifteen largest syndicates held 53% of stamp capacity for 2021, 51% for 2022, 50% for 2023 and 47% for 2024, while total capacity grew from £37bn to £40bn, £49bn and £53bn [Howden Re 2024]. The ten largest held 39% for 2023, 36% for 2024 and 37% for 2025 (total £49bn, £53bn, £56bn); for 2025 the capacity of syndicates under £100m grew 22%, of those from £100m to £800m 14%, and of those over £800m 2%, and 2024 saw eleven new syndicates launched (2023: three) [Howden Re 2025]. New capacity entered after the catastrophe, and it went mostly to the smaller syndicates, not the largest.
- **2017 (Harvey, Irma, Maria): no change visible.** The ten largest syndicates held 42% of capacity in 2015 [Aon 2015] and 42% in 2019 [Aon 2019], the 2019 figure including AXIS's acquisition of Novae; the ten largest managing agents held 49% in 2019 [Aon 2019]. No figure for 2017 or 2018 was read, so a rise and fall within those four years isn't ruled out.
- **1992 (Andrew): a rise over the whole loss period, with no erosion.** From 1990 to 1994 the number of syndicates fell from 386 to 179 while capacity stayed near £11bn (£11,070m, then £10,954m), and the syndicates over £100m doubled from 15 to 30 [Long 1997, from Chatset figures; the Membership Department's counts in the same thesis are 401 in 1990 and 167 in 1996]. Taking each size band at its lower bound, the syndicates over £100m held at least 8.7% of capacity in 1986 (£8,511m in all), at least 17.3% in 1990 and at least 39.4% in 1994 (computed here from the thesis's table, a floor, not a share it states). Long attributes the fall in numbers to "the loss experience of Lloyd's over the same period", and reads the flat capacity as the syndicates still trading having grown "either through merger or through raising new capital". So the rise runs from 1986 through the 1988–92 losses, of which no source read separates Andrew's share (§6 *By major-cat year*), and it didn't erode: the count went on falling, to 62 syndicates by 2004–06 (§6 *Insolvent corporate members by year first named*).
- **2001, 2005 and 2011: no share read.** The counts in §6 *By major-cat year* show syndicates falling from 108 to 86 after 2001, from mergers and syndicates ceasing to trade, and rising after 2005 (62 for 2006, then 66, 72 and 80). Without the largest syndicates' share, neither count shows concentration moving one way or the other.
- **Elsewhere.** In Florida after Andrew the largest insurers cut their exposure, and by 2000 thirty-four insurers, many of them new, had taken over 927,000 policies out of the residual market [Florida Senate 2000]: share moved away from the large incumbents, not toward them.

*Evidence note (concentration).* Read from the PDFs' extracted text: Robert Long's City University doctoral thesis *A structural analysis of Lloyd's of London* (1997), its section on syndicate numbers and the size distribution of syndicates (Figure 1.5, from Chatset) read in full and the rest searched for *concentration*, *largest*, *merger* and *consolidat*; Aon Benfield's *Lloyd's Update* of June 2015 (executive summary and capacity pages) and Aon's *Lloyd's Update: Redefining the Future* of September 2019 (capacity distribution pages), read in full; Howden Re's *Lloyd's of London Syndicate analysis* of June 2024 and June 2025, the capacity pages read in full and the shares checked against the rendered pages (Howden's capacity figures come from Insurance Insider's syndicate capacity report). The Lloyd's Annual Reports for 2004–2006 were searched for *largest*, *concentration* and *top ten*: they give no concentration figure, and by Aon's 2015 account Lloyd's had not published a total market capacity since 2008, so the shares from 2015 on are Aon's and Insurance Insider's estimates. Read only as a fetch tool's extract: Insurance Journal's *Lloyd's and its Syndicates 2015* (September 2015), which describes larger syndicates growing and consolidation by acquisition but gives no share. The series differ in measure (ten or fifteen largest syndicates, managing agents) and in estimator, so each is compared only with itself. Not reached: The Insurer's analysis *Lloyd's five largest managing agents account for 30% market share* (paywalled; its date unknown), the Aon updates for 2011–2013 and 2017–2018, any share for the years around 2001, 2005 and 2011, and any academic series of concentration ratios or Herfindahl indices for Lloyd's (none found). These gaps leave 2001, 2005, 2011 and 2017–18 unread rather than negative; they could hide a short rise, but the one window read on both sides of a catastrophe (2022) shows a fall. Where the sources disagree with recall: recall expected share to concentrate on the survivors after a catastrophe and erode later; after Ian it went the other way from the first year, and the one long rise (1986–94) came with the loss period as a whole and was not reversed.

Sources: [Long 1997](https://openaccess.city.ac.uk/id/eprint/20858/); [Aon 2015](https://www.actuarialpost.co.uk/downloads/cat_1/Aon_lloyds_update.pdf); [Aon 2019](https://www.actuarialpost.co.uk/downloads/cat_1/Aon-lloyds-update-redefining-the-future.pdf); [Howden Re 2024](https://image.comms.howdenre.com/lib/fe2911737364047b741c79/m/1/a4c2fca3-971c-4a25-8960-daa62cf92064.pdf); [Howden Re 2025](https://www.howdenre.com/sites/howdenre.howdenprod.com/files/2025-05/HowdenRe_lloyds_of_london_syndicate_analysis_june_2025.pdf); [Insurance Journal 2015](https://www.insurancejournal.com/magazines/mag-features/2015/09/07/380309.htm); Florida Senate 2000 as above.

**Note on emergence vs encoding:** a phenomenon is only a genuine *test* of the model if it emerges from first-principles agent behaviour and can be checked against an independent empirical target. A phenomenon produced by a hardcoded response function (e.g. a fixed capacity price uplift, designer-set cycle amplitude bounds, a fixed herding weight, a fixed pricing memory) is tautologically consistent with its parameters and cannot falsify the assumptions baked into it. The redesign decision of *which* behaviours to let emerge vs encode determines what the model can actually validate.

---

## 6. Calibration anchors (real-world reference numbers)

Anchors for a US-Atlantic-wind / Lloyd's-specialty scope. These are real-world reference points; treat specific simulation parameter values as one prior calibration, not domain truth.

### Peril frequency (US Atlantic hurricane)
- All-category US landfalling hurricanes: **~1.7/yr** (NOAA, 1900–present).
- Major (Cat 3+) US-landfalling: **~0.6/yr** historically.
- NOAA NCEI billion-dollar hurricane events: **~1.5/yr** (>$1B insured); events above ~$5B industry threshold: **~0.3–0.6/yr**.
- Swiss Re sigma 2025: insured nat-cat losses exceeded **$100B for the fifth consecutive year** (2020–24); 2024 alone: Helene (~$16B insured), Milton (~$25B insured).
- A **market-loss-event** rate (one event hits the whole panel at once) of ~0.5/yr sits mid-range of the >$5B-threshold band.

### Peril severity (cat damage fraction)
- GPD shape from peaks-over-threshold on US hurricane damage: empirical ξ = **0.66–0.80** (95% CI) → equivalent Pareto α = **1.25–1.52** (α = 1/ξ). This is a genuinely heavy tail (α near 1.5 ⇒ near-infinite variance).
- Modelling tension: heavier tails (α ≈ 1.5) match empirics but give infinite variance (destabilises EWMA estimators); softer tails (α ≈ 3) buy finite variance at the cost of understating the tail. A **decision point**, not a settled value.
- Hurricane deductibles: **1–5% of TIV** for standard coastal property.
- Per-syndicate capital impact in a major event: roughly **2–20%** for large syndicates (order-of-magnitude, e.g. Hurricane Ian).

### Attritional frequency / severity (large commercial property, ~$50M class)
- Claim frequency ~**0.2/yr per insured** (≈ one per 5 years) consistent with large risks where deductibles/risk-management suppress reported frequency.
- Commercial-property attritional loss ratio at Lloyd's: typically **45–50% of NEP**.
- LogNormal severity (σ≈1.0) standard for property damage; mean partial loss a few % of SI.

### Pricing / ROL
- US commercial property direct: **1–5% ROL** normal market; 3–8% hard market post-major-cat.
- Lloyd's direct property specialist (pre-Ian): **2–4% ROL**; post-Ian renewals **+30–60%**.
- Layered ROL (hard market 2022–24): primary/working **15–30%**; first excess **5–15%**; upper/remote **1–8%**.

### Combined ratios (Lloyd's actuals)
- 2024: **86.9%** (attritional LR 47.1%, major claims 7.8%, expense 34.4%).
- 2023: **84.0%** (attritional LR 48.3%).
- Property reinsurance 2024: ~75% (benefiting from prior-year reserve releases).
- Outlook 2025–26: 90–95% as the market softens.
- Bimodal by design: **75–84% benign years, 110–120% major-cat years** — pooling reserves the cat loading in good years for rare bad ones; long-run average converges to ~89%.

### Expense structure (Lloyd's 2024)
- Brokerage + acquisition: ~**22.6% of NEP**; management expenses: ~**11.8%**; total operating expense ratio ~**34.4%**.
- Lloyd's levies: annual subscription ~0.36% of GWP; Central Fund contribution ~0.35% of GWP.
- Cost-of-capital loading: ~5% primary, up to ~30% upper/cat layers.

### Capital / solvency
- FAL minimum 40% of stamp capacity; ECA = SCR × 1.35; solvency target ≥ 140%; **Lloyd's 2024 actual 206%**.
- Investment return on assets (Lloyd's 2024): ~4.5% of the balance sheet.

### Insolvency and capital calls

**No usable frequency.** The sources read give no rate of syndicate insolvency that maps onto a model syndicate-year, and none is stated here as an anchor. What they do support:

- **Insolvency at Lloyd's is a member's, not a syndicate's.** A syndicate is an annual venture of its members; a loss year ends in a *cash call* on those members, and a member that cannot meet it is the insolvent party. The Central Fund then meets the valid claims that member cannot, through *undertakings* the Council gives each year "to certain corporate members to use the New Central Fund to discharge the liability of those members where they have unpaid cash calls and do not have the resources to meet those cash calls" [AR 2004, AR 2005]. Each member's capital "is not available for the liabilities of other members" [capital structure]. A syndicate that loses its backing is *put into run-off* (it stops underwriting and settles its liabilities), as Cotesworth's syndicates 535 and 1688 were in September 2001, after their parent HIH's liquidation and a search for new funding [Cotesworth 2001]. So the market's own record counts insolvent members and Central Fund drawdowns, not insolvent syndicates.
- **One cluster in the years read, then near zero.** The Central Fund paid £39.9m of claims for insolvent members in 2001 and set aside £100m under undertakings to them [Central Fund 2002]; it paid £191m in 2003, £137m in 2004 and £146m in 2005 [AR 2004, AR 2005]; £35m in 2009 and £1m in 2010 [AR 2010]. The cumulative undertakings given reached £925m by the end of 2004, £1,142m by the end of 2005, and £1.2bn by the end of 2010, of which £0.4bn had come back as recoveries (net cost £0.8bn) [AR 2004, AR 2005, AR 2010]. In 2024 the Council gave no supporting commitment to a member in provisional liquidation and held no provision for one [AR 2024].
- **How many failed.** The Central Fund notes name each corporate member paid more than £500,000 in a year. Between 2003 and 2010 they name twenty-one (listed in full, with the later ones, under *Insolvent corporate members by year first named* below; among them Cotesworth Capital, Duncanson & Holt, Grenville Underwriting, Kite Dedicated Capital, formerly Goshawk Dedicated (No 2), Shrewsbury Underwriting Capital, Standfast and SOC Corporate Member No. 1), with smaller ones grouped as "other corporate members" [AR 2004, AR 2005, AR 2010]. The market they failed in had 139 syndicates in 1999, 108 in 2001 and 86 in early 2002, the fall from mergers and syndicates ceasing to trade, accelerated by 11 September [syndicate counts 2002]; 62 syndicates were registered for 2006 [AR 2005].
- **Major-cat years did not produce the cluster.** For 2005 (Katrina, Rita, Wilma): "Despite the large hurricane claims, we avoided any significant impact on the Central Fund" [AR 2005]; of the £146m paid in 2005, £76m went to Kite Dedicated Capital (formerly Goshawk), first listed that year, and most of the rest to members already listed for 2003–04. The cluster predates the 2005 hurricanes: payments to insolvent members had begun by 2001 [Central Fund 2002], and Cotesworth's run-off followed its parent HIH's liquidation, not a catastrophe [Cotesworth 2001]. The sources read don't say which year of account broke which member.

**By major-cat year.** For each year: the Central Fund's use, followed through the years its year of account stays open (a year of account closes at the end of its third year [AR 2022]), the capacity for the next year, and the syndicates put into run-off. Central Fund use is the one measure Lloyd's reports the same way in every year read.

- **1992 (Andrew): missing.** No source reached gives the Central Fund's use, the syndicates put into run-off or a capacity figure for the years after Andrew. The one capacity figure is a recollection, eight years on, by a deputy chairman of 1993–95: the Council's July 1993 estimate of £5bn of capacity for 1994, "down from £9bn", ended at £11bn, £2bn of it corporate [Hiscox 2001]. That movement belongs to the 1988–92 Names crisis, and no source read separates Andrew's share of it. The liabilities of 1992 and earlier years were reinsured into Equitas [HMRC LLM1020], so the run-off syndicates of that period don't appear in the later reports read.
- **2001 (the World Trade Center, a man-made catastrophe): the one rise, with more than one cause.** The Central Fund paid £39.9m for insolvent members in 2001 and set aside £100m [Central Fund 2002], then £465.5m in respect of corporate members in 2002, the largest year in the reports read, and £191.1m in 2003 [AR 2004]. The 2001 and 2002 payments, about £0.5bn together, account for the payments before 2003 to members the reports don't name (*Insolvent corporate members by year first named*, below). The rise began before the attack: in August 2001 the trade press reported early estimates that £150m of losses would go unpaid by members and fall to the Central Fund [levy 2001], and Cotesworth's run-off followed HIH's liquidation [Cotesworth 2001]. A September 2002 abstract says Central Fund payments of £100m, "mainly in respect of 11 September claims", triggered the Fund's own reinsurance [LRI 2002], a policy that paid once calls on the Fund exceeded £100m in a year; its insurers refused, an arbitrator found in January 2005 that Swiss Re could [arbitration 2005], and the insurers settled for £152m in all [AR 2004]. So part of the 2002 peak is the attack's, but no source read splits the £465.5m between the attack and the losses of earlier years. Capacity rose to a record £12.3bn for 2002, "a 20 percent increase over the last two years", "in the wake of strong rises in the cost of insurance" [capacity 2002]. Syndicates fell from 108 in 2001 to 86 in early 2002, a fall "accelerated by 11 September" [syndicate counts 2002] (the Annual Reports count 112 underwriting the 2001 year of account and 93 the 2002, below); how many of those went into run-off isn't given.
- **2005 (Katrina, Rita, Wilma): no rise.** "Despite the large hurricane claims, we avoided any significant impact on the Central Fund" [AR 2005]. It paid £145.6m to insolvent corporate members in 2005, £131.1m in 2006 and £9.3m in 2007, nearly all to members it had paid in 2005 or before (Kite Dedicated Capital, formerly Goshawk, first paid in 2005; Shrewsbury; Cotesworth; Riverside Corporate Underwriters and Margent Capital Management, both in provisional liquidation by 2004). No member is named for the first time in 2006; the two first named in 2007, Euclidian (No 6) and SOC Corporate Member No. 3, received £1.7m and £0.8m [AR 2004, AR 2005, AR 2006, AR 2007], and the reports don't say what broke them. Capacity rose 7% to £14.8bn for 2006, with £1.2bn of new money [AR 2005]. No count of syndicates put into run-off is given; run-off years as a whole reported a deficit of £3m in 2006 (2005: £325m) [AR 2006].
- **2017 (Harvey, Irma, Maria): no use.** Central Fund claims and provisions were nil in 2017, 2018 and 2019, with no payments to insolvent corporate members in any of them, and the Council gave no undertakings at its March 2018, 2019 or 2020 meetings [AR 2017, AR 2018, AR 2019]. The last payments before were £14m in 2016, to Ebury Underwriting and Hermanus Underwriting [AR 2017]. The 2017 year of account closed at the end of 2019 with a loss of £2,414m, and three syndicates did not close it [AR 2019]. Eight syndicates ceased trading at 31 December 2018 and seven at 31 December 2019 [AR 2018 market, AR 2019], during Lloyd's review of its poorest performers, which required plans from "perennially poor performers" and in which "several syndicates exited or severely curbed their risk appetites in poor-performing lines" [AR 2018 review, AR 2019]; the reports don't say which exits the 2017 losses caused. Capacity was £30.5bn for 2017 and £32.3bn for 2018, by trade-press headlines only [Insider 2017, Insider 2018].
- **2022 (Ian): no use.** Unutilised undertakings were nil at the end of 2022 (2021: nil), and the Council gave none at its March 2023 or March 2024 meetings, with "no undertakings from previous years" [AR 2022, AR 2023]; nor any supporting commitment in 2024 [AR 2024]. The 2022 year of account closed at the end of 2024 with a profit of £4,933m, and the only years left open after it were 2018, 2020 and 2021 years of five syndicates [AR 2024], so no syndicate left its 2022 year open. Capacity for 2023 rose about 21%, to at least £47.9bn, by a trade-press headline and snippet only [Insurer 2023]. No list of syndicates ceasing to trade after 2022 was read.

In the three natural-catastrophe years after corporate capital came to Lloyd's (2005, 2017, 2022), Central Fund use didn't rise in the catastrophe year or the two after it, and in every year with a figure capacity rose for the next year. The one rise, in 2001–02, followed a man-made event, began before it, and the sources read don't separate its causes.

*Evidence note.* Read from the PDFs' extracted text, by searching for *insolvent*, *undertakings*, *Central Fund claims*, *ceased trading*, *run-off* and *capacity* and reading the matching passages and tables in full: the Lloyd's Annual Reports for 2004 (the Central Fund's cash flows by year), 2005, 2006, 2007, 2017 (Society Report), 2018 (Society Report, Market Results and Business Review), 2019, 2022, 2023 and 2024. Read only as a fetch tool's extract, with the passages quoted: Insurance Journal on 2002 capacity (13 December 2001) and on the Central Fund arbitration (26 January 2005), Insurance Times on the Central Fund levy and the estimate of unpaid losses (30 August 2001), Robert Hiscox's account in Insurance Times (23 August 2001), the visible abstract of a paywalled *Liability Risk and Insurance* item (September 2002), HMRC's Lloyd's Manual LLM1020, and the House of Lords debate of 9 July 1993 (which gives no figures). Seen only as headlines and search snippets, not read: Insurance Insider on capacity for 2017 and 2018, and The Insurer on 2023 capacity (paywalled). Not reached: Lloyd's Annual Reports before 2004 (none found online), an S&P Global report on the 2018–19 exits (refused), and any count of syndicates put into run-off per year. These gaps fall most on 1992 and on run-off counts, so they leave the run-off side of every year unknown rather than biased one way. Where the sources disagreed with recall: recall expected a fall in capacity after a major catastrophe; in every year with a figure it rose.

Sources: Lloyd's Annual Report [2006](https://assets.lloyds.com/media/d91cae4e-6714-42f0-a529-c8a098becf20/AR2006.pdf), [2007](https://assets.lloyds.com/media/16baf812-038a-43ea-b154-cbff9a34b224/AR2007final_LloydsAnnualReport2007.pdf), [2017 Society Report](https://assets.lloyds.com/assets/pdf-annual-report-2017-ar2017-04-society-report/1/pdf-annual-report-2017-AR2017_04_Society_Report.pdf), [2018 Society Report](https://assets.lloyds.com/assets/pdf-annual-report-2018-annual-report-society-report/1/pdf-annual-report-2018-Annual-Report-Society-Report.pdf), [2018 market](https://assets.lloyds.com/assets/pdf-annual-report-2018-annual-report-market-results/1/pdf-annual-report-2018-Annual-Report-Market-Results.pdf), [2018 review](https://assets.lloyds.com/assets/pdf-annual-report-2018-business-review/1/pdf-annual-report-2018-Business-Review.pdf), [2019](https://assets.lloyds.com/media/f51010a5-bebe-4ab1-a0a7-b66b1d1f56ee/annualreport_2019_full_v41.1383287c4587.pdf), [2022](https://assets.lloyds.com/media/5070d2bd-3819-4e31-b1e3-c67c656e5eb8/Lloyds-Annual-Report_2022.pdf), [2023](https://assets.lloyds.com/media/3bda2895-4700-47fc-9117-515a62ee36ed/Lloyd's%20Annual%20Report%202023.pdf); [levy 2001](https://www.insurancetimes.co.uk/lloyds-calls-for-more-cashflow-from-members/1352612.article); [Hiscox 2001](https://www.insurancetimes.co.uk/the-quest-for-capital/1352696.article); [capacity 2002](https://insurancejournal.com/news/international/2001/12/13/13321.htm); [LRI 2002](https://www.i-law.com/ilaw/doc/view.htm?id=44203); [arbitration 2005](https://www.insurancejournal.com/news/international/2005/01/26/50290.htm); [HMRC LLM1020](https://www.gov.uk/hmrc-internal-manuals/lloyds-manual/llm1020); [Insider 2017](https://www.insuranceinsider.com/article/2876fnf4db62x2rewow03/weaker-sterling-helps-lloyds-capacity-hit-30bn); [Insider 2018](https://www.insuranceinsider.com/article/2876qqm4zbchdckjq34lc/lloyds-capacity-grows-to-32-3bn-for-2018); [Insurer 2023](https://www.theinsurer.com/?p=6001).

**What the sources leave open.**

- *The unit.* The model's syndicate carries its own capital and goes into runoff when that capital reaches zero (the `cycle` emission's `insolvencies`, against `solvent_count`). At Lloyd's that event is split between two units: the member, which becomes insolvent, and the syndicate, which goes into run-off when its members cannot or will not back it, and only some run-offs follow insolvency. A corporate member can back several syndicates and a syndicate has many members. A "dedicated" corporate member backing one syndicate is closest to the model's syndicate, but the sources don't say which of the insolvent members were dedicated, or how many syndicates their failure put into run-off.
- *The year.* The notes list members by the year the Central Fund *paid*, not the year they became insolvent or the year of account whose losses broke them; payments to one member run over several years (Shrewsbury: £15.9m, £50m, £40m in 2003–05). A count per year of failure can't be read off them; the year a member is first named is the nearest the notes come (below).
- *The counts before 2003.* The Annual Reports for 1997–2002 were not found (they are not in Lloyd's archive, which starts at 2004), so the members supported before 2003 aren't named; nor is the number of syndicates put into run-off per year, which Lloyd's publishes nowhere the searches reached.
- *Major-cat years.* *By major-cat year* covers 1992, 2001, 2005, 2017 and 2022. Andrew (1992) has no source; no year has a count of syndicates put into run-off by its losses; the members first named in 2011–12 (*Insolvent corporate members by year first named*, below) follow the 2011 catastrophes, a year not read here, and the reports give no cause; and four post-1996 years, one of them man-made, are not a frequency.
- *1988–92.* The losses of that period fell on individual Names before corporate capital came to Lloyd's (recalled, not read here); they are Names' losses, not syndicate insolvencies, and were not researched.

**Evidence note.** Read in full, from the PDFs' extracted text: the Central Fund notes and the Society financial review of the Lloyd's Annual Reports for 2004 (note 13), 2005 (Central Fund claims and provisions, the undertakings note, the 2006 syndicate count, the chairman's statement on the hurricanes) and 2010 (the Central Fund review, note 19). The 2024 Annual Report was searched for *insolvent*, *undertakings* and *Central Fund claims*, and only the matching passages read. Read only as a fetch tool's extract, with the passages quoted: the Insurance Times article on the 2001 Central Fund depletion (23 May 2002), the Insurance Times timeline of Cotesworth (6 September 2001), the Insurance Journal article on syndicate numbers (28 March 2002), HMRC's Lloyd's Manual LLM1210, and Lloyd's capital structure page. Seen only as a headline and search snippet, not read: Insurance Insider's May 2003 report that corporate collapses had cost Lloyd's and its Central Fund reinsurers almost £600m (paywalled), and its reports on GoshawK Syndicate 102 and Alleghany Syndicate 376 as among the costliest failures to fall on the Central Fund. No academic study of Lloyd's syndicate failure or exit rates was found. Where the sources disagree with recall: the domain material had described the Central Fund as paying "claims an insolvent syndicate in runoff cannot meet"; the sources make the member the insolvent party, and §2 now follows them.

Sources: Lloyd's Annual Report [2004](https://assets.lloyds.com/media/6f034a07-1b1a-41d6-9ad7-1759a9e1e6d5/Lloyds%20AR%202004.pdf), [2005](https://assets.lloyds.com/media/33abb738-e804-4b26-884d-10f83c457869/AR_full_report_2005.pdf), [2010](https://assets.lloyds.com/media/20307eab-f9a3-435b-b7ea-d63c43113cdf/AR2010.pdf), [2024](https://assets.lloyds.com/media-651c0e64-c1d0-4f97-90f7-883c69fe2ef2/530f990a-cdf1-4f3c-b776-4908cba51966/Lloyd's-Annual-Report-2024.pdf); [Central Fund 2002](https://www.insurancetimes.co.uk/lloyds-under-fire-for-central-fund-depletion/1348637.article); [Cotesworth 2001](https://www.insurancetimes.co.uk/the-story-of-cotesworth/1352523.article); [syndicate counts 2002](https://insurancejournal.com/news/international/2002/03/28/16127.htm); [HMRC LLM1210](https://www.gov.uk/hmrc-internal-manuals/lloyds-manual/llm1210); [capital structure](https://www.lloyds.com/about-lloyds/investor-relations/capital-structure).

#### Insolvent corporate members by year first named

Each Annual Report from 2004 to 2016 analyses the Central Fund's payments under undertakings by member, naming a member paid more than £500,000 in the year and grouping the rest as "other corporate members" (the threshold is stated in AR 2004; from 2005 some smaller payments are named too). The undertakings are given each March, to "certain corporate members ... where they have unpaid cash calls and do not have the resources to meet those cash calls", sized on their cash needs over the next twelve months [AR 2010, AR 2011 outlooks]. So the year a member is first named is the first year its unpaid cash calls were met from the Central Fund. That is the nearest the reports come to a year of failure: they state none, and the losses that broke a member came earlier, from years of account still settling in run-off. Each row below takes the year from that year's own report (AR 2008's comparative column for 2007 is misaligned by one row).

| Year first named | Members first named (as the notes name them) | Syndicates that year, as the reports count them |
|---|---|---|
| 2003 | Blodget and Hazard; Cotesworth Capital; Crowe Corporate Capital; Crowe Dedicated; Duncanson & Holt Underwriters; Margent Capital Management; Newmarket Corporate Member; North American London Underwriters; Riverside Corporate Underwriters; Shrewsbury Underwriting Capital (Bermuda) and Shrewsbury Underwriting Capital; Standfast Corporate Underwriters (11) | 93 underwrote the 2002 year of account (112 the 2001) |
| 2004 | Dreason Underwriting; Grenville Underwriting I/II/III; Jago Capital; Winford Company (4) | 62 |
| 2005 | Kite Dedicated Capital (formerly Goshawk Dedicated (No 2)); MMO UK; SOC Corporate Member No. 1 (3) | 62 registered for 2006 |
| 2006 | none | 66 at 1 January 2007 |
| 2007 | Euclidian (No 6); SOC Corporate Member No. 3 (2) | 72 |
| 2008 | SCC at Lloyd's (1) | 80 |
| 2009, 2010 | none (payments only to members already named) | 84, 85 |
| 2011 | Flectat (1) | 88 |
| 2012 | ACAL Underwriting; Ebury Underwriting; Hermanus Underwriting (3) | 87 |
| 2013–2016 | none (the last payments, to Ebury and Hermanus, end in 2016) | 91, 94, 97, 99 |
| 2017–2023 | none: no payments and no undertakings outstanding | 95 (2017); 84, 80, 76, 75, 77, 78 "writing insurance and reinsurance" (2018–23) |

The syndicate counts are as each report states them, and the definition drifts (with or without syndicates set up to reinsure-to-close orphan years, special-purpose syndicates and run-off): AR 2015 gives both 97 and "84 syndicates managed by 59 managing agents" plus 13 special-purpose ones, and AR 2017 both 95 and 83 writing business.

- **The year of failure is stated for none.** The only dates the reports give are that Cotesworth, Margent, Newmarket and Riverside were "in provisional liquidation" by the 2004 report, and that Standfast Corporate Underwriters' parent "entered members voluntary liquidation in 2003" [AR 2004]. Cotesworth's parent failed in 2001 [Cotesworth 2001]. The 2003 row is a floor, not a year of failure: by the end of 2004 the Central Fund had paid £833m under undertakings, £191m of it in 2003 and £137m in 2004 [AR 2004], so about £0.5bn had been paid before 2003 to members the reports read don't name, and several of the 2003 names were already being supported then.
- **Whether a member backed one syndicate is stated for none.** No note says how many syndicates a member backed. Two names carry "Dedicated" (Crowe Dedicated; Kite Dedicated Capital, formerly Goshawk Dedicated (No 2)), which suggests but doesn't state a member dedicated to one syndicate. The 2011–12 names give no sign either way; AR 2012 and AR 2013 note only that a Council member is a director of Flectat.
- **"Insolvent member" is the reports' label for a member given an undertaking**, not a finding of legal insolvency. Shrewsbury's two companies were given undertakings in 2007 and 2008, drew nothing, and had them released in March 2009 [AR 2007, AR 2009]; Standfast's parent's liquidation was a members' (solvent) one, its funds at Lloyd's drawn down and one shareholder declining to put in more [AR 2004].
- **A count, not a rate of the model's event.** After the cluster, from 2006 to 2023, the reports first name 7 members against about 1,500 syndicate-years (the counts above, summed): about 0.5% per syndicate-year, and 0.2–1% as the exact 95% Poisson interval on 7 events. It is a count of members newly supported per syndicate in the market, not of syndicates failing: the members aren't known to be dedicated, unnamed members are grouped as "other corporate members" (in 2006–11), and a member's failure needn't put any syndicate into run-off. Flectat is first named in 2011 and the 2012 three the year after, with the undertakings given in March 2011 and March 2012 [AR 2010, AR 2011 outlooks]; the reports don't give the cause, or say whether the 2011 catastrophes had a part. Whether this count can stand for the model's insolvencies per solvent syndicate turns on what a model syndicate's insolvency stands for (a member's failure, a syndicate's run-off, or both), which the design has not settled, so it is not stated here as an anchor.

**Evidence note (members by year).** Read in full, from the PDFs' extracted text: the Central Fund provision note (the table of paid undertakings by member, its comparative column, and the cumulative undertakings line) of every Lloyd's Annual Report from 2004 to 2017; the Central Fund paragraph of the Society review in the 2006, 2007, 2011 and 2012 reports; the outlooks of the 2010–2012 reports; and the related-party notes of the 2007, 2009, 2012 and 2013 reports where they name a member given undertakings. Searched for *insolvent*, *undertakings* and *provisional liquidation*, and only the matching passages read: the Annual Reports for 2018–2023 (each says no payments were made to insolvent corporate members and no undertakings given or outstanding). The syndicate counts were found by searching each report for a number followed by *syndicates* and reading the sentence. Not reached: the Annual Reports for 1997–2002, which are not in Lloyd's archive and were not found by search or in the Internet Archive's index of lloyds.com PDFs; the trade press on the 2011–12 members (a search for them found nothing). Where the sources disagree with recall: the issue expected the reports to say which insolvent members backed only one syndicate; none does.

Sources: Lloyd's Annual Report [2006](https://assets.lloyds.com/media/d91cae4e-6714-42f0-a529-c8a098becf20/AR2006.pdf), [2007](https://assets.lloyds.com/media/16baf812-038a-43ea-b154-cbff9a34b224/AR2007final_LloydsAnnualReport2007.pdf), [2008](https://assets.lloyds.com/media/f52d8578-a6c9-4886-bf8d-b7b4cc856a6c/AR2008_Lloyds_AR08_20090424.pdf), [2009](https://assets.lloyds.com/media/ec56dd5f-ed00-4624-ad63-f6a4a34c3c45/AR2009_AnnualReport_v3.pdf), [2011](https://assets.lloyds.com/media/154cd761-3196-4a06-9b2f-580e7d22b626/AR2011_Lloyds_2011_Annual_Report.pdf), [2012](https://assets.lloyds.com/media/e8be1260-6b2a-4531-9879-0ea48ebe92f6/AR2012_Annual_Report.pdf), [2013](https://assets.lloyds.com/media/81a760bd-2dd0-46d9-8644-b163b6a215a6/AR2013_2013%20Annual%20Report.pdf), [2014](https://assets.lloyds.com/media/406289ac-37bf-498d-ada3-c28f1b2a08d0/Lloyds%20AR%202014.pdf), [2015](https://assets.lloyds.com/media/77352402-2355-4d7a-ba75-258232064494/Lloyds%20AR%202015%20(1).pdf), [2016](https://assets.lloyds.com/media/b08e3c05-3e5e-4e79-89e7-fe30ca6eaf6c/Lloyds%20AR%202016%20(1).pdf), [2017](https://assets.lloyds.com/assets/pdf-annual-report-2017-ar2017-annual-report-2017/1/pdf-annual-report-2017-AR2017-Annual-Report-2017.pdf), [2018](https://assets.lloyds.com/assets/pdf-annual-report-2018-annual-report/1/pdf-annual-report-2018-Annual%20Report.pdf), [2019](https://assets.lloyds.com/media/f51010a5-bebe-4ab1-a0a7-b66b1d1f56ee/annualreport_2019_full_v41.1383287c4587.pdf), [2020](https://assets.lloyds.com/media/dd1c24e5-6ff0-42b5-9aab-eab29fa7f401/Lloyd's%20of%20London_AR_%20210701.pdf), [2021](https://assets.lloyds.com/media/81b1778b-e821-4424-b21e-26e0bf095f10/Lloyds_AR21_220323.pdf), [2022](https://assets.lloyds.com/media/5070d2bd-3819-4e31-b1e3-c67c656e5eb8/Lloyds-Annual-Report_2022.pdf), [2023](https://assets.lloyds.com/media/3bda2895-4700-47fc-9117-515a62ee36ed/Lloyd's%20Annual%20Report%202023.pdf); 2004, 2005 and 2010 as above.

### Validation-target metrics (with empirical ranges)
| Metric | Target range |
|---|---|
| Annual expected cat loss / TIV | 1–2% |
| Cat-loss-year std/mean | > 1 (heavy-tailed) |
| Premium / TIV (effective ROL) | 2–6% (direct property) |
| Attritional loss ratio | 20–30% (benign) / ~47% (richer base) |
| Long-run average combined ratio | 85–95% |
| Benign-year combined ratio | 50–70% |
| Cat-year combined ratio | 100–160% |
| Renewal retention rate | ~90–95% |

---

## 7. Modelling decision points (where a choice must be made)

Neutral list of the places where `rins`'s docs note a simplification or open question — i.e. genuine design forks for a redesign, stated without prescribing an answer:

- **Policy terms**: full-value (attachment 0, limit = SI) vs real layer mechanics + programmes/towers.
- **Panel size**: single-insurer vs multi-syndicate subscription panels (and lead/follow pricing modes).
- **Territories / perils**: single peril+territory vs multiple correlated zones and lines of business.
- **Cat event footprint**: whole-portfolio uniform damage vs geographic subset with a shared intensity field; per-occurrence severity correlation.
- **Cat tail shape**: heavy (α≈1.5, infinite variance, empirically faithful) vs softer (finite variance, estimator-stable).
- **Cat ELF**: anchored to a model vs experience-updated (the latter risks soft-market erosion).
- **Pricing emergence**: how much of the cycle (amplitude, memory, herding intensity, capacity response) emerges from agent reasoning vs is encoded as fixed response functions / coordinator broadcasts.
- **Credibility**: linear years-based ramp vs Bühlmann-Straub (information-content) credibility.
- **Capital lifecycle**: persistent capital with/without distributions; capital calls in loss years.
- **Entry/exit**: flat entry trigger vs rising capital supply curve; binary exit (synchronises unrealistically) vs continuous line-fraction reduction.
- **Investment income**: absent vs deterministic-scenario vs stochastic (AR(1)) — material to cycle period/amplitude.
- **Reserve development / IBNR**: immediate settlement vs 3-year account with development factors and RITC.
- **Reinstatement premiums**: absent vs modelled (within-year hardening + post-cat income).
- **Reinsurance**: omit / parametric net retention / reinsurer agents / exogenous price index.
- **Demand side**: inelastic full-SI purchase vs quantity adjustment (limits/deductibles/self-insurance), demand response to loss experience, experience rating.
- **Renewal timing**: calendar year-end expiry vs quarterly renewal seasonality with per-policy inception/expiry.
- **Expense/brokerage**: single expense ratio vs explicit brokerage cash flows, GWP vs NEP distinction.
- **Insolvency handling**: state flag + decline vs managed runoff + Central Fund.
- **Cat-model heterogeneity**: shared model vs per-syndicate model-parameter distribution (systemic-risk dimension).

---

## 8. Literature references (cited in rins docs)

- **Cabral et al. (2024)**, *Exploring the Dynamics of the Specialty Insurance Market Using a Novel Discrete Event Simulation Framework: A Lloyd's of London Case Study*, JASSS 27(2):7. — Directly analogous ABM-DES of Lloyd's.
- **Pearson et al. (arXiv:2307.05581)** — Lloyd's DES proof-of-concept; explicitly omits reinsurance (capital constraints + exposure limits as sole capacity mechanism).
- **Paulson & Staber (2021)**, *A simulation of the insurance industry: the problem of risk-model homogeneity*, JEIC. — Reinsurers as capital-bearing agents; finds reinsurance is simultaneously stabilising and a contagion channel; risk-model homogeneity as systemic fragility.
- **Venezian (1985)** and **Cummins & Outreville (1987)** — underwriting-cycle theory; investment-income / interest-rate channel as cycle co-driver.
- **Meier & Outreville (2006)** — reinsurance as an exogenous time-series price signal feeding primary loss ratios (AR(2)).
- **Lloyd's Minimum Standards MS3** (*Price and Rate Monitoring*, 2021; strengthened 2022) — AvT framework, technical-premium floors.
- **Lloyd's Franchise Guidelines** (Market Bulletin Y5375, 2022) — per-risk line, cat aggregate, tail-risk constraints.

---

*Sources: `rins/docs/market-mechanics.md`, `rins/docs/phenomena.md`, `rins/docs/calibration.md`. Implementation detail, code locations, canonical parameter values, and the project's own design critiques were deliberately excluded to keep this neutral and reusable.*
