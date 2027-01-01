---
id: ADR-002
status: accepted
depends_on: [ADR-001]
---

# ADR-002: Separate the book's assertions from retrieval hints

## Context

The first book has 2,393 hint sets covering its medical text and glossary. Their 20,214 modern terms and 11,144 example questions are valuable search cues, not 31,358 facts. Passage 0107 names intestinal signs to say they are usually absent in typhus. A graph built from word co-occurrence would reverse the meaning.

## Decision

Build a deterministic Rust evidence graph over [normalized units](ADR-001-source-normalization.md). OMP, Open WebUI or another harness owns the conversation. A user can ask “My son has a fever, headache and a rash. What might this be?” without naming a source. The graph supplies traceable observations and paths, not a diagnosis or a generated answer. [ADR-004](ADR-004-retrieval.md) defines graph-first retrieval and progressive disclosure.

Keep three layers independently inspectable: reading structure, source claims and discovery aids. The authority is a versioned set of typed records with resolvable IDs, not internal database node numbers. An incoming link supports reverse lookup, not a reversed assertion: looking up a remedy may find conditions for which it was described, not prove it treats every sign of those conditions.

### 1. Reading structure

Represent containment, reading order, continuation, list introduction and items, references, and comparison. A `next` link is not a `continues` link. Link a preparation to its directions and exceptions when the source connects them, even across pages. Resolve printed references through the edition ledger. Keep the literal wording and candidate targets for ambiguous, missing or illegible references. Never expand an unverified candidate automatically.

End a list at the next peer or higher heading, a new list or the first non-item paragraph not marked as a continuation. A page break alone does not end it. Verify that the list introduced by 1626 includes 1627–1629 but excludes 1630, and that an intervening unrelated paragraph stops expansion.

Represent tables as captions, row and column headers, cells and notes. Bind each cell to the applicable headers and exceptions, including repeated headers and continued tables. An inherited population or unit needs an explicit, reviewed link to its source span. If the header is ambiguous, withhold the scoped claim rather than treating it as general.

### 2. Source claims

Represent a claim as subject, relation, object, qualifiers, supporting spans and editorial status. Distinguish reported signs, typical absence, differentiating observations, attributed causes, complications, remedies, ingredients, preparation, administration and warnings. Preserve the authors' terminology, attribution, modality, timing, disease variant, age wording, exceptions and negation. Every qualifier must point to the scope it modifies, not the entire enclosing passage. A claim may need several ordered spans. Preserve opposing claims separately rather than inferring consensus.

Capture numeric age bounds only where explicit, including unit and inclusive/exclusive endpoints. Do not equate a broad word like “infant” to a made-up numeric range. Missing population means unspecified. A general passage can inform retrieval but cannot establish applicability. Do not calculate or extrapolate doses. A treatment associated with a condition is not automatically a treatment for every symptom mentioned under it.

Generate unambiguous structural links deterministically. Use versioned, closed vocabularies for relations, polarity, frequency and modality. Keep degree literal. “Usually absent” means negative polarity with usual frequency, not “never”; “may” is not “does”. Retain original wording. Route unknown terms to review before admission; reject invalid records. Use “unspecified” only when the source is silent.

| Relationship family | What the graph must distinguish |
|---|---|
| Observations and patterns | Individual signs, severity, meaningful combinations, ordered sequences and timing relative to another event. A list alone does not assert a diagnostic pattern. |
| Examination and differentiation | What was examined, the finding, its interpretation, what conditions resemble each other, and which observation favors or weighs against which alternative. |
| Course and causes | Stages, duration, progression, recovery, recurrence, attributed causes versus exposures or risk factors, complications, outcomes and warning signs. |
| Purpose of care | Treating a condition, relieving a named symptom, preventing a complication or supporting recovery. Include rest, diet, nursing, hygiene, procedures and environmental changes. |
| Formulation and use | Preparation identity and variants, ingredients, recorded quantities and units, ordered preparation steps, route, amount, frequency, duration and when to stop or change course. |
| Restrictions and choices | Age, stage, exceptions, adverse effects, cautions, contraindications, combinations to use or avoid, preference, substitution and what to try only after failure. |
| Results | Expected benefit versus a reported observation, including whose observation it was and under what conditions. |

