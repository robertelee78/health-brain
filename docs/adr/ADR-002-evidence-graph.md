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

Generate unambiguous structural links deterministically. Use versioned, closed vocabularies for relations, polarity, frequency, degree and modality. “Usually absent” means negative polarity with usual frequency, not “never”; “may” is not “does”. Retain original wording. Route unknown terms to review before admission; reject invalid records. Use “unspecified” only when the source is silent.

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

During initial review, two independent model families separately read every unit in context. Each flags subject changes, including unmarked ones, and proposes claims with exact source spans or explicitly reports none. Neither sees a shared candidate list or the other's output. Preserve actual provider and model IDs, source and ruleset revisions, evidence and decisions. The Rust compiler checks anchors and requires distinct base families via a versioned registry of approved model IDs. Unknown lineages or two aliases of one family do not qualify. These readings are not a runtime inference dependency.

Compare the union of both readings. Mark supporting spans separately for subject, relation, object and each qualifier, including inherited scope. Each span identifies the edition revision, unit, scan and exact half-open scalar range. Automatic verification requires matching structured values, including polarity, frequency, degree, modality, scope and pattern order, and identical ordered spans for each evidentiary role. Extra surrounding context may differ. A missing “usually”, different qualifier target or different supporting span is a disagreement, not a context difference.

Present a human reviewer with one decision card at a time for one-sided claims, conflicting boundaries or other disagreements. Show the source in context, highlight the disputed words, and explain how each choice affects retrieval. Allow choosing a reading, rejecting both, correcting it or marking source uncertainty. Record reviewer identity, decision, evidence and rationale. New or corrected claims require both independent readings before acceptance. No majority voting, silent retries or same-family substitutions. Prioritize ages, quantities, exceptions, negation, warnings and multi-page claims without exempting other subjects.

Choosing an existing reading records a human adjudication, not model agreement. A human addition or correction triggers one logged blind reread of the relevant source context per family. Neither sees the proposed change. Accept it only if both independently reproduce its structured values and role anchors. Otherwise return the card for rejection or a documented finding of source uncertainty; do not repeat until agreement.

Freeze the readings, decisions, source bindings, vocabulary, family registry and ruleset. Rebuild offline without inference. Derive claim IDs from canonical semantic fields and ordered source anchors, excluding editorial status, reviewer metadata, timestamps and processing order. Bind anchors to the input source revision, not a digest of the graph being built. Qualify published citations separately with the resulting evidence revision. Identical inputs must produce identical IDs, relationships and ordered exports. Track dependencies on context, references, headers, identities and rules. Invalidate changed records and their dependent links transitively; reuse unaffected reviews. Never silently retarget an old citation.

Bind cross-book links to both endpoint evidence revisions in a separately versioned link set. Adding a book must not rebuild existing editions. Traverse a link only when both exact endpoints are available and reviewed. Replacing one edition invalidates affected links for the new snapshot, not the original citations.

Require every unit to have two completed readings and every candidate to have a final disposition before release. Report verified, rejected, human-adjudicated and source-indeterminate cases by article and relation. A human may record an irreducible ambiguity in the source; expose the passage and uncertainty but no unsupported edge. No pending review, unresolved disagreement or unprocessed chapter may ship. Every index and glossary entry must map to reviewed evidence or have an explicit, reviewed reason why it cannot resolve. Test completeness independently of model agreement.

### 4. Discovery aids

Keep aliases, glossary links, example questions and summaries separate from source text. Preserve all original hints at passage scope. When a passage is split, reassign individual hints only to supported units; otherwise keep them out of unit-level ranking. Do not equate a related modern term to a historical diagnosis. Never use hint text as a quotation or to silently resolve an uncertain ingredient. A cross-article comparison created by retrieval is distinct from a comparison the authors made.

Account for every hint by original ID or passage and ordinal. Promotion to a unit requires recorded review of its supporting evidence and scope. Otherwise keep it passage-only with a reason. A hint is never a claim, an identity link or a substitute for an absent observation.

## Acceptance and delivery

Deliver an inspectable graph export, coverage ledger and validator. Reject dangling evidence, wrong-edition references, invalid ranges and assertions whose recorded source has changed. Test that missing articles, same-family reviews, mismatched spans and one-sided claims cannot pass the publication gate without the required review. A reviewed unit containing no claims remains searchable. Require verified links for every supported relationship in the fixtures below. Compare each fixture with the quoted source and surrounding article, not the hint alone.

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
| Review cards | Different surrounding windows with identical role anchors pass. Missing frequency, shifted span, disputed header or one-sided warning requires an individual decision. A correction not reproduced by both blind rereads cannot be promoted. |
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
2. Keep both independent readings blind to candidate lists. Compare them against the deterministic checks as well as each other. Send failed checks, disagreements, unresolved references and suspected omissions to the appropriate review path above. A malformed or missing response is an incomplete reading, never an abstention.
3. Record `none` with its unit and reason. Only two completed readings agreeing on **no relevant assertion**, with no outstanding flags, can close an ordinary empty unit automatically. Insufficient evidence or ambiguous meaning requires review; unresolved source uncertainty can ship only with a recorded indeterminate decision and no disputed edge. A missing label blocks release even when both readers report it. Resolve the vocabulary gap and reprocess the affected material before closing it. Count a valid but wrong label separately. Neither `other` nor `unknown` is a publishable relation.
4. After measuring the closed vocabulary, quarantine proposed additions with a definition, placement, nearest existing label, counterexample and cited need. Require human approval, a version change and fresh evaluation. Never let a reader edit the registry. Add depth only for demonstrated recurring gaps or a required query.

