# rinsanity — Ubiquitous Language

The shared vocabulary of the `rinsanity` model. Definitions only — no design, no implementation. The domain's institutional terms (insured, asset, peril, occurrence, ground-up loss, layer, syndicate, panel, capital, …) are catalogued in [the domain material](./docs/lloyds/README.md) §1; this file holds the terms whose meaning is project-specific or has been deliberately sharpened, and flags ambiguities. The terms for the end state (end state, hypothesis, reading rule, reading, Due, register) are the Commons' ([*End states and hypotheses*](https://github.com/samthorold/commons/blob/main/CONTEXT.md#end-states-and-hypotheses)) and are not restated here.

## Language

**Diagnostic invariant**:
A check that the model's substrate is physically correct — e.g. the loss-settlement invariants, or risk pooling (aggregate attritional CV falling ~1/√N while the catastrophe component does not compress). An instrument reading that confirms the engine works, not a research finding.
_Avoid_: calling these "phenomena".

**Phenomenon**:
An emergent macro behaviour of the market that the model aims to reproduce *without hardcoding it* (the underwriting cycle, capital crises, herding, …). A research target, distinct from a diagnostic invariant.
_Avoid_: using "phenomenon" for substrate-correctness checks.

**Exploration**:
A part of the end state that reads what the model does where the sources show nothing at Lloyd's: a behaviour the model can produce, with no real-world target. Its reading says the behaviour is *shown* or *not shown* in the model, never that a target is supported.
_Avoid_: calling an exploration's reading support for a phenomenon, or counting it toward the end state.

**Cat process**:
The true, ground-truth generator of catastrophe occurrences (frequency, severity, zone correlation), owned by the substrate. No agent observes it directly.
_Avoid_: conflating with a syndicate's cat model.

**Cat model**:
A syndicate's *belief* about the cat process, used to compute its catastrophe ELF and its portfolio tail measure. An estimate of the cat process that may be systematically wrong.
_Avoid_: treating as ground truth.

**Tail sample**:
One draw of a syndicate's believed years — the catastrophe occurrences striking each zone under its own **cat model**, and the attritional strikes on each of the market's assets under its own view of them — held and reread rather than redrawn. Every model-anchored Monte-Carlo read consumes the same draws, and the draws are exposure-free, so one sample serves the syndicate's whole year: every band, every candidate line, and the book as it grows. It is what makes the **portfolio tail measure**'s trial count clear its own return period affordably, and it is what puts the syndicates competing for a band on the same simulated futures.
_Avoid_: reading it as a cache of *results* — the measure still responds to the book, the candidate and the treaty; what is reused is the believed world they are read against.

**Capital requirement**:
The capital a syndicate's book requires: Lloyd's uplift (1.35) × the syndicate's **buffer** × the book's 1-in-200 **net underwriting loss** under its own beliefs: catastrophe and attritional losses together, less the net premium the book carries. It is a **premium-risk** requirement: it carries no reserve, credit, market or operational risk. A syndicate writes only while its capital covers it, and distributes nothing that would take capital below it.
_Avoid_: reading it as Lloyd's ECA alone, which is the requirement at a buffer of 1 *and* over every risk, not premium risk alone; calling it a cat requirement.

**What the book needs**:
The larger of a syndicate's **capital requirement** and its largest net line over its line fraction, on its current book: the capital both of its writing limits need for it to renew what it carries. The floor below which it neither distributes nor releases.

**Release**:
Capital a syndicate returns to its providers at year-end because it holds more than its **release level** × what its book needs. Distinct from a **distribution**, which pays out a share of a year's result: a release returns capital whatever its origin, retained yield included.
_Avoid_: calling a release a distribution.

**Buffer**:
A syndicate's own multiple (≥ 1) on Lloyd's rule: how far above the regulatory line it insists on holding capital. A genome trait; the 1.35 under it is not.

**Opening book**:
A syndicate's target line on every risk in the market: the book its founding capital is sized against, which opens it with what that book needs under its writing limits (its capital requirement, or its largest line over its line fraction where that is more).

**Headroom**:
A syndicate's free exposure budget relative to its capital — how much more risk it can write before its **capital requirement** reaches its capital. The local state that drives its AvT multiplier.

**Genome**:
A syndicate's vector of selectable per-syndicate parameters (AvT responsiveness, share-appetite, herding susceptibility, hurdle rate, credibility `k`, payout rule, buffer, release level, reserving bias, cat-model parameters) on which market selection acts.

**Share-appetite**:
The target win-rate a syndicate's placement-feedback loop seeks: it lifts its AvT multiplier when it wins more than this share and cuts it when it wins less. A selectable genome trait — high appetite chases volume and runs soft, low appetite holds margin.

**Market yield**:
The exogenous, mean-reverting rate at which a syndicate's capital and premium float earn investment return. Macroeconomic and genuinely outside the market — a scenario input the market responds to, never something the market generates.
_Avoid_: treating it as a cycle-phase signal; nothing reads it to decide the market is hard or soft.

**Total-return signal**:
The profitability a syndicate acts on: its underwriting result **plus** its investment income. It is what distributions are released against; fresh capital reads the market's total return **in excess of the year's yield** off the supply curve, since capital earns the yield without underwriting. Each syndicate's own, computed from its own book and balance — never a market-wide broadcast.
_Avoid_: "return" unqualified when the underwriting result alone is meant.

**IBNR reserve**:
A syndicate's *estimate* of the outstanding liability on a claim that has occurred but not yet run off — the incurred-but-not-reported half of the claim, the near-term settled part being the other. A belief, not a fact: the substrate's true outstanding is the ground truth it develops toward.
_Avoid_: treating the booked reserve as the amount actually owed.

**Reserving bias**:
A syndicate's systematic fractional error in the IBNR reserve it books against its true outstanding liability. Negative is optimistic (under-reserved), positive conservative. The agent's estimation error, a genome trait selection acts on — never a property of the loss.
_Avoid_: calling favourable or adverse development itself a "bias"; the bias is the estimate, the development is the correction.

**Reserve development**:
The movement of a booked IBNR reserve toward the true ultimate as an underwriting year ages. Positive movement is **adverse development** (strengthening, a debit to capital); negative is **favourable development** (a release, a credit). It is the lagged capital impact of a loss that already happened.

**Three-year account**:
An underwriting year's open period: the year of occurrence plus two development years. Its result accumulates as it develops and cannot be distributed while it is open.

**RITC (reinsurance-to-close)**:
The close of an underwriting year at the end of its open period: the remaining estimate crystallises onto the true ultimate and the year's **final distribution** is released. An open year's profit is not distributable — RITC is what gates it.

**Treaty**:
An outward reinsurance contract: an **excess-of-loss layer on a primary's aggregate portfolio loss**, subscribed by a panel of reinsurers. Structurally the same layer-and-panel the substrate already owns, pointed at portfolio loss rather than an asset.
_Avoid_: treating reinsurance as a fixed net-retention fraction; a treaty is a layer with a finite-capital counterparty behind it.

**Reinsurer**:
A syndicate whose inwards risks are other syndicates' aggregate losses. Not a separate agent class — the same finite capital with its zero floor, portfolio tail measure, TP-style pricing, and insolvency-into-runoff lifecycle.

**Retention**:
The primary's attachment on its treaty — the aggregate loss it keeps before the treaty responds. Sized off its own current capital at renewal, ahead of the year's writing.

**Renewal retention**:
Of the **lines** written last year (one syndicate's share of one insured's band), the share the same syndicate writes again this year on the same band. A syndicate's own retention rate, pooled across the market. A shed band, a lost insured and a syndicate replaced on the panel all count against it.
_Avoid_: "retention" unqualified, which is the treaty attachment above; and reading it as the insured's renewal (whether the risk bought cover again, from anyone).

**Band renewal**:
Of the **lines** written last year, the share whose band (the same insured's same band) is bound again this year, by any syndicate: the demand side of **renewal retention**. Renewal retention over band renewal is the share of lines kept on renewed bands: the panel side.
_Avoid_: reading it as a count of bands; it is weighted by the lines each band carried, so the two parts multiply back to renewal retention.

**Gross / net**:
**Gross** is the loss the substrate actually debited a primary; **net** is what remains after reinsurance recoveries *actually received*. The regulatory exposure limits and the portfolio tail measure bind on **net**; the gross figure is tracked alongside, because net is only as good as the reinsurers standing behind it.
_Avoid_: a single blended figure — the distinction is what lets a reinsurer's failure reach its cedents.

**Retained shortfall**:
A recovery a primary was **due but never received**, because the reinsurer ran out of capital. It falls on the **ceding primary** — deliberately a different path from primary insolvency, where the **Central Fund** meets the shortfall. The retained shortfall is how a reinsurer's failure reaches its cedents.
_Avoid_: calling it a "default loss"; the reinsurer is not in breach, it is exhausted, and liability is several, not joint.

**Insolvency**:
A syndicate reaching the zero floor. A model syndicate stands for a Lloyd's syndicate together with the corporate member dedicated to it, so its insolvency is that member failing its cash call and the syndicate going into **runoff** at once. Runoff is for good, so a syndicate's insolvency happens once. Its **shortfall** — the claim shares it can no longer pay — goes to the **Central Fund**, not to the insured.
_Avoid_: reading a shortfall as a loss to the insured; only a dry Central Fund leaves one unpaid. And applying the term's Central Fund half to a reinsurer, which is not a Lloyd's member here.

**Release**:
What a syndicate in **runoff** would have been credited (investment income, a favourable reserve movement, a recovery, reinstatement premium) and cannot keep, because the zero floor is absorbing. It goes to the **Central Fund**.
_Avoid_: calling it a recovery of the fund's payments; it is paid whether or not the fund has paid that syndicate's shortfall.

**Central Fund levy**:
The yearly contribution every primary pays the Central Fund, a fixed rate on its gross written premium. A charge on capital, not an expense in the gross-to-net statement.

**Ceded premium**:
The reinsurance premium a primary pays out — an explicit deduction in the gross-to-net statement between gross written and net earned premium, never folded into a blended expense ratio.

**Net earned premium (NEP)**:
Gross written premium, reinstatement premiums included, less **ceded premium**: the denominator of every ratio Lloyd's reports. Expenses are not deducted from it.
_Avoid_: calling the premium a syndicate keeps after expenses (**premium net of expenses**) NEP.

**Premium net of expenses**:
The premium a syndicate keeps once the expenses come off what the insureds paid. Neither gross written premium nor NEP, from which expenses are not deducted.
_Avoid_: calling it gross premium.

**Combined ratio**:
The **loss ratio** (incurred losses net of reinsurance over **NEP**) plus the **expense ratio** (acquisition and management expenses over the same NEP). Below 1 is an underwriting profit.
_Avoid_: the loss ratio alone under this name.

**Cat-belief population**:
The market-level distribution a syndicate's *cat model* is drawn from, held separately from the general genome population so belief dispersion can be varied with every other trait pinned. It governs founders and entrants alike.
_Avoid_: folding it into the genome spread — that contaminates the experiment.

**Heterogeneity spread**:
The fractional dispersion of cat models across the population: how much syndicates disagree about the cat process. Zero is perfect homogeneity. It scatters belief at an unchanged population average — it is not a knob on how wrong the market is, only on how much it agrees with itself.

**Shared bias**:
The population's common offset of belief *from the true cat process*, signed so negative is optimistic (catastrophes believed rarer, smaller and lighter-tailed than they are). It is applied when a belief is **constructed**, never read at runtime — no agent ever observes the truth. It is what makes homogeneity dangerous rather than merely uniform: homogeneous-and-correct is harmless, homogeneous-and-biased is the systemic-risk condition.
_Avoid_: calling a single syndicate's model error a "shared bias"; the bias is a property of the population.

**Believed annual cat load**:
The expected catastrophe damage fraction per exposed asset per year *under a syndicate's own cat model* — frequency times the believed mean event damage. The one scalar the two knobs move: a shared bias `b` scales it by `(1 + b)³`, while the heterogeneity spread leaves its population average alone.

**Insured population**:
The market-level distribution the cohort of insureds is drawn from: the mean sum insured, the mean risk aversion, and the **population spread** that disperses them. The demand-side counterpart of the cat-belief population — held as its own market parameter so how much the *risks* differ can be varied with everything else pinned. Its draw runs on its own generator, so changing it changes the risks and nothing else about the world they are offered into.
_Avoid_: treating the insureds as a fixture of the market builder; the cohort's size is a fixture, what the risks *are* is a population draw.

**Population spread**:
The fractional half-width of the mean-preserving dispersion of the insured population, on each dimension an insured differs on: how big its asset is, how loss-prone that asset is, and how much it will pay. Zero is a market of carbon copies. Mean-preserving is the point — the spread scatters the population without moving its average, so the market attritional peril stays the population's mean hazard and the spread is a knob distinct from the calibration it disperses around.

**Loss-proneness**:
An asset's **own** propensity to attritional loss, as a multiple of the market attritional peril: `1.0` is exactly the population average, higher is a chronic loss-generator. Substrate truth on the same footing as the cat process — drawn at market construction, fixed for the asset's life, and read by nothing but the peril that strikes the asset. No agent sees it; the **loss record** is its observable trace, and inferring one from the other is what experience rating (#9) is.
_Avoid_: reading it as a "quality" score pricing may consult; the moment an agent can read it, experience rating has nothing left to discover.

**Band-shedding**:
An insured dropping the worst value-for-money band from its tower while continuing to buy the rest — the ordinary response to a price it cannot afford, and the one a surcharged risk makes long before it declines outright. Distinct from a **decline**, which is buying nothing at all; a reading taken off declines alone is blind to it.
_Avoid_: calling band-shedding an "exit" — the risk is still in the market, just carrying more of its own loss.

**Selection gap**:
The difference between the burning cost of the pool an **unrated** market takes on and the pool the **rated** market takes on, at the same seed and the same population. The effect size the #9 exploration is read on. Positive is rating leaving the worse risks behind. Because both arms see the same risks, none of it can be heterogeneity.
_Avoid_: reading a rated pool's burning cost on its own as self-selection; without the control arm it is a statement about the population, not about rating.

**Track record**:
A syndicate's accumulated success: the exponentially-weighted mean of its own total-return signal per unit of opening capital. It is the measure market selection reads — never a single year's result, and never a market-wide figure. A syndicate that has not yet traded a year has no track record at all.
_Avoid_: conflating with a broker relationship score, which is reputation with a counterparty, not profitability.

**Success-weighted inheritance**:
The channel by which new capacity adopts the genome of incumbents that are making money: a parent is drawn from the *profitable* syndicates in proportion to its track record, and the entrant carries that genome. Capital follows what works. When nothing in the market is profitable there is no success to imitate and the entrant falls back to the genome population prior.
_Avoid_: calling it "cloning" — the child is mutated, and the parent keeps trading.

**Mutation**:
The bounded perturbation applied to an inherited genome at entry, so a child resembles its parent without being it. Without it inheritance collapses the population to clones and selection has nothing left to act on.

**Inheritance weighting**:
The market-level knob on how sharply inheritance crowds onto the best performers: zero imitates the profitable pool uniformly, larger values concentrate the draw on the strongest track records. With the mutation rate, the market's two **evolutionary parameters**.

**Float**:
The premium a syndicate holds between writing business and paying claims on it, which earns the market yield while held.

**Loss record**:
A risk's own history of realised attritional losses, **presented by the broker with the submission**. It travels with the risk, so every syndicate quoting it sees the same record and the credibility volume `n` on the experience modifier is a property of the record, not of the quoting syndicate. It is the observable trace of the asset's loss-proneness, never the loss-proneness itself — that stays substrate truth no agent reads.
_Avoid_: conflating with a syndicate's **own book experience**, which is private, per-syndicate, and drives the credibility blend against the benchmark (#4). The loss record rates the *risk* (#9); the book experience rates the *syndicate's confidence in itself*.
_Avoid_: letting catastrophe losses into it — cat loss costs are model-anchored, never experience-updated.

**Own book experience**:
A syndicate's private record of what it has written in the attritional class and what that book has actually burnt: accumulated exposure-years, the benchmark expectation on them, and the realised loss. It is the `own` half of the credibility blend and the volume `n` that weighs it, so it is what turns accumulated exposure into confidence — specialism is **earned** here (#4). No two syndicates hold the same one.
_Avoid_: conflating with the **loss record**, which is the risk's, is presented by the broker, and is identical in every syndicate's hands. This one is the syndicate's own and is never shown to anyone.
_Avoid_: letting catastrophe losses into it, for the same reason as the loss record.

**Acceptance threshold**:
A follower's **reservation price** on a placement: the lowest firm order it will subscribe to, its own technical view relaxed by its herding weight. This — not a quote — is what price herding moves: a follower anchored toward a reputable lead lowers its threshold and writes business it prices as unprofitable. At zero weight it is exactly the syndicate's own price (strict independent underwriting).
_Avoid_: calling herding a "quote blend" in the context of the subscription decision; measuring an anchored quote against the firm order it is anchored to cancels the weight out entirely. The anchored quote survives as a reporting figure only.

**Herding concession**:
The calibration constant setting how far below its own technical view a *fully* herded follower will write. It is the depth of the reservation-price concession, never a probability of following.

**Lead line**:
The share of a layer a syndicate writes **as lead** — its own `target_line` scaled by the market's lead-line multiple, capped at the whole layer. A lead takes the biggest share on the slip: the domain norm, and the share that carries the reputational signal behind the firm order it set. *How much* a syndicate writes is selectable; *that a lead writes more than it would as a follower* is the placement convention.
_Avoid_: reading it as a separate genome trait — it is derived from `target_line`.

**Panel granularity**:
How finely a layer's limit is divided across its subscribers: many small follower lines against a larger lead line, rather than two large ones. It is the precondition for share redistributing across a panel when a member goes into runoff, for price herding (#3), which needs a population of followers to cluster, and for counter-cyclical capacity supply (#6), which routes through how many syndicates can participate in a placement at all. Its cost is that granular books are diversified books: the market absorbs shocks a lumpy panel could not.

**Placed portion**:
How much of a layer's limit its panel actually subscribed. Below one is **partial placement** — the insured restructures or retains the gap. At Lloyd's-scale lines a layer fills only when enough followers subscribe, so a placed portion below one is a standing feature of the market, not an edge case.

**Concessive subscription**:
A subscription bound at a firm order **below the subscriber's own price** — a follower writing at the lead's terms on the strength of who set them. The countable trace of a lead's mispricing propagating across a panel, emitted per year.
_Avoid_: reading it as a discount given to the insured; the insured pays the firm order either way, and it is the follower's margin, not the price, that moves.

**Fast lane / slow lane**:
The two halves of the test suite. The **fast lane** is every unit test and **diagnostic invariant** — instrument readings that must be instant, so they can be run continuously. The **slow lane** (tests named `slow_…`) is the **phenomenon experiments** — multi-decade runs read over seed panels, run before opening a PR. The split rule is the tier the test belongs to: a test that steps a market for years and asserts on *emergent statistics* is an experiment; one that checks a function's output, or an invariant that must hold in every year regardless, is an instrument reading.
_Avoid_: reading the slow lane as optional — it is run, not skipped; it reports rather than blocks.

**Seed panel**:
The set of seeds a phenomenon experiment is read over, **fixed in advance** and counted in full. A phenomenon hypothesis is about a population of runs, so its reading rule is stated distributionally over the panel — a median, a mean, or a count of seeds clearing a bar — never as a threshold one trajectory happens to pass.
_Avoid_: widening or narrowing a panel after seeing the numbers; a hypothesis that holds only on a chosen panel is not a finding.

## Flagged ambiguities

- **"Retention"** names two things in the domain: the treaty attachment a primary keeps, and the rate business renews at. Resolved: **retention** alone is the treaty attachment; the renewal rate is always **renewal retention**.
- **"Phenomenon"** was historically used for both substrate checks (e.g. risk pooling, §5 #0) and genuine emergent market behaviours. Resolved: substrate checks are **diagnostic invariants**; only emergent market behaviours are **phenomena**.