Give a pattern its own ID and cite the evidence for membership and order. Preserve constituent claims. “Rash after fever” is distinct from “rash and fever”; matching one component cannot establish the sequence. Attach restrictions to the specific claim, step or formulation they modify, not to a shared ingredient.

#### Identity, comparison and conflict

Keep mentions and claims edition-local. Connect historical subjects or formulations across passages and books through reviewed identity links. Accept an explicit equivalence or agreement of both independent readers on the same identifying evidence, including matching formulations even without an explicit synonym statement. Record the supporting spans on both sides and the basis for the decision. A shared name, ingredient, modern alias or vector match alone never suffices. Preserve distinct variants and unresolved matches. Do not transfer a procedure, exception or population through identity.

For claims about a verified common subject, distinguish a narrower exception, a direct contradiction under matching conditions, and an unresolved difference when scope or identity cannot be established. Require evidence that a narrower statement actually qualifies the broader one before recording an exception. Keep both sources and their qualifiers. Never rewrite one book’s rule with another’s warning. Label system comparisons separately from comparisons asserted in the text. An uncertain warning is a separate, cited lead for comparison, not a verified association.

### 3. Whole-book semantic review

Start every unit with Rust, not a model. Resolve structure, continuations, subject changes, reviewed names and explicit constructions in context. Account for what remains unread or ambiguous. Escalate only unresolved work, showing the whole governing section. A constrained reader may propose registered labels with evidence or abstain; a human may review the source directly. Preserve the producing method, actual provider and model if used, source and ruleset revisions, evidence and decision. No model is required at query time.

Verify against the edition, not against another model. Every admitted subject, relation, object and qualifier, including inherited scope, needs its own exact citation: edition revision, unit, scan and half-open scalar range. Compare meaning, direction, occurrence, voice, scope, qualification and pattern order. Two faithful citations need not have identical boundaries. Preserve both submissions; an independent reviewer can document equivalent support and choose the published anchor without a reread. A different occurrence, missing “usually”, changed qualifier target or transferred warning is substantive. Neither overlap nor model agreement proves support.

Present one meaningful dispute at a time. Show the source in context, highlight the words and explain how the choice changes retrieval. A human may choose a supported reading, reject, correct or record genuine source uncertainty. Record reviewer identity, decision, evidence and rationale. Prioritize ages, quantities, exceptions, negation, warnings and multi-page claims. Do not ask the owner to choose punctuation or technical labels.

Require independent source verification of additions and substantive corrections; the author cannot approve their own work. After Rust checks, a human or an independent model from a different registered base family than every contributing model may close an escalation, including warnings, restrictions, doses and exceptions. For model review, bind actual provider, model, family, every attempt and source context to the exact draft. Check each role, scope, qualifier, omission and empty decision against the whole governing article. This review sees the draft, not benchmark answers or other reviewers’ conclusions; independent first readings remain blind. Agreement alone is diagnostic. Separate model verification from human adjudication in reports. Batch withheld disputes by failure type for the owner alongside the audit sample; no individual adjudication is needed to keep a link out. Human-only vocabulary, modern-name and rollout approvals remain human. Never retry to obtain agreement or change historical verdicts.

Freeze the readings, decisions, source bindings, vocabulary, family registry and ruleset. Rebuild offline without inference. Derive claim IDs from canonical semantic fields and ordered source anchors, excluding editorial status, reviewer metadata, timestamps and processing order. Bind anchors to the input source revision, not a digest of the graph being built. Qualify published citations separately with the resulting evidence revision. Identical inputs must produce identical IDs, relationships and ordered exports. Track dependencies on context, references, headers, identities and rules. Invalidate changed records and their dependent links transitively; reuse unaffected reviews. Never silently retarget an old citation.

Bind cross-book links to both endpoint evidence revisions in a separately versioned link set. Adding a book must not rebuild existing editions. Traverse a link only when both exact endpoints are available and reviewed. Replacing one edition invalidates affected links for the new snapshot, not the original citations.