Pilot selective escalation **in parallel**, not as a publication shortcut. Every pilot unit first goes through versioned Rust rules using structure, reviewed aliases, exact lexical matches and explicit relationship constructions. Record the rule versions, candidate anchors and decision per unit. Escalate ambiguous matches, uncovered text, unsupported constructions and failed checks to independent reading. For example, a name with two plausible referents cannot produce an identity edge. “Not escalated” means the rules proposed a complete reading or an empty unit, never that text was skipped.

Freeze those decisions before revealing full-review results or independent annotations. Audit both proposed claims and empty units. A missed claim, unsupported assertion, wrong role or missing qualifier in the non-escalated set fails the pilot, even if the two readers made the same mistake. Report coverage, escalation rate, review effort, latency and cost; escalating everything demonstrates no saving. Passing only warrants a larger trial. A failed pilot rules out the shortcut, not a fully reviewed edition. Replacing dual review requires a separate owner-approved decision.

### Acceptance experiment

Start with 5–15 pages chosen to cover the full question: symptoms, possible explanations given by the authors, remedies and restrictions. Follow whole sections, lists, tables, warnings and continuations across page boundaries. Include both a table and a page-spanning qualification. Separate development and held-out material by complete context, not page number.

Freeze the section inventory and scoring rules first. Independent reviewers draft and cross-check the reference claims, role spans, qualifiers, explicit negatives and gaps against the book. Before freezing the reference, bring every dispute and a sample of agreements, including decisions that a passage contains no claim, to the owner for review. Keep the reference and pilot decisions sealed from each other and from the readers. Record the decisions before showing any benchmark output. Supply no preselected endpoints or cues in the end-to-end run. Compare both readings against the frozen reference to detect claims both missed.

Report exact claim precision and recall per relation, confusion pairs, direction errors, qualifier errors, reasons for `none`, missing responses and vocabulary gaps. Count a wrong qualifier as a failed claim; component scores locate the repair, never confer admission. Count repeated endpoint orders as one passage. For each recurring failure, repair the definition, grammar, evidence rule or context selection, retain a regression case and repeat on fresh sections. Do not tune on the held-out results and then call the same sections unseen.

Add these checks to the fixtures above:

- “X is a symptom of Y” and “Y presents with X” must both yield Y → X with the correct occurrence cited for each role. Swap the supplied labels, not the evidence. Reject the inverse even if the quotes are valid.
- “A characteristic sign” cannot supply `usual`; “each variety” cannot supply `always`. Missing “usually” in “usually absent” fails the pilot. A shared omission must surface against the independent reference.
- Reject subtype cycles. A heading alone establishes neither treatment nor relief. For cough, return directly supported relief separately from care of associated illnesses, with citations and restrictions intact.
- A search for characteristic signs finds the cited description. A filter for usual frequency does not match that wording alone.
- Pair a faithful transcription of a disputed historical assertion with a modernized paraphrase that changes its meaning. Accept only the faithful account. Apply the same rule when drafting the reference answers.
- An unresolved vocabulary gap blocks release even if both readers agree. For reviewed source ambiguity, ordinary search shows an uncertainty notice with an action to reveal the quotation, citation and reason. Only expansion returns the uncertain passage. Never use it as a verified link or hide a required warning on a verified claim.

Keep semantic routing and ranking downstream of the verified graph; they cannot repair or approve an edge.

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

Pin the reader and validation revisions. Check each blind submission deterministically before comparing the two, without preselected evidence. Preserve raw submissions and failures. No trimming or merging after submission to create agreement. Route corrections through §3 review only. Record attempts in the frozen trial ledger; never retry a correction as a diagnostic. Keep development diagnostics separate from fresh evaluation, which excludes previously used whole contexts. Leave scoring, pilot isolation and owner review before benchmark disclosure unchanged.

## Consequences

This favors a fully reviewed edition over early release of a partially processed book. Review effort grows with the size of each source and the disagreement rate. A graph engine does not establish meaning. [ADR-003](ADR-003-rvf-packages.md) specifies persistence.
