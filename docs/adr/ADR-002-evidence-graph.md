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

## Consequences

This favors a fully reviewed edition over early release of a partially processed book. Review effort grows with the size of each source and the disagreement rate. A graph engine does not establish meaning. [ADR-003](ADR-003-rvf-packages.md) specifies persistence.