Require a recorded disposition for every unit and candidate, including empty units. Reconcile the entire edition against the source inventory. Independently review escalations and all warnings, restrictions, doses and exceptions against the source before admitting affected claims. For the remainder, only rules that passed the held-out audit may close cases automatically. Before rollout freeze a reproducible audit sample covering each applied rule, chapter and both positive and empty decisions where present. Any unsupported edge or omission suspends that rule; reopen its affected units for review. Unvalidated claims require individual source review before admission. Every index and glossary entry must resolve to reviewed evidence, have an explicit reviewed reason or cite a valid `withheld_dispute` record and its searchable passage. Count the last case as withheld, not resolved.

#### Complete accounting, selective assertion

Unvalidated empty or `none` decisions require independent source review before closure, including possible omissions of high-risk material. Only `withheld_dispute` can close an escalation by exclusion without further adjudication.

Rust derives `withheld_dispute` without another model run only from valid, completed, independent blind first readings in the frozen attempt ledger for the same governing context, with no independent resolution. Require a registered mismatch in relation, role, occurrence, polarity, qualifier, qualifier target, pattern order or assertion versus `none`. Reruns, missing or malformed responses never qualify. A missing-label flag remains a blocking vocabulary gap. An unclassified difference, including a span boundary change alone, stays pending until independently reviewed under the equivalence rule.

Bind the candidate, conflicting readings and their provenance, exact citations, reason, affected scope and dependencies to the frozen source and rules. This exclusion closes that escalation for this snapshot only. It is neither approval, a negative assertion, `none`, nor a finding that the author was ambiguous. Preserve prior verdicts. Later admission requires fresh, independently verified support under the applicable contract.

Withhold the disputed link and every assertion that depends on it. A missing or disputed warning, restriction, dose, exception, negation or other qualification blocks the entire affected claim and preview, not just the qualifier. Follow continuations across pages. If scope cannot be isolated, exclude the whole potentially affected context and its dependents. Keep unrelated verified claims. Never expose withheld assertions through graph paths, reverse lookup, summaries, aliases, hints or exports of verified facts.

Keep the passage searchable. Show a compact “relationship withheld” notice with a citation and an action to expand the source and reason, not a proposed answer. Distinguish this from reviewed uncertainty in the book. Report verified and withheld counts separately by article, relation and reason, including units with no admitted claims. Retain gaps in coverage and benchmark denominators. Report recurring disagreements together to guide rule improvements.

Unprocessed text, missing or failed attempts without a valid disposition, pending reviews, stale evidence, unresolved vocabulary gaps and unbounded dependencies still block release. A failed audit blocks release until the rule is disabled and all affected cases are independently reviewed and repaired. A withheld record cannot substitute for a required fixture or frozen retrieval path, override a suspended rule or waive the owner’s rollout decision. This changes graph admission only, not ADR-001 source coverage.

### 4. Discovery aids

Keep aliases, glossary links, example questions and summaries separate from source text. Preserve all original hints at passage scope. When a passage is split, reassign individual hints only to supported units; otherwise keep them out of unit-level ranking. Do not equate a related modern term to a historical diagnosis. Never use hint text as a quotation or to silently resolve an uncertain ingredient. A cross-article comparison created by retrieval is distinct from a comparison the authors made.

Account for every hint by original ID or passage and ordinal. Promotion to a unit requires recorded review of its supporting evidence and scope. Otherwise keep it passage-only with a reason. A hint is never a claim, an identity link or a substitute for an absent observation.

For a passage in withheld scope, retain and count every hint. It may locate the passage, but suppress all hint, summary and suggested-alias text from that scope, including otherwise visible name suggestions. Return the notice, citation and expansion to source and reason instead. Independently verified assertions outside the affected scope remain available.

## Acceptance and delivery

Deliver an inspectable graph export, coverage ledger and validator. Reject dangling evidence, wrong-edition references, invalid ranges and assertions whose recorded source has changed. Test that missing articles, falsely independent reviews, unsupported claims and escalations without a valid disposition cannot pass. A reviewed unit containing no claims remains searchable. Require verified links for every supported relationship in the fixtures below. Compare each fixture with the quoted source and surrounding article, not the hint alone.

