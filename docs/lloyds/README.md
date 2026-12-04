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

**Insolvency / runoff** — at Lloyd's the insolvent party is a **member**, not a syndicate: a member that cannot meet its cash call is insolvent, and the **Central Fund** meets the valid claims it cannot, so insureds are paid. A syndicate that loses its backing is put into **run-off**: it stops writing new business but continues settling claims on its policies until they are discharged (§6 *Insolvency and capital calls*). The Fund is financed by yearly contributions from members, levied on gross written premium (§6 *Expense structure*).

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

Because both scale with capital, a post-cat capital drawdown tightens both **simultaneously** for the syndicate it struck — its capacity crunch and the subsequent price hardening are two consequences of the same depletion, reinforcing each other. The market's capacity need not fall: at Lloyd's, gross written premium rose in the year after every major-cat year from 2005 to 2022, and capital and reserves after all but one, 2016, falling 3.4% over 2017, the year of Harvey, Irma and Maria; stamp capacity rose 7% for 2006, with £1.2bn of new money (§6 *By major-cat year*).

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
- **Adverse development** (strengthening): additional capital charges after the event — a secondary, lagged shock (at Lloyd's after Katrina, in the reinsurance and energy classes in 2006, while the market as a whole released reserves: §5 #13).
- **Favourable development** (release): in benign years, releasing excess reserves inflates reported profit and masks deteriorating underwriting quality; when releases exhaust, the true CR steps up. No source read shows this setting off a hard market at Lloyd's with no new catastrophe (§5 #13).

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

The macro behaviours a first-principles model aims to reproduce *without hardcoding them*. Each row says what the sources read show of the phenomenon at Lloyd's, and what they leave unmeasured; three rows (#2, #9, #12) are not shown at Lloyd's, and the table has no row 7 (below). The evidence and sources for each row follow the table.

| # | Phenomenon | What it is / why it matters |
|---|---|---|
| 0 | **Risk Pooling (LLN)** | Aggregate attritional losses predictable (CV ~ 1/√N); cat losses do *not* compress with pool size (shared occurrence). Validates the loss architecture. The scaling is a property of independent and of shared draws (§4.2), not a market observation; what Lloyd's shows is the contrast in the whole market, its largest pool: its attritional loss ratio stays within 47.1–58.9% over 2016–2025, a spread over the mean of about 0.09, while its major claims ratio runs from 0.4% to 30.8% over 2005–2025, a spread over the mean of 0.78 (§6). |
| 1 | **Underwriting Cycle** | Multi-year oscillation of premium rates and underwriting results: soft (capital abundant, rates fall) → shock (catastrophe or reserve losses deplete capital) → hard (capacity scarce, rates rise, capital rebuilds) → capital entry → soft. At Lloyd's the combined ratio peaks in 2005, 2011, 2017 and 2020, each a major-cat year, and the renewal price change runs from +7.2% (2023) to −3.7% (2025) (§6). **Period:** no source read measures Lloyd's own. Studies of other markets give 4.1–5.1 years by line and 4.9 for the market in UK general insurance over 1980–1998, 4.7–8.2 years across OECD countries and 6–7 years in the US; and one study finds no evidence of a cycle in US underwriting results at all. The band of **5–10 years** peak-to-peak is carried from the original material, unsourced, so that P1 keeps its line. **Drivers** the sources show: capital depletion with capital slow to replace it (in US catastrophe reinsurance, a $10bn catastrophe raises prices by 19–40% and cuts the reinsurance bought by 5–16%, and prices more than doubled over 1992–94 and then fell), and lags in data and profit reporting. The other drivers carried from the original material (investment income §4.7, reserve development #13, reinstatement, demand elasticity, herding #3) are not sourced as cycle drivers here. |
| 2 | **Catastrophe-Amplified Capital Crisis** (not shown at Lloyd's) | Not shown at Lloyd's: the sources read show no cluster of insolvencies in or after the major-cat years (§6 *By major-cat year*). |
| 3 | **Broker-Syndicate Network Herding** | Followers on a slip take the lead's price and terms, and choose whom to follow by reputation: with a lesser-known lead, or one outside its specialism, a broker may not get the risk placed, and some underwriters won't write a slip without certain names on it. So prices cluster behind a credible lead by the subscription market's own rule, and a lead's error passes to its followers. Followers' practice varies (a *silent follow* accepts the lead's terms after its own assessment; a *blind follow*, without one, the market says it strongly opposes), and Lloyd's warned its market against "following the herd" in 2006. That herding amplified mispricing at Lloyd's is argued, of the 1980s and 1990s losses, not measured: no source read measures herding in Lloyd's prices, or which of information and error the lead passes on more. |
| 4 | **Specialist vs Generalist Divergence** | Specialists are more exposed to correlated shocks in their line: in the 1989 year of account, thirteen syndicates writing London-market excess-of-loss reinsurance carried 66.8% of the market's £2.06bn loss. That specialists outperform in stable periods is a market view, not a measurement: interviewees describe niche leads as outperforming the market, and warn that unspecialised syndicates may not survive a soft market. No source read measures the dispersion of performance by specialism. |
| 5 | **Relationship-Driven Placement Stickiness** | Placement at Lloyd's runs through broker–underwriter relationships held over years: Lloyd's 1992 Task Force saw them as a source of competitive advantage, a broker's or underwriter's damaged reputation can take many years to recover, brokers channel more business to leaders, and clients seek out a full-service lead even when its price is not the lowest. No source read measures how slowly market share adjusts, or a renewal-retention rate (§6). |
| 6 | **Counter-cyclical Capacity Supply** | After a catastrophe, capital enters: at Lloyd's capacity rose after every major-cat year from 2005 to 2022 (§6 *By major-cat year*), with £1.2bn of new money for 2006, new syndicates starting in 2006, and eleven launched in 2024. Entry takes time: a traditional syndicate takes 12–24 months to build, and before Lloyd's 2006 proposals for mid-year starts a new syndicate backed by private capital could start underwriting only on 1 January. Capacity does not exit after a catastrophe (§6). It leaves in a poor market by syndicates ceasing to trade: eight at the end of 2018 and seven at the end of 2019, during Lloyd's review of its poorest performers (§6). Supply rises with price: in US catastrophe reinsurance, losses that deplete reinsurers' capital raise prices and cut the quantity bought (#1). |
| 8 | **Geographic / Peril Accumulation Risk** | A single event strikes every syndicate holding exposure in the struck region at once, and an insured with many assets in one territory accumulates correlated ground-up loss: physical facts (§4.2), so diversification depends on *spread*, not size. At Lloyd's, accumulation also came through reinsurance: in the late 1980s Lloyd's carried 55% of the Piper Alpha loss and 31–36% of the 1987 and 1990 European storms and of Hurricane Hugo, against an estimated 15% of a major US storm in 1984, because the excess-of-loss spiral kept the risk inside the London market (#11). The pressure toward spreading is imposed as well as financial: Lloyd's sets cat aggregate limits and realistic disaster scenarios (§2), and its $60bn Gulf of Mexico scenario made syndicates adjust their exposure and reinsurance before Katrina, without which, Lloyd's says, its Katrina losses would have been greater. |
| 9 | **Experience Rating & Insured Risk Quality** (not shown at Lloyd's) | Pricing in the London market uses loss history: property per-risk reinsurance is experience-rated on the cedent's losses. That rating by loss history makes the insured pool self-select, pushing chronic loss-generators to specialist markets or out, is not shown at Lloyd's in any source read. |
| 10 | **Layer-Position Premium Gradient** | Premium falls for successively higher excess-of-loss layers, because fewer losses reach them. In the late-1980s spiral (#11) the gradient was wrong: claims recirculating in the market reached the upper layers far more often than their attachment implied, and those layers were "grossly underrated". No source read gives a rate on line by layer for Lloyd's business (§6 *Not sourced*). **Post-cat hardening by layer:** after Ian, at the mid-2023 renewals, lower-layer capacity "remained highly constrained" while overall capacity rebounded; no source read gives rate changes by layer. |
| 11 | **Reinsurance Contagion Cascade** | At Lloyd's, reinsurance contagion is the London Market Excess of Loss (LMX) spiral of the late 1980s and early 1990s. Syndicates and London companies reinsured each other's excess-of-loss accounts with low retentions, so a catastrophe's claims recirculated inside the market until some reinsurers' cover ran out: gross claims were inflated (Piper Alpha's are said to have reached about ten times the insured loss), and the loss concentrated on the reinsurers whose cover ran out first. Thirteen LMX syndicates carried 66.8% of the 1989 year's loss, and Chatset estimated £3.5bn of losses for 1989–92 on this kind of business. The channel the row first named, one reinsurer's insolvency stripping several primaries of recoveries at once, is not shown at Lloyd's in any source read. |
| 12 | **Pricing-Rule Evolution Under Selection Pressure** (not shown at Lloyd's) | Over long horizons, selection on survival would make the surviving pricing behaviour converge. No source read shows it at Lloyd's. The nearest is directed rather than emergent: Lloyd's 2018–19 review of its poorest performers, in which several syndicates exited or curbed their appetite in poor-performing lines (§6). |
| 13 | **Reserve Development / Adverse Loss Reserve** | Reserves develop after the loss year (3-year account). At Lloyd's the market as a whole released reserves on prior years in every year from 2005 to 2025. Adverse development shows within classes after a catastrophe: in 2006 the 2005 hurricanes' estimates rose, adding 3.8 points to the reinsurance class's combined ratio and 15.1 to energy's (a £111m deterioration), while the market's prior years made a surplus of £270m; by 2007 energy's estimates had stabilised into a surplus. Releases also shrink: 0.9% of net earned premium in 2019, against 3.9% in 2018, as syndicates strengthened casualty and Typhoon Jebi reserves. The 1988–92 losses came from asbestos and pollution claims on liability policies written from the 1940s to the late 1970s, together with that period's catastrophes. No source read shows releases running out and setting off a hard market with no new catastrophe. |
| 14 | **Cat-Model Homogeneity as Systemic Risk** | Shared catastrophe models misprice the same events in the same direction. Lloyd's says so of 2005: the hurricanes were "a harsh reminder ... that catastrophe models are only as good as the assumptions that lie behind them", and the models of the modelling companies and rating agencies, "primary drivers of behaviour in the reinsurance market", needed recalibration; in 2006 the market and its modelling advisers revisited their severity and frequency assumptions as the 2005 estimates rose (#13). No source read says how many syndicates used the same vendor model, or shows the same misjudgement for Andrew (1992), Harvey (2017) or Ida (2021). Distinct from behavioural herding (#3): independent agents arrive at the same *wrong* answer through shared structural assumptions. |

*Evidence note (#2).* The row follows §6 *Insolvency and capital calls*, *By major-cat year* and *Insolvent corporate members by year first named*, and their sources. Where the sources disagree with recall: recall placed the crisis at Lloyd's; the sources don't show it there.

*Evidence note (#0, #1, #3–#6, #8–#14).* Each row's sources, and how they were read:

- **#0** is computed here from §6's attritional loss ratios (2016–2025) and major claims ratios (2005–2025); the 1/√N scaling is the law of large numbers, not a measurement, and no source read tests it in pool size.
- **#1.** Read in full from the extracted text: the UK chapter of Siokis's City University thesis (2001), whose data are UK general insurance underwriting profits 1980–1998 (the chapter doesn't say whether Lloyd's is in them) [Siokis 2001]; the abstract and introduction of Boyer, Jacquier and Van Norden (2012), which finds no cycle in US underwriting performance and quotes Cummins and Outreville's (1987) OECD periods and the US's 6–7 years [Boyer 2012]; and the introduction and opening sections of Froot and O'Connell (1999), US catastrophe reinsurance brokered by Guy Carpenter, 1970–1994 [Froot 1999]. The Lloyd's combined ratios and price changes are §6's. Not reached: Cummins and Outreville (1987) and Lamm-Tennant and Weiss (1997) in full, and any study of Lloyd's own cycle period (none found).
- **#3.** Read from the extracted text: Long's thesis on the subscription system and on reputation (sections read in full) [Long 1997]; the Lloyd's Market Association's *Lead and Follow in the Lloyd's and London Market: Beyond the Binary* (2026), from 41 interviews and a survey of 60 insurers and brokers in late 2025, its sections on leader types and the role of the lead and its glossary [LMA 2026]. Read only as a fetch tool's extract, with the passages quoted: Pearson's 2019 summary of his work on Lloyd's 1980–2002, which links following a recognised lead's rate to herding as an argument, with no measurement [Pearson 2019]; and Insurance Journal's report of Lloyd's December 2006 report *Managing the Insurance Cycle* [Lloyd's 2006]. Not reached: Pearson's book (2022), whose repository copy refused the fetch, and the Lloyd's 2006 report itself.
- **#4.** Long's thesis, the losses at Lloyd's (the 1989 figure is Chatset's, as Long quotes it) [Long 1997]; the LMA report's leader types and its section on market structure [LMA 2026].
- **#5.** Long's thesis on Lloyd's external architecture and on reputation, quoting the 1992 Task Force Report [Long 1997]; the LMA report on full-service leads [LMA 2026].
- **#6.** The Lloyd's Annual Reports for 2005 (new money) and 2006 (new syndicates and the 1 January start), searched for *new syndicate*, *new entrant* and *new money* and the passages read; Howden Re 2025 (above) for 2024's launches; §6 for capacity and exits. Read only as a fetch tool's extract, with the passage quoted: Insurance Journal (4 February 2020), where the active underwriter of a syndicate-in-a-box gives the 12–24 months [SIAB 2020]. Not found: any source for a relationship ramp after entry.
- **#8.** Bain's working paper on the Lloyd's spirals, read in full [Bain 1999]; the Lloyd's Annual Report for 2005, the chairman's statement.
- **#9.** The IFoA–CAS working party paper on pricing property per-risk reinsurance (2017), from surveys of UK, US and European pricing practitioners, searched for *experience rating*, *Lloyd* and *adverse selection* [IFoA 2017]. Not found: any study of insured self-selection by loss history at Lloyd's or in the London market.
- **#10.** Bain's paper [Bain 1999]; Guy Carpenter's mid-2023 renewal release, read in full [GC 2023]. Seen only as a search snippet, not read: Gallagher Re's July 2023 *1st View*, which by the snippet says lower-attaching US catastrophe layers saw the greatest rate pressure (its site refused the fetch).
- **#11.** Bain's paper [Bain 1999]; Long's thesis, the losses at Lloyd's and the catastrophe reinsurance market [Long 1997]. Bain quotes the Walker Report (1992) and the Gooda Walker and Feltrim judgments, which were not read. Not found: any case of a reinsurer's insolvency stripping Lloyd's cedents of recoveries.
- **#12.** No source; §6 for the 2018–19 review.
- **#13.** The Lloyd's Annual Reports for 2006 (the reinsurance and energy classes and the market's prior-year surplus), 2007, 2008, 2009, 2019 and 2025, searched for *prior year* and the matching passages read; the run of releases is from AR 2006 (2005's surplus of £14m) and the counts in AR 2019 and AR 2025. Long's thesis on the losses at Lloyd's [Long 1997].
- **#14.** The Lloyd's Annual Report for 2005, the chairman's statement and the market commentary on reinsurance; AR 2006, the reinsurance class.

Where the sources disagree with recall: recall called the cycle the most robust stylised fact of property-cat reinsurance and put Lloyd's period at 5–10 years, where no source measures Lloyd's period and one finds no cycle in US data; it had capacity exit after a catastrophe, where at Lloyd's it entered, and post-catastrophe oligopolisation for entry to prevent, which §5 doesn't show (*Not a phenomenon here*, below); it named rates on line by layer that no source gives; it named reinsurance contagion as a reinsurer's insolvency, where the case at Lloyd's is the spiral; it placed adverse development after Katrina "through 2007–08" at the market level, where it shows in two classes in 2006 and the market released reserves every year; it read 1988–92 as releases running out with no new catastrophe, where the losses were old liability claims together with catastrophes; and it gave Andrew, Harvey and Ida as cases of shared model error, where the source read speaks of 2005.

Sources: [Siokis 2001](https://openaccess.city.ac.uk/id/eprint/8400/); [Boyer 2012](https://people.bu.edu/jacquier/papers/cycles-JRI-Nov2012.pdf) (*Journal of Risk and Insurance* 79(4)); [Froot 1999](https://www.nber.org/chapters/c7951) (*The Financing of Catastrophe Risk*, NBER); [Long 1997](https://openaccess.city.ac.uk/id/eprint/20858/); [LMA 2026](https://lmalloyds.com/wp-content/uploads/2026/02/LMA-Lead-and-Follow-in-the-Lloyds-and-London-Market.pdf); [Pearson 2019](https://ehs.org.uk/delusions-of-competence-the-near-death-of-lloyds-of-london-1980-2002/); [Lloyd's 2006](https://www.insurancejournal.com/news/international/2006/12/07/74779.htm); [SIAB 2020](https://www.insurancejournal.com/news/international/2020/02/04/557243.htm); [Bain 1999](https://www.gla.ac.uk/media/Media_219037_smxx.pdf) (working paper; published as "Insurance Spirals and the London Market", *Geneva Papers on Risk and Insurance* 24(2), 1999); [IFoA 2017](https://www.actuaries.org.uk/system/files/field/document/IFoA-CAS%20Intl%20Pricing%20Research%20GIRO%20WP%202017-08-Property%20Per%20Risk%20%28reprint%29_0.pdf); [GC 2023](https://www.guycarp.com/content/dam/guycarp-rebrand/pdf/pressreleases/2023_July_Press_release_renewals_revised__final.pdf); the Lloyd's Annual Reports as listed in §6.

**Not a phenomenon here: concentration rising after a catastrophe.** The table has no row 7. Concentration (the share of capacity held by the largest syndicates or managing agents) is not shown to rise after a major catastrophe at Lloyd's and then erode as new capacity enters; in the one catastrophe year with a series on both sides, it fell.

- **2022 (Ian): the largest syndicates' share fell.** The fifteen largest syndicates held 53% of stamp capacity for 2021, 51% for 2022, 50% for 2023 and 47% for 2024, while total capacity grew from £37bn to £40bn, £49bn and £53bn [Howden Re 2024]. The ten largest held 39% for 2023, 36% for 2024 and 37% for 2025 (total £49bn, £53bn, £56bn); for 2025 the capacity of syndicates under £100m grew 22%, of those from £100m to £800m 14%, and of those over £800m 2%, and 2024 saw eleven new syndicates launched (2023: three) [Howden Re 2025]. New capacity entered after the catastrophe, and it went mostly to the smaller syndicates, not the largest.
- **2017 (Harvey, Irma, Maria): no change visible.** The ten largest syndicates held 42% of capacity in 2015 [Aon 2015] and 42% in 2019 [Aon 2019], the 2019 figure including AXIS's acquisition of Novae; the ten largest managing agents held 49% in 2019 [Aon 2019]. No figure for 2017 or 2018 was read, so a rise and fall within those four years isn't ruled out.
- **1992 (Andrew): a rise over the whole loss period, with no erosion.** From 1990 to 1994 the number of syndicates fell from 386 to 179 while capacity stayed near £11bn (£11,070m, then £10,954m), and the syndicates over £100m doubled from 15 to 30 [Long 1997, from Chatset figures; the Membership Department's counts in the same thesis are 401 in 1990 and 167 in 1996]. Taking each size band at its lower bound, the syndicates over £100m held at least 8.7% of capacity in 1986 (£8,511m in all), at least 17.3% in 1990 and at least 39.4% in 1994 (computed here from the thesis's table, a floor, not a share it states). Long attributes the fall in numbers to "the loss experience of Lloyd's over the same period", and reads the flat capacity as the syndicates still trading having grown "either through merger or through raising new capital". So the rise runs from 1986 through the 1988–92 losses, of which no source read separates Andrew's share (§6 *By major-cat year*), and it didn't erode: the count went on falling, to 62 syndicates by 2004–06 (§6 *Insolvent corporate members by year first named*).
- **2001, 2005 and 2011: no share read.** The counts in §6 *By major-cat year* show syndicates falling from 108 to 86 after 2001, from mergers and syndicates ceasing to trade, and rising after 2005 (62 for 2006, then 66, 72 and 80). Without the largest syndicates' share, neither count shows concentration moving one way or the other.
*Evidence note (concentration).* Read from the PDFs' extracted text: Robert Long's City University doctoral thesis *A structural analysis of Lloyd's of London* (1997), its section on syndicate numbers and the size distribution of syndicates (Figure 1.5, from Chatset) read in full and the rest searched for *concentration*, *largest*, *merger* and *consolidat*; Aon Benfield's *Lloyd's Update* of June 2015 (executive summary and capacity pages) and Aon's *Lloyd's Update: Redefining the Future* of September 2019 (capacity distribution pages), read in full; Howden Re's *Lloyd's of London Syndicate analysis* of June 2024 and June 2025, the capacity pages read in full and the shares checked against the rendered pages (Howden's capacity figures come from Insurance Insider's syndicate capacity report). The Lloyd's Annual Reports for 2004–2006 were searched for *largest*, *concentration* and *top ten*: they give no concentration figure, and by Aon's 2015 account Lloyd's had not published a total market capacity since 2008, so the shares from 2015 on are Aon's and Insurance Insider's estimates. Read only as a fetch tool's extract: Insurance Journal's *Lloyd's and its Syndicates 2015* (September 2015), which describes larger syndicates growing and consolidation by acquisition but gives no share. The series differ in measure (ten or fifteen largest syndicates, managing agents) and in estimator, so each is compared only with itself. Not reached: The Insurer's analysis *Lloyd's five largest managing agents account for 30% market share* (paywalled; its date unknown), the Aon updates for 2011–2013 and 2017–2018, any share for the years around 2001, 2005 and 2011, and any academic series of concentration ratios or Herfindahl indices for Lloyd's (none found). These gaps leave 2001, 2005, 2011 and 2017–18 unread rather than negative; they could hide a short rise, but the one window read on both sides of a catastrophe (2022) shows a fall. Where the sources disagree with recall: recall expected share to concentrate on the survivors after a catastrophe and erode later; after Ian it went the other way from the first year, and the one long rise (1986–94) came with the loss period as a whole and was not reversed.

Sources: [Long 1997](https://openaccess.city.ac.uk/id/eprint/20858/); [Aon 2015](https://www.actuarialpost.co.uk/downloads/cat_1/Aon_lloyds_update.pdf); [Aon 2019](https://www.actuarialpost.co.uk/downloads/cat_1/Aon-lloyds-update-redefining-the-future.pdf); [Howden Re 2024](https://image.comms.howdenre.com/lib/fe2911737364047b741c79/m/1/a4c2fca3-971c-4a25-8960-daa62cf92064.pdf); [Howden Re 2025](https://www.howdenre.com/sites/howdenre.howdenprod.com/files/2025-05/HowdenRe_lloyds_of_london_syndicate_analysis_june_2025.pdf); [Insurance Journal 2015](https://www.insurancejournal.com/magazines/mag-features/2015/09/07/380309.htm).

**Note on emergence vs encoding:** a phenomenon is only a genuine *test* of the model if it emerges from first-principles agent behaviour and can be checked against an independent empirical target. A phenomenon produced by a hardcoded response function (e.g. a fixed capacity price uplift, designer-set cycle amplitude bounds, a fixed herding weight, a fixed pricing memory) is tautologically consistent with its parameters and cannot falsify the assumptions baked into it. The redesign decision of *which* behaviours to let emerge vs encode determines what the model can actually validate.

---

## 6. Calibration anchors (real-world reference numbers)

Anchors for a US-Atlantic-wind / Lloyd's-specialty scope. The market's own figures come from the Lloyd's Annual Reports (the market results and pro forma financial statements: the whole Lloyd's market, every class, net of reinsurance, as a percentage of net earned premium unless stated). Physical inputs Lloyd's writes against (hurricane frequency and damage) come from NOAA and the literature. Each figure names its source; a figure no source read supports is listed under *Not sourced* and is not an anchor. Treat a simulation's parameter values as one prior calibration, not domain truth.

### Peril frequency (US Atlantic hurricane)
- **Mainland US hurricane strikes, 1901–2024: 213, about 1.7 a year; major (Category 3–5): 72, about 0.6 a year** [NHC decades]. NOAA notes that counts before 1901 are underestimated, "because of the sparsely populated U.S. coastline".
- **US billion-dollar tropical cyclones, 1980–2024: 67, about 1.5 a year** [NCEI 2025]. The costs are total direct losses, insured and uninsured, CPI-adjusted to 2024, not insured losses. Of the 67, 37 cost more than $5bn (0.8 a year), 27 more than $10bn (0.6 a year) and 19 more than $20bn (0.4 a year) (counted from NCEI's event file).
- **Global insured natural-catastrophe losses: USD 137bn in 2024** [sigma 1/2025], above USD 100bn "for the fifth consecutive year" [Swiss Re 2024]. Hurricanes Helene and Milton together: insured losses "below USD 50 billion", a preliminary estimate [Swiss Re 2024]. At Lloyd's, 2024's major claims, among them Milton, Helene and Beryl and the Baltimore bridge collapse, came to £3,169m net of reinsurance [AR 2024].

### Peril severity
- **The tail of US hurricane damage is heavy, and its shape is poorly pinned down.** A generalised Pareto fit to the damage of individual storms (1925–1995, normalised for changes in societal vulnerability, in 1995 US$, above a $6bn threshold) gives shape ξ = 0.512 (standard error 0.341), 95% profile-likelihood interval 0.059 < ξ < 1.569, and rejects ξ = 0 (P ≈ 0.018) [Katz EVA]. As a Pareto tail index α = 1/ξ that is about 2.0, with an interval from about 0.6 to 17. It is economic damage, not insured loss, from one dataset.
- Modelling tension: a heavy tail (α below 2) gives infinite variance, which destabilises estimators that average past losses; a softer tail (α ≈ 3) buys finite variance at the cost of understating the tail. The interval above admits both, so this is a **decision point**, not a settled value.

### Attritional loss ratio (Lloyd's market, every class)
- **Lloyd's attritional loss ratio** (accident year, excluding major claims): 53.3% (2016), 58.9% (2017), 57.6% (2018), 57.3% (2019), 51.9% (2020), 48.9% (2021), 48.4% (2022), 48.3% (2023), 47.1% (2024), 47.9% (2025) [AR 2017, AR 2018, AR 2019, AR 2024, AR 2025]. It is the whole market's ratio across every class, not the property class's, and it excludes major claims in every year, so it is the same quantity in a year with catastrophes and a year without.

### Pricing
- **Lloyd's price change on renewal business**, the whole market: about +3% in 2018 [AR 2018], +7.2% in 2023 [AR 2023], +0.3% in 2024 and −3.7% in 2025 [AR 2025]. No source read gives a rate on line, for the market or for a class.

### Combined ratios (Lloyd's actuals)
- **2024: 86.9%** = attritional 47.1% + major claims 7.8% + acquisition expense 22.6% + administrative expense 11.8% − prior-year releases 2.4% [AR 2024]. **2025: 87.6%** (attritional 47.9%, major claims 5.8%, expense 35.6%, prior-year releases 1.7%) [AR 2025].
- Reinsurance – Property, 2024: 75.2%, with prior-year releases of 8.6% [AR 2024].
- Lloyd's forecast for 2026, "based on market submissions": a combined ratio of 90% to 95% [AR 2025].
- **Year by year, 2005–2025** (the table below): a mean of 94.5%, from 83.1% (2006) to 114.0% (2017). The ten-year means run from 90.1% (2006–15) to 99.2% (2011–20); the first, 2005–14, is 92.2%, and the last, 2016–25, 97.3%.

**Major claims and major-cat years.** Lloyd's *major claims* "encompass both natural and non-natural catastrophe losses": the loss codes the market reports that come, in aggregate, to more than £20m net of reinsurance; the *major claims ratio* is their sum over net earned premium [AR 2024 glossary]. Lloyd's judges a year's major claims against its ten-year average: "a major claims ratio of 5.8% (2024: 7.8%), below the 10 year average of 10.4%" [AR 2025]. It states no threshold for a major-catastrophe year, so the definition here is the line Lloyd's itself draws: **a major-cat year is a year whose major claims ratio is above the ten-year average its own Annual Report states** (for 2005–2009, whose reports read state none, the 2010 report's 10.4%). That makes ten of the twenty-one years 2005–2025 major-cat years. Two caveats: major claims include man-made events (COVID-19 was 13.3 points of 2020's 23.0% [AR 2020, AR 2024]; without it 2020 would fall below its line), and 2016 is the closest call (9.1% against its report's 8.7%).

| Year | Combined ratio | Major claims ratio | Its report's ten-year average | Major-cat year | Gross written premium (£m) | Capital and reserves (£m) |
|---|---|---|---|---|---|---|
| 2005 | 111.8% | 30.8% | (10.4%) | yes (Katrina, Rita, Wilma) | 14,982 | 10,491 |
| 2006 | 83.1% | 0.4% | (10.4%) | | 16,414 | 12,836 |
| 2007 | 84.0% | 3.8% | (10.4%) | | 16,366 | 13,449 |
| 2008 | 91.3% | 12.7% | (10.4%) | yes (Ike, Gustav) | 17,985 | 14,182 |
| 2009 | 86.1% | 2.1% | (10.4%) | | 21,973 | 18,163 |
| 2010 | 93.3% | 12.7% | 10.4% | yes (Chile and New Zealand earthquakes, Deepwater Horizon) | 22,425 | 18,191 |
| 2011 | 106.8% | 25.5% | 10.3% | yes (Tohoku, Christchurch, Thailand floods) | 23,337 | 18,216 |
| 2012 | 91.1% | 9.7% | 11.0% | | 25,173 | 19,300 |
| 2013 | 86.8% | 4.4% | | | 25,615 | 20,386 |
| 2014 | 88.1% | 3.4% | 11.3% | | 25,283 | 22,586 |
| 2015 | 90.0% | 3.5% | | | 26,690 | 24,216 |
| 2016 | 97.9% | 9.1% | 8.7% | yes (just) | 29,862 | 27,714 |
| 2017 | 114.0% | 18.5% | 10.2% | yes (Harvey, Irma, Maria) | 33,591 | 26,767 |
| 2018 | 104.5% | 11.6% | 10.2% | yes (Michael, Florence) | 35,527 | 27,428 |
| 2019 | 102.1% | 7.0% | 10.2% | | 35,905 | 29,844 |
| 2020 | 110.3% | 23.0% | 10.5% | yes (COVID-19 13.3 points) | 35,466 | 33,146 |
| 2021 | 93.5% | 11.2% | 10.2% | yes (Ida, Winter Storm Uri, European floods) | 39,216 | 35,757 |
| 2022 | 91.9% | 12.7% | 9.4% | yes (Ian, Russia–Ukraine) | 46,705 | 39,602 |
| 2023 | 84.0% | 3.5% | 10.5% | | 52,149 | 44,665 |
| 2024 | 86.9% | 7.8% | 10.6% | | 55,546 | 46,851 |
| 2025 | 87.6% | 5.8% | 10.4% | | 57,870 | 49,527 |

Each row is from the five-year summary and the major-claims table of a report covering it: AR 2009 (2005–09), AR 2014 (2010–14), AR 2019 (2015–19), AR 2024 (2020–24) and AR 2025 (2025); the ten-year averages from each year's own report (AR 2010–2012, 2014, 2016–2025); the events named from the same reports. A blank average is a report not read. Premium and capital for 2010–14 are as AR 2014 restates them, and 2023's capital as AR 2024 restates it.

- **Split by that definition**, the combined ratio of the ten major-cat years runs from 91.3% to 114.0% (mean 101.5%), and of the other eleven from 83.1% to 102.1% (mean 88.2%). Every year has some major claims (the least, 0.4%, in 2006), so no year at Lloyd's is free of catastrophe loss.

### Catastrophe-loss variability
- **The spread of the year's major claims over its mean**, every year counted: 0.78 for the major claims ratio over 2005–2025 (mean 10.4%), from the table above; 0.63 for Lloyd's major losses (net ultimate claims, indexed for inflation) over 2009–2025, and 1.26 over 1995–2009 [AR 2024, AR 2025, AR 2009]. The 1995–2009 series includes 2001's £3,227m (the World Trade Center) and 2005's £3,985m, both in 2009 pounds; the ratio depends on the window, not only on the market. Lloyd's reports its major claims for every year, so the statistic is taken over every year, not over catastrophe years alone.

### Expense structure
- **Expense ratio: 34.4% in 2024** (acquisition 22.6%, administrative 11.8%) and 35.6% in 2025 [AR 2024, AR 2025].
- **Lloyd's levies, 2024:** members' subscriptions of £208m and Central Fund income of £212m [AR 2024, note 10], each about 0.4% of the market's gross written premium of £55,546m (0.37% and 0.38%, by division). The standard Central Fund contribution rate was 0.5% in 2012 [AR 2012].

### Capital / solvency
- **A member's capital, its Economic Capital Assessment (ECA), is its SCR "to ultimate" plus an uplift of 35%** [AR 2024].
- **Risk appetite: 140% of the market-wide SCR, and 200% of the central SCR.** Actual: market-wide 205% at the end of 2024 and 200% at the end of 2025; central 435% and 496% [AR 2024, AR 2025].
- **Return on investment: 4.7% in 2024 and 5.6% in 2025** [AR 2024, AR 2025].

### Not sourced

No source read supports these figures, carried from the original material; they are not anchors, and a design that uses one makes a choice, not a calibration.

- A market-loss-event rate of about 0.5 a year (a modelling choice, not a measurement), and a band of 0.3–0.6 a year for events above a $5bn insured industry loss (NCEI's counts, above, are of total, not insured, losses).
- Hurricane deductibles of 1–5% of TIV on coastal property. The one source found gives that range for US homeowners policies [III], another market's terms; none read gives the deductibles on the property Lloyd's writes.
- Per-syndicate capital impact in a major event of 2–20% for large syndicates.
- Attritional claim frequency of about 0.2 a year per large commercial insured, and LogNormal severity with σ ≈ 1.
- Rates on line: 1–5% for US commercial property direct (3–8% in a hard market), 2–4% for a Lloyd's direct property specialist before Ian and +30–60% after, and layered rates of 15–30% (working), 5–15% (first excess) and 1–8% (upper).
- A cost-of-capital loading of about 5% (primary) to 30% (upper and catastrophe layers).
- A minimum of Funds at Lloyd's of 40% of stamp capacity: the capital rules read set a member's capital by its ECA (above) and state no such floor.
- Annual expected catastrophe loss of 1–2% of TIV, premium of 2–6% of TIV, and renewal retention of about 90–95% (the *Validation-target metrics* below).

*Evidence note (anchors above).* Read from the PDFs' extracted text, by searching for *major claims*, *attritional*, *combined ratio*, *five year summary*, *ten year average*, *capital and reserves*, *solvency*, *investment* and *price* and reading the matching passages and tables in full: the Lloyd's Annual Reports for 2009, 2010, 2011, 2012, 2014, 2016, 2017, 2018, 2019, 2020, 2021, 2022, 2023, 2024 and 2025, and the 2024 report's glossary. Read in full from the extracted text: NHC's table of hurricanes striking the mainland US by decade, and Katz's tutorial on the peaks-over-threshold approach (its hurricane-damage example). Counted from NCEI's event file for 1980–2024 (the summary pages render no text to a fetch). Read only as a fetch tool's extract, with the passages quoted: Swiss Re's sigma 1/2025 page and its December 2024 press release, and the Insurance Information Institute's page on hurricane deductibles (US homeowners, so not carried as an anchor). Searched for and not found: a published renewal-retention or lapse rate for Lloyd's or the London market (Lloyd's Annual Reports give none; a broker study of UK commercial retention, Insurance Age, April 2024, is paywalled and is not Lloyd's business), any rate on line for Lloyd's property business, and a minimum of Funds at Lloyd's as a share of capacity (Lloyd's ECA guidance for 2025 and its members' capital page state none). Where the sources disagree with recall: recall puts the attritional loss ratio at 45–50% for commercial property, where Lloyd's reports 47–59% for the whole market over 2016–2025; a long-run combined ratio near 89%, bimodal at 75–84% and 110–120%, where Lloyd's 2005–2025 averages 94.5% and splits 83–102% against 91–114%; a GPD shape of 0.66–0.80, where the one fit read gives 0.51 with a far wider interval; the NCEI counts as insured losses, where they are total losses; Swiss Re as the source of separate insured figures for Helene and Milton, where it gives only their sum; and the spread of catastrophe loss over its mean as above 1, where Lloyd's major claims show that only over 1995–2009.

Sources: [AR 2009](https://assets.lloyds.com/media/ec56dd5f-ed00-4624-ad63-f6a4a34c3c45/AR2009_AnnualReport_v3.pdf), [AR 2014](https://assets.lloyds.com/media/406289ac-37bf-498d-ada3-c28f1b2a08d0/Lloyds%20AR%202014.pdf), [AR 2020](https://assets.lloyds.com/media/dd1c24e5-6ff0-42b5-9aab-eab29fa7f401/Lloyd's%20of%20London_AR_%20210701.pdf), [AR 2025](https://assets.lloyds.com/media-651c0e64-c1d0-4f97-90f7-883c69fe2ef2/42102f78-bc6d-40be-8d43-52ef92775992/2025%20Lloyd's%20Annual%20Report.pdf), and the other Annual Reports as listed under *Insolvency and capital calls* below; [NHC decades](https://www.nhc.noaa.gov/pdf/hurricaneStrikesByDecade.pdf); [NCEI 2025](https://www.ncei.noaa.gov/access/billions/) (event file `events-US-1980-2024.csv`); [sigma 1/2025](https://www.swissre.com/institute/research/sigma-research/sigma-2025-01-natural-catastrophes-trend.html); [Swiss Re 2024](https://www.swissre.com/press-release/Hurricanes-severe-thunderstorms-and-floods-drive-insured-losses-above-USD-100-billion-for-5th-consecutive-year-says-Swiss-Re-Institute/f8424512-e46b-4db7-a1b1-ad6034306352); [Katz EVA](https://projects.ral.ucar.edu/extremes/Extremes/eva2.pdf); [III](https://www.iii.org/article/background-on-hurricane-and-windstorm-deductibles).

### Insolvency and capital calls

**No usable frequency.** The sources read give no rate of syndicate insolvency that maps onto a model syndicate-year, and none is stated here as an anchor. What they do support:

- **Insolvency at Lloyd's is a member's, not a syndicate's.** A syndicate is an annual venture of its members; a loss year ends in a *cash call* on those members, and a member that cannot meet it is the insolvent party. The Central Fund then meets the valid claims that member cannot, through *undertakings* the Council gives each year "to certain corporate members to use the New Central Fund to discharge the liability of those members where they have unpaid cash calls and do not have the resources to meet those cash calls" [AR 2004, AR 2005]. Each member's capital "is not available for the liabilities of other members" [capital structure]. A syndicate that loses its backing is *put into run-off* (it stops underwriting and settles its liabilities), as Cotesworth's syndicates 535 and 1688 were in September 2001, after their parent HIH's liquidation and a search for new funding [Cotesworth 2001]. So the market's own record counts insolvent members and Central Fund drawdowns, not insolvent syndicates.
- **One cluster in the years read, then near zero.** The Central Fund paid £39.9m of claims for insolvent members in 2001 and set aside £100m under undertakings to them [Central Fund 2002]; it paid £191m in 2003, £137m in 2004 and £146m in 2005 [AR 2004, AR 2005]; £35m in 2009 and £1m in 2010 [AR 2010]. The cumulative undertakings given reached £925m by the end of 2004, £1,142m by the end of 2005, and £1.2bn by the end of 2010, of which £0.4bn had come back as recoveries (net cost £0.8bn) [AR 2004, AR 2005, AR 2010]. In 2024 the Council gave no supporting commitment to a member in provisional liquidation and held no provision for one [AR 2024].
- **How many failed.** The Central Fund notes name each corporate member paid more than £500,000 in a year. Between 2003 and 2010 they name twenty-one (listed in full, with the later ones, under *Insolvent corporate members by year first named* below; among them Cotesworth Capital, Duncanson & Holt, Grenville Underwriting, Kite Dedicated Capital, formerly Goshawk Dedicated (No 2), Shrewsbury Underwriting Capital, Standfast and SOC Corporate Member No. 1), with smaller ones grouped as "other corporate members" [AR 2004, AR 2005, AR 2010]. The market they failed in had 139 syndicates in 1999, 108 in 2001 and 86 in early 2002, the fall from mergers and syndicates ceasing to trade, accelerated by 11 September [syndicate counts 2002]; 62 syndicates were registered for 2006 [AR 2005].
- **Major-cat years did not produce the cluster.** For 2005 (Katrina, Rita, Wilma): "Despite the large hurricane claims, we avoided any significant impact on the Central Fund" [AR 2005]; of the £146m paid in 2005, £76m went to Kite Dedicated Capital (formerly Goshawk), first listed that year, and most of the rest to members already listed for 2003–04. The cluster predates the 2005 hurricanes: payments to insolvent members had begun by 2001 [Central Fund 2002], and Cotesworth's run-off followed its parent HIH's liquidation, not a catastrophe [Cotesworth 2001]. The sources read don't say which year of account broke which member.

**By major-cat year.** For each year: the Central Fund's use, followed through the years its year of account stays open (a year of account closes at the end of its third year [AR 2022]), the capacity for the next year, and the syndicates put into run-off. Central Fund use is the one measure Lloyd's reports the same way in every year read. The years from 2005 are the major-cat years of *Combined ratios* above (a major claims ratio above its report's ten-year average); 1992 and 2001 come before that table. Capacity is given two ways for every year from 2005, both from the five-year summaries in that table: the market's gross written premium, and its capital and reserves at the year end; stamp capacity, where a figure was found, as well.

- **1992 (Andrew): missing.** No source reached gives the Central Fund's use, the syndicates put into run-off or a capacity figure for the years after Andrew. The one capacity figure is a recollection, eight years on, by a deputy chairman of 1993–95: the Council's July 1993 estimate of £5bn of capacity for 1994, "down from £9bn", ended at £11bn, £2bn of it corporate [Hiscox 2001]. That movement belongs to the 1988–92 Names crisis, and no source read separates Andrew's share of it. The liabilities of 1992 and earlier years were reinsured into Equitas [HMRC LLM1020], so the run-off syndicates of that period don't appear in the later reports read.
- **2001 (the World Trade Center, a man-made catastrophe): the one rise, with more than one cause.** The Central Fund paid £39.9m for insolvent members in 2001 and set aside £100m [Central Fund 2002], then £465.5m in respect of corporate members in 2002, the largest year in the reports read, and £191.1m in 2003 [AR 2004]. The 2001 and 2002 payments, about £0.5bn together, account for the payments before 2003 to members the reports don't name (*Insolvent corporate members by year first named*, below). The rise began before the attack: in August 2001 the trade press reported early estimates that £150m of losses would go unpaid by members and fall to the Central Fund [levy 2001], and Cotesworth's run-off followed HIH's liquidation [Cotesworth 2001]. A September 2002 abstract says Central Fund payments of £100m, "mainly in respect of 11 September claims", triggered the Fund's own reinsurance [LRI 2002], a policy that paid once calls on the Fund exceeded £100m in a year; its insurers refused, an arbitrator found in January 2005 that Swiss Re could [arbitration 2005], and the insurers settled for £152m in all [AR 2004]. So part of the 2002 peak is the attack's, but no source read splits the £465.5m between the attack and the losses of earlier years. Capacity rose to a record £12.3bn for 2002, "a 20 percent increase over the last two years", "in the wake of strong rises in the cost of insurance" [capacity 2002]. Syndicates fell from 108 in 2001 to 86 in early 2002, a fall "accelerated by 11 September" [syndicate counts 2002] (the Annual Reports count 112 underwriting the 2001 year of account and 93 the 2002, below); how many of those went into run-off isn't given.
- **2005 (Katrina, Rita, Wilma): no rise.** "Despite the large hurricane claims, we avoided any significant impact on the Central Fund" [AR 2005]. It paid £145.6m to insolvent corporate members in 2005, £131.1m in 2006 and £9.3m in 2007, nearly all to members it had paid in 2005 or before (Kite Dedicated Capital, formerly Goshawk, first paid in 2005; Shrewsbury; Cotesworth; Riverside Corporate Underwriters and Margent Capital Management, both in provisional liquidation by 2004). No member is named for the first time in 2006; the two first named in 2007, Euclidian (No 6) and SOC Corporate Member No. 3, received £1.7m and £0.8m [AR 2004, AR 2005, AR 2006, AR 2007], and the reports don't say what broke them. Capacity rose 7% to £14.8bn for 2006, with £1.2bn of new money [AR 2005]; gross written premium rose 9.6% in 2006 and capital and reserves 22.4% [AR 2009]. No count of syndicates put into run-off is given; run-off years as a whole reported a deficit of £3m in 2006 (2005: £325m) [AR 2006].
- **2008 (Ike, Gustav): a rise the year after, to a member already supported.** The Central Fund paid £15.6m to insolvent members in 2008 (2007: £9.3m), £35.1m in 2009 and £1.4m in 2010 [AR 2008, AR 2010]; £25.6m of 2009's went to Kite Dedicated Capital, first paid in 2005; one member, SCC at Lloyd's, was first named in 2008. Gross written premium rose 22.2% in 2009 and capital and reserves 28.1% [AR 2009].
- **2010 and 2011 (the Chile, New Zealand and Tohoku earthquakes, Deepwater Horizon, the Thailand floods): a small rise, to new members.** Payments were £1.4m in 2010, £16.9m in 2011, £20.1m in 2012, £20.9m in 2013 and £5.8m in 2014 [AR 2010, AR 2012, AR 2014], and four members were first named: Flectat in 2011, and ACAL Underwriting, Ebury Underwriting and Hermanus Underwriting in 2012 (*Insolvent corporate members by year first named*, below). The reports don't say what broke them. Gross written premium rose 4.1% in 2011 and 7.9% in 2012, and capital and reserves 0.1% and 6.0% [AR 2014].
- **2016 (just above its line): a small rise in the year, to members already supported.** The Fund paid £13.7m in 2016 (2015: nil), to Ebury and Hermanus, first named in 2012, and nothing from 2017 [AR 2016, AR 2017]. Gross written premium rose 12.5% in 2017; capital and reserves fell 3.4% over 2017, the year of Harvey, Irma and Maria [AR 2019].
- **2017 (Harvey, Irma, Maria): no use.** Central Fund claims and provisions were nil in 2017, 2018 and 2019, with no payments to insolvent corporate members in any of them, and the Council gave no undertakings at its March 2018, 2019 or 2020 meetings [AR 2017, AR 2018, AR 2019]. The last payments before were £14m in 2016, to Ebury Underwriting and Hermanus Underwriting [AR 2017]. The 2017 year of account closed at the end of 2019 with a loss of £2,414m, and three syndicates did not close it [AR 2019]. Eight syndicates ceased trading at 31 December 2018 and seven at 31 December 2019 [AR 2018 market, AR 2019], during Lloyd's review of its poorest performers, which required plans from "perennially poor performers" and in which "several syndicates exited or severely curbed their risk appetites in poor-performing lines" [AR 2018 review, AR 2019]; the reports don't say which exits the 2017 losses caused. Capacity was £30.5bn for 2017 and £32.3bn for 2018, by trade-press headlines only [Insider 2017, Insider 2018]; gross written premium rose 5.8% in 2018 and capital and reserves 2.5% [AR 2019].
- **2018 (Michael, Florence), 2020 (COVID-19 and the year's catastrophes) and 2021 (Ida, Winter Storm Uri, the European floods): no use.** No payments to insolvent members and no undertakings outstanding from 2017 to 2023, and no supporting commitment in 2024 or 2025 (*Insolvent corporate members by year first named*, below; [AR 2024, AR 2025]). Gross written premium rose 1.1% in 2019, 10.6% in 2021 and 19.1% in 2022, and capital and reserves 8.8%, 7.9% and 10.8% [AR 2019, AR 2024].
- **2022 (Ian): no use.** Unutilised undertakings were nil at the end of 2022 (2021: nil), and the Council gave none at its March 2023 or March 2024 meetings, with "no undertakings from previous years" [AR 2022, AR 2023]; nor any supporting commitment in 2024 [AR 2024]. The 2022 year of account closed at the end of 2024 with a profit of £4,933m, and the only years left open after it were 2018, 2020 and 2021 years of five syndicates [AR 2024], so no syndicate left its 2022 year open. Capacity for 2023 rose about 21%, to at least £47.9bn, by a trade-press headline and snippet only [Insurer 2023]; gross written premium rose 11.7% in 2023 and capital and reserves 12.8% [AR 2024]. No list of syndicates ceasing to trade after 2022 was read.

**Capacity after every major-cat year from 2005 to 2022 rose by gross written premium, and by capital and reserves in all but one.** The exception, 2016 to 2017, is 2017's own catastrophe losses. **Central Fund use rose three times, each time by little.** After 2008 it rose to £35m in 2009, to a member already supported. After 2010–11 it rose from £1m to £17–21m a year over 2011–13, with four members first named. In 2016 it rose from nil to £14m, to two of those four. All are small against the cluster of 2002–05 (£137–466m a year), and the reports give no cause for any. It did not rise in or after 2005, 2017, 2018, 2020, 2021 or 2022. The one large rise, in 2001–02, followed a man-made event, began before it, and the sources read don't separate its causes. Comparing the Fund's use in major-cat years and the two after each with the other years says little: those windows cover eighteen of the twenty-one years 2005–2025, and the three left (2014, 2015, 2025) saw £6m of use between them, against £410m in the eighteen, £277m of it in 2005–06 and nearly all of that to members supported since 2005 or before.

*Evidence note.* The bullets for 2008, 2010–11, 2016, 2018 and 2020–21, and the premium and capital figures for every year from 2005, come from the Central Fund notes read for *Insolvent corporate members by year first named* (below) and the five-year summaries read for *Combined ratios* (above). Read from the PDFs' extracted text, by searching for *insolvent*, *undertakings*, *Central Fund claims*, *ceased trading*, *run-off* and *capacity* and reading the matching passages and tables in full: the Lloyd's Annual Reports for 2004 (the Central Fund's cash flows by year), 2005, 2006, 2007, 2017 (Society Report), 2018 (Society Report, Market Results and Business Review), 2019, 2022, 2023 and 2024. Read only as a fetch tool's extract, with the passages quoted: Insurance Journal on 2002 capacity (13 December 2001) and on the Central Fund arbitration (26 January 2005), Insurance Times on the Central Fund levy and the estimate of unpaid losses (30 August 2001), Robert Hiscox's account in Insurance Times (23 August 2001), the visible abstract of a paywalled *Liability Risk and Insurance* item (September 2002), HMRC's Lloyd's Manual LLM1020, and the House of Lords debate of 9 July 1993 (which gives no figures). Seen only as headlines and search snippets, not read: Insurance Insider on capacity for 2017 and 2018, and The Insurer on 2023 capacity (paywalled). Not reached: Lloyd's Annual Reports before 2004 (none found online), an S&P Global report on the 2018–19 exits (refused), and any count of syndicates put into run-off per year. These gaps fall most on 1992 and on run-off counts, so they leave the run-off side of every year unknown rather than biased one way. Where the sources disagreed with recall: recall expected a fall in capacity after a major catastrophe; in every year with a figure it rose.

Sources: Lloyd's Annual Report [2006](https://assets.lloyds.com/media/d91cae4e-6714-42f0-a529-c8a098becf20/AR2006.pdf), [2007](https://assets.lloyds.com/media/16baf812-038a-43ea-b154-cbff9a34b224/AR2007final_LloydsAnnualReport2007.pdf), [2017 Society Report](https://assets.lloyds.com/assets/pdf-annual-report-2017-ar2017-04-society-report/1/pdf-annual-report-2017-AR2017_04_Society_Report.pdf), [2018 Society Report](https://assets.lloyds.com/assets/pdf-annual-report-2018-annual-report-society-report/1/pdf-annual-report-2018-Annual-Report-Society-Report.pdf), [2018 market](https://assets.lloyds.com/assets/pdf-annual-report-2018-annual-report-market-results/1/pdf-annual-report-2018-Annual-Report-Market-Results.pdf), [2018 review](https://assets.lloyds.com/assets/pdf-annual-report-2018-business-review/1/pdf-annual-report-2018-Business-Review.pdf), [2019](https://assets.lloyds.com/media/f51010a5-bebe-4ab1-a0a7-b66b1d1f56ee/annualreport_2019_full_v41.1383287c4587.pdf), [2022](https://assets.lloyds.com/media/5070d2bd-3819-4e31-b1e3-c67c656e5eb8/Lloyds-Annual-Report_2022.pdf), [2023](https://assets.lloyds.com/media/3bda2895-4700-47fc-9117-515a62ee36ed/Lloyd's%20Annual%20Report%202023.pdf); [levy 2001](https://www.insurancetimes.co.uk/lloyds-calls-for-more-cashflow-from-members/1352612.article); [Hiscox 2001](https://www.insurancetimes.co.uk/the-quest-for-capital/1352696.article); [capacity 2002](https://insurancejournal.com/news/international/2001/12/13/13321.htm); [LRI 2002](https://www.i-law.com/ilaw/doc/view.htm?id=44203); [arbitration 2005](https://www.insurancejournal.com/news/international/2005/01/26/50290.htm); [HMRC LLM1020](https://www.gov.uk/hmrc-internal-manuals/lloyds-manual/llm1020); [Insider 2017](https://www.insuranceinsider.com/article/2876fnf4db62x2rewow03/weaker-sterling-helps-lloyds-capacity-hit-30bn); [Insider 2018](https://www.insuranceinsider.com/article/2876qqm4zbchdckjq34lc/lloyds-capacity-grows-to-32-3bn-for-2018); [Insurer 2023](https://www.theinsurer.com/?p=6001).

**What the sources leave open.**

- *The unit.* The model's syndicate carries its own capital and goes into runoff when that capital reaches zero (the `cycle` emission's `insolvencies`, against `solvent_count`). At Lloyd's that event is split between two units: the member, which becomes insolvent, and the syndicate, which goes into run-off when its members cannot or will not back it, and only some run-offs follow insolvency. A corporate member can back several syndicates and a syndicate has many members. A "dedicated" corporate member backing one syndicate is closest to the model's syndicate, but the sources don't say which of the insolvent members were dedicated, or how many syndicates their failure put into run-off.
- *The year.* The notes list members by the year the Central Fund *paid*, not the year they became insolvent or the year of account whose losses broke them; payments to one member run over several years (Shrewsbury: £15.9m, £50m, £40m in 2003–05). A count per year of failure can't be read off them; the year a member is first named is the nearest the notes come (below).
- *The counts before 2003.* The Annual Reports for 1997–2002 were not found (they are not in Lloyd's archive, which starts at 2004), so the members supported before 2003 aren't named; nor is the number of syndicates put into run-off per year, which Lloyd's publishes nowhere the searches reached.
- *Major-cat years.* *By major-cat year* covers 1992, 2001 and the ten major-cat years of 2005–2022. Andrew (1992) has no source; no year has a count of syndicates put into run-off by its losses; the members first named in 2011–12 follow the 2010–11 catastrophes, but the reports give no cause; and Lloyd's states no threshold for a major-catastrophe year, so the line used (its own ten-year average) is the nearest it draws, not its definition. Stamp capacity, the measure the market plans against, was found only for some years and only in the trade press.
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

Each range is the span of what the source reports for the metric as named: the annual values for a ratio read year by year, the ten-year means for a long-run average, and the windows read for a spread. A row with no source keeps the figure carried from the original material, marked as unsourced, so that the hypothesis reading it still has a line; it is not an anchor.

| Metric | Target range | Source |
|---|---|---|
| Annual expected cat loss / TIV | 1–2% | **None.** Lloyd's reports no insured value, and no source read gives the ratio. Unsourced. |
| Cat-loss std/mean, over every year | 0.63–1.26 | Lloyd's major claims, every year counted: 0.78 for the major claims ratio over 2005–2025, 0.63 and 1.26 for indexed major losses over 2009–2025 and 1995–2009 [AR 2009, AR 2024, AR 2025] (*Catastrophe-loss variability*). |
| Premium / TIV (effective ROL) | 2–6% (direct property) | **None.** No rate on line for Lloyd's business was found (*Pricing*). Unsourced. |
| Attritional loss ratio | 47.1–58.9% of net earned premium | Lloyd's attritional loss ratio, 2016–2025, every class, excluding major claims (47.1% in 2024, 58.9% in 2017) [AR 2017–2025] (*Attritional loss ratio*). |
| Long-run average combined ratio | 90.1–99.2% | Lloyd's ten-year means over 2005–2025, from 90.1% (2006–15) to 99.2% (2011–20); the twenty-one-year mean is 94.5% [AR 2009, 2014, 2019, 2024, 2025] (*Combined ratios*). |
| Benign-year combined ratio | 83.1–102.1% | Lloyd's combined ratio in the eleven years of 2005–2025 that are not major-cat years (mean 88.2%) (*Combined ratios*). |
| Cat-year combined ratio | 91.3–114.0% | Lloyd's combined ratio in the ten major-cat years of 2005–2025 (mean 101.5%) (*Combined ratios*). |
| Renewal retention rate | ~90–95% | **None.** No renewal-retention or lapse rate for Lloyd's or the London market was found, either for insureds renewing at all or for renewing with the same syndicate. Unsourced. |

All of Lloyd's combined ratios include its expense ratio (34.4% in 2024), and a benign year at Lloyd's is one of below-average major claims, not one without catastrophes: every year has some.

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