| Fixture | Observable result |
|---|---|
| 0107, 0109 | Intestinal signs remain usually absent for typhus; the comparison and reference to typhoid care are distinct links. |
| 0744, 1162, 1930 | Preserve under/over distinctions, the associated warning and the exception across the page break. |
| 0776–0777 | Retrieve preparation and continuation together; the uncertain ingredient remains uncertain. |
| 1626–1629 | The introductory line resolves to all three causes, not just the first. |
| 1938, 1941 | False and membranous croup treatments cannot be interchanged by an identical heading. |
| 2100–2105 | Adult tables stay adult-scoped; explicit printed 1088 references resolve to PDF 1227. The illegible 2102 target remains unresolved unless verified. |
| 2273 | Preserve “may be”, not the summary's stronger “is”. |
| Pattern and timing | Distinguish two independently listed signs from the same signs in an explicitly ordered pattern. Preserve partial matches without asserting the pattern. |
| Review cards | Equivalent context boundaries do not change a faithful answer. Missing frequency, wrong occurrence, disputed header or misplaced warning fails. An author cannot approve their own correction. |
| Withheld dispute | Two independent first readings disagree on a qualification across a page break. A hint still locates the passage and expandable reason, but returns no hint, summary or suggested alias from that scope. The affected claim and dependent preview disappear in both lookup directions; an unrelated verified claim remains. Reject a fabricated dispute, missing dependency, stale citation or required path lost to withholding. Repeat offline, after install and after upgrade. |
| Identity and scope | Link independently verified equivalent preparations under different names. Reject identity from one common ingredient. Distinguish exception, contradiction and unresolved difference; preserve both citations across books. |
| Care and outcomes | Trace a symptom-specific purpose, preparation, restrictions and stopping rule separately from general care. Keep expected and observed results distinct. |
| Rebuild | Shuffle input order and disable inference: canonical output and IDs stay identical. Change a header: only dependent claims and links require renewed review. |
| Hint coverage | Reconcile every hint. A passage-level croup hint cannot rank a specific variant after a split without supporting review. |

## Extraction contract and evaluation

Vince’s ontology-first handoff (`docs/vinces_feedback.txt`, background material) informs this decision. The whole-book review and publication gates above remain in force. Diagnostics can identify errors but cannot authorize a claim.

**Judge fidelity to the source, not medical correctness.** Readers, reviewers and benchmark scorers ask whether the cited edition makes the assertion, in whose voice, with what scope and degree of certainty. A faithfully captured historical claim passes even if modern medicine disputes it. A medically plausible correction, added warning or inferred explanation absent from the source fails as an extraction. Preserve the authors’ own cautions, disagreements and uncertainty. Modern disagreement is not source ambiguity.

### One contract for readers, validators and queries

Keep the edition text and reviewed typed records authoritative. Derive graph indexes, routing views and any frontmatter from them. A single versioned Rust registry defines each allowed relation, its meaning, named endpoint roles and direction, required evidence, permitted qualifiers and targets, a positive example and a near miss. Generate the reader grammar, validation rules, export constraints and parameterized query templates from that registry. Reject incomplete definitions and incompatible versions. Pin its digest in the review and package manifests; invalidate affected readings, indexes and tests when meanings change.

Start with these boundaries. They illustrate the contract, not a replacement for the other relationship families above.

| Relation | Roles in stored order | Evidence required and boundary |
|---|---|---|
| `sign` | condition → manifestation | The author describes a feature of that condition. “X is a symptom of Y” yields Y → X. A mistaken identification is not a sign. |
| `attributed_cause` | condition → origin | The author attributes the condition to this origin. An exposure or increased risk alone is insufficient. |
| `outcome` | process → result | The author states a consequence. Mere sequence is insufficient; do not generally invert outcomes into causes. |
| `treats_condition` | intervention → condition | The stated purpose is care of the condition. This does not imply relief of each sign. |
| `relieves_symptom` | intervention → manifestation | The author names the symptom as the target. A remedy under the illness heading alone is insufficient. |
| `contraindication` | intervention → restriction | The author rules out use in a specified context. A caution alone is not a prohibition. Retain exceptions with the restriction. |

Readers fill named roles with ordered source anchors. Rust derives the arrow from the relation, never from sentence order, A/B labels or the direction of a search. Reject missing, duplicated or incompatible roles. A structurally valid assignment still needs evidence of meaning.

**Separate identity, subtype and role.** A mention is an occurrence in the book. A reviewed identity link connects equivalent meanings. A narrower type can have multiple parents, but subtype links must be acyclic: a thigh fracture is a fracture, not conversely. Broader searches may include narrower results without copying any claim between them. A role belongs to a particular assertion. A search for “fever” groups signs, fever as a subject of care and named illnesses separately. An evidenced link to another mention of cough helps navigation; it does not turn cough relief into treatment of the underlying illness. Modern codes, if used, are versioned, license-checked discovery aids, not proof of historical identity.

### Prevent unsupported qualifiers

Require the reader to cite **what the modifier applies to** and **what it says**. Verify the exact occurrence and its governing predicate, endpoint or inherited scope. Only evidence of how often the link holds can set its frequency. “Each variety” quantifies a class; “all the symptoms” quantifies a list. Make “characteristic” a separately searchable description of the sign as the author presents it. Cite the wording; do not infer frequency or modern diagnostic value. In contrast, preserve “usually absent” as both frequency and negation.

Rust checks the cited wording against a versioned set of supported constructions. A marked frequency without a matching cue, or a recognized cue omitted from the relevant assertion, blocks automatic verification even if both readers agree. Do not silently strip a qualifier or substitute a default. Ambiguous attachment, unfamiliar wording and scope crossing a heading or page require the governing evidence or a review card. A match proves the cue exists, not that it applies.

### Deterministic checks and escalation

1. Resolve structure, continuation, explicit references and exact lexical anchors in Rust. Keep ambiguous matches as candidates. Check revision, range, quote, role compatibility, modifier support and conflicting records before export and again at load. Record method, ruleset, evidence and disposition. No lexical hit, confidence score or vector neighbor establishes a medical claim.
2. Route by the book’s structure and the query’s relationship family. Expose the relevant branch first, with a path to other branches; a heading cannot rule out a cross-reference or establish a fact. Escalate ambiguity, uncovered text and failed checks. Do not supply expected answers or preselected role spans to the reader. A malformed or missing response is an incomplete attempt, never an abstention.
3. Record `none` with unit, evidence and reason. Distinguish no relevant assertion, insufficient evidence, ambiguous meaning and missing label. Review empty units and flags under §3. A missing label blocks release until resolved and reprocessed. Count a valid but wrong label separately. Neither `other` nor `unknown` is a publishable relation.
4. Measure the closed vocabulary before opening proposals. Require the same unsupported distinction in independent contexts or a frozen required question that cannot be answered with existing labels. A wrong choice among valid labels calls for reviewing definitions and context, not adding a label. Quarantine proposals with definition, placement, nearest label, counterexample and cited need. Require human approval, a version change and fresh evaluation. Never let a reader edit the registry.

Measure the deterministic pass separately from the reviewed graph. Freeze decisions before revealing reference answers. Against the independent held-out reference audit every non-escalated claim and empty unit. Only exercised rules with zero missed claims, unsupported assertions, wrong roles or lost qualifiers qualify for §3 sampling. An error disables automatic admission for the affected rule; review all affected cases. A failed shortcut need not fail an independently reviewed and repaired edition. Escalating everything demonstrates no saving.

Keep earlier pilots, failed corrections and reader diagnostics sealed under their original pins. Pin ID derivation per snapshot; never reassign a published ID to different evidence. Before a new run, approve and freeze the edition, disjoint whole contexts, registry, rules, questions, scoring and run permissions. Never score mismatched revisions together. An exposed section is development material, not unseen evidence.

### Acceptance experiment

Start with 5–15 pages chosen to cover the full question: symptoms, possible explanations given by the authors, remedies and restrictions. Follow whole sections, lists, tables, warnings and continuations across page boundaries. Include both a table and a page-spanning qualification. Separate development and held-out material by complete context, not page number.

Stage 1 — source reference. Independently of extractor output, a reviewer reads the selected sections and records claims, explicit negatives, gaps and empty units. A second reviewer checks against the book. Freeze at least one question per required behavior: symptom → candidate explanations, distinguishing or absent signs, symptom relief versus general care, preparation and stopping rules, exclusions or warnings across pages, table scope, and an unanswerable request. Record required nodes, paths, qualifiers, supporting occurrences and forbidden inferences. Use existing `stop_when` and `after_failure` where supported. The owner reviews substantive disputes and a sample including empty cases before results are revealed. Seal answers away from extraction and retrieval inputs.

Stage 2 — retrieval. Run the questions through the same parameterized graph queries available to the calling LLM, not a generated answer or handpicked passages. Start with compact cited findings and remedy previews; follow evidence links to the complete quotation, directions, exceptions and warnings. Every required path must be reachable, every returned assertion supported and no forbidden inference returned. Surface material restrictions with the affected preview. Unsupported questions must return no asserted answer. Require all frozen cases to pass on the reviewed graph, including after installation and upgrade. Score first-pass performance separately; a reviewer cannot retroactively improve it.

Add these checks to the fixtures above:

- “X is a symptom of Y” and “Y presents with X” must both yield Y → X with the correct occurrence cited for each role. Swap the supplied labels, not the evidence. Reject the inverse even if the quotes are valid.
- “A characteristic sign” cannot supply `usual`; “each variety” cannot supply `always`. Missing “usually” in “usually absent” fails the pilot. A shared omission must surface against the independent reference.
- Reject subtype cycles. A heading alone establishes neither treatment nor relief. For cough, return directly supported relief separately from care of associated illnesses, with citations and restrictions intact.
- A search for characteristic signs finds the cited description. A filter for usual frequency does not match that wording alone.
- Pair a faithful transcription of a disputed historical assertion with a modernized paraphrase that changes its meaning. Accept only the faithful account. Apply the same rule when drafting the reference answers.
- An unresolved vocabulary gap blocks release even if both readers agree. For reviewed source ambiguity, ordinary search shows an uncertainty notice with an action to reveal the quotation, citation and reason. Only expansion returns the uncertain passage. Never use it as a verified link or hide a required warning on a verified claim.

Report per-relation precision and recall against the frozen claims, confusion pairs, wrong direction or qualifier, invalid responses, abstentions by reason, coverage gaps and shared omissions. Match one-to-one on meaning and supported occurrence using §3; count a wrong qualifier as a failed claim. Report question passes, citation failures, escalation, reviewer effort, latency and cost by method. Diagnose concentrated failures before changing definitions; retain regressions and retest on fresh contexts. Keep semantic routing and ranking downstream of the verified graph; they cannot repair or approve an edge.

### Historical and modern names (v0.0.2)

Give each reviewed meaning a stable concept ID independent of spelling. Equivalent names share that ID; one spelling may point to several distinct meanings in context. A definition, related term or narrower condition is not a synonym. For names in the book, apply the historical identity rule above and record the review decision and exact edition anchors for both names. For a modern name not established by the book, require the printed-name anchor, a cited, versioned, license-checked terminology source and explicit human verification of the same meaning in context. Store the modern name and review separately. This lookup decision adds no claim and cannot replace claim review.

Index every verified name in both directions. From any equivalent name, return the same concept ID, the matched and printed names, verified alternatives and original citation in the compact lookup available to the calling LLM. Expose the basis for each link on expansion. A lookup must not change the authors’ certainty, diagnosis, remedy, quantity, exceptions or warnings. Do not supply this index to blind readers or scoring. The separate deterministic pilot retains its frozen historical inputs.

Require these v0.0.2 checks through the installed client: querying “nettle-rash”, “hives” or “urticaria” returns one identical ID using the book’s own equivalence and usage; “dry tetter” and “psoriasis” return another using the paired headings. Test a separately reviewed modern label in both directions. “Wheal” returns the cited sign, not the disease. “Fever” offers the sign and named illness as separate choices with distinct IDs and citations. Neither distinct meaning appears among the other’s verified alternatives. Unverified labels stay out of both directions; expose them only as marked suggestions with the original hint and reason.

Pin the name index digest and terminology source versions in the manifest. Reject mismatches, unreviewed bindings, unchecked licenses and dangling or wrong-edition anchors on load. Shuffled input must rebuild offline to the same digest. Adding an alias changes neither existing concept IDs nor source claims. Withdrawing it removes its posting while the printed name still resolves. A link or source revision change invalidates dependent links and postings transitively, reusing unaffected reviews.

### Separate outcomes from their modifiers (v0.0.2)

Keep the entire assertion available verbatim as ordered edition spans (§3), including continuations. The existing `outcome` relation runs from condition or process to consequence. `expected_benefit` and `reported_result` both run from intervention to result. The former requires an expressed expectation, not merely a purpose; the latter requires an observation or case account, not a prediction. Preserve whose expectation or observation it is: cite any named source as `attribution` on the claim.

For all three relations, the object role `to_result` names what happened or was expected, retaining words that distinguish the result itself. Separately anchor degree, population and timing when stated. Degree is literal: store the exact wording as evidence, with no intensity enum, ranking or inferred scale. A qualitative intensifier is not a numeric quantity. Target an endpoint when the modifier describes that entity; target the relation when it limits when, how often or in whom the link holds. Cite the affected endpoint or predicate as governing evidence. Exclude outer list separators and sentence punctuation, not punctuation within names or measures. Cite each contiguous occurrence once per role, split at source pieces for proof. The predicate must evidence the link, including governing auxiliaries, negation and directional connectors. A cue inside that range also has its own qualifier anchor. Sequence or proximity alone cannot establish a consequence.

In “The illness caused enormous loss of life among soldiers during the campaign,” cite “illness” → “loss of life” with predicate “caused”. Degree “enormous” governs the result (object); population “among soldiers” and timing “during the campaign” govern the link (relation, “caused”). Searching any of those three must recover the same claim, all qualifications and the full wording. Do not transfer them to a neighboring assertion.

In “The illness usually did not cause fever,” cite “illness” → “fever” with predicate “did not cause”. Frequency “usually” and negative polarity “not” both govern that predicate. In “The illness may cause fever,” predicate “may cause” takes modality “may” (possible), not frequency. A missing, misclassified or detached modifier fails these fixtures even when both readers agree. Do not infer magnitude, dates, population or present-day meaning. If the closed vocabulary cannot carry a distinction, retain the wording and flag the gap.

Pin reader and validation revisions. Check any model submission deterministically without preselected evidence. Preserve raw submissions and failures. No trimming or merging to create agreement. Route corrections through §3. Record attempts in the frozen trial ledger; never retry a correction as a diagnostic. Keep development diagnostics separate from fresh evaluation, which excludes previously used whole contexts.

### Qualify a stated ranking separately from the link (v0.0.2)

A relative rank is not an absolute frequency. When the author ranks a link against comparable links, preserve that comparison as a literal `degree` on the relation. This extends the relation-target rule above without inferring a score. A superlative describing an endpoint stays on that endpoint. A hedge on an endpoint degree is outside this rule: retain the wording, flag the gap and route to review. In “perhaps the most frequent of those causes”, cite “most frequent” as that degree and “perhaps” as `modality: uncertain` targeting the relation’s degree (`degree`), not the causal link. Return the complete wording, including “the”, in context. The author names a cause; the ranking alone is tentative. “The most frequent” by itself carries no uncertainty. “A frequent cause” gives frequency, not rank. “X may cause Y” qualifies the causal link, not a degree.

Cite any stated comparison set (“of those causes”) as governing evidence for the degree, including the exact antecedent of a back-reference. If the reference cannot be resolved, withhold the entire affected claim and route to review; a qualifying reader conflict follows §3. Leave an unstated set unspecified; never infer a broader one.

Permit `degree` as a target only for modality and only when exactly one relation-level degree in the same claim supplies the cited comparison. Never resolve by proximity alone. Require separate exact occurrences for the hedge and comparison, each attached to its governing words across source pieces. Reject missing, duplicate, detached or wrongly targeted qualifications, even with matching reader outputs. Route ambiguous attachment to review. Neither an unqualified paraphrase nor storing the hedge solely inside a quotation is enough.

Use the same closed rule in extraction, review, scoring and frozen lookup. Searching either qualifier returns the same assertion with both qualifiers and full evidence. A filter for uncertain links or absolute frequency must not match on the qualified rank alone. Version the rule and grammar; preserve old receipts, reopen affected records and dependent links, and never mix revisions. This change authorizes no retries, new evaluation or rollout.

## Consequences

Complete coverage is mandatory; duplicate model work is not. Exact citations, independent checks of substantive changes and review of failed rules cost time. Measure that effort alongside retrieval quality. A graph engine does not establish meaning. [ADR-003](ADR-003-rvf-packages.md) specifies persistence.
