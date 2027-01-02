# health-brain

A Rust CLI for inspecting evidence in historical medical texts. These texts
describe historical practice, not current medical advice.

## Install the CLI and 1892 edition

macOS arm64 or Linux arm64/x86_64 with `curl` and OpenSSH `ssh-keygen`:

```sh
curl -fsSL https://raw.githubusercontent.com/robertelee78/health-brain/main/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
health-brain doctor
health-brain lookup bronchitis
health-brain browse @book --passage home-physician:0219 --limit 2
health-brain update --check
health-brain update
```

`lookup` returns ten exact word occurrences at a time. Pass `--after` the
returned number for more, or open a `page` handle with `health-brain browse
@book HANDLE`. The pack is the reviewed SQLite edition and a word index,
not the original PDF, a diagnosis engine or a semantic graph.

For a preview replace `| sh` with `| sh -s -- --dry-run`. For tools only use
`| sh -s -- --cli-only`. The script embeds the release verification key
(`SHA256:m8bTULnsLzlTY0X14LoLeUlzJDVMk6Dqb4xXA9S8G98`). For a pinned
installer, download the commit-specific script linked in the release notes,
check its SHA-256 before running `sh install.sh`, and verify the fingerprint
against `ssh-keygen -lf src/install/release.pub -E sha256` from trusted source.

## Inventory a source bundle

With Rust 1.89 or newer, from this checkout:

```sh
cargo run --locked -- import --root /path/to/bundle \
  --manifest editions/1892/manifest.json > inventory.json
```

Keep the output outside the input bundle. The 1892 profile expects the original
`cihm_40836.pdf`, `extracted/pages/pNNNN.md`, `extracted/corrections.jsonl`
and `extracted/derived/passages.jsonl`. The original files are not distributed
here. Import reads them without replaying corrections. Its JSON ledger covers
every PDF position, including those without a transcription. A printed number
claimed by a passage is not proof of the number visible on a scan.

For another edition, supply a JSON manifest with `schema: 1`, `work` and
`edition` strings, and bundle-relative `pdf`, `pages`, `passages` and
`corrections` paths. Use one-based scan numbers for page filenames and records.
Each passage line contains `id`, `path` (heading strings), `kind`, `segments`
(ordered `[scan, text]` pairs), `pdf` (scans) and `printed` (numbers or nulls).
Correction lines identify a `page` and `kind`. Optional `hints` points to
JSON lines joined by passage `id`; hints are not evidence and do not determine
the source revision. Use `annotations` as in the supplied manifest to distinguish
observed labels, inferred candidates and replacement provenance.

## Trace words back to the page

```sh
health-brain anchors --root /path/to/bundle --manifest editions/1892/manifest.json --word bronchitis
```

Each hit is an ordered list of original spans. Count Unicode scalar values
from zero in the decoded Markdown, preserving all newlines; `end` is exclusive.
A word joined across pages points to both original fragments. Omit `--word`
to inspect the complete segment, residual and token records.

## Inspect reviewed subjects

```sh
health-brain structure --root /path/to/bundle --manifest editions/1892/manifest.json \
  --overlay editions/1892/overlay.json
```

An overlay block covers consecutive passage IDs, inclusive. Its first step
starts at the first segment. Each step identifies the next unit by passage,
one-based segment, scan, absolute scalar offset and exact leading text.
A unit extends to the next step or the end of the block. Unedited passages
retain their original structure. `passages` maps original IDs to ordered unit
IDs; `successors` records replaced unit IDs for splits and merges. Never use
a unit with unresolved interpretations as evidence for a scoped claim.

## Check the visual review

```sh
health-brain review --root /path/to/bundle --manifest editions/1892/manifest.json \
  --ledger editions/1892/review.json
```

The ledger records a model-assisted visual comparison of every scan with
the supplied transcription, not a guarantee of word-perfect transcription.
Each entry cites a one-based PDF position and the matching Markdown digest
when present. `evidence` is the reviewer's observation, not a quotation.
A successful join proves ledger coverage, **not** that the findings are
resolved. Read `flagged_scans` before using the edition.

```sh
health-brain resolve --root /path/to/bundle --manifest editions/1892/manifest.json \
  --ledger editions/1892/review.json --overlay editions/1892/overlay.json \
  --resolutions editions/1892/resolutions.json
```

The register pairs each finding with its decision by scan and one-based
finding number. A supplement is separate print at the cited visual region,
located beside the anchored transcription (or on a missing page). Corrections
refer to the exact original span. Descriptions are editorial observations,
not quotations. Neither operation rewrites the source. Unreadable marks stay
uncertain; a retained view points through the ledger to an unobscured scan.
Changes to the ledger or subject overlay require renewed review.

## Export a reviewed edition locally

```sh
health-brain export --root /path/to/bundle --manifest editions/1892/manifest.json \
  --ledger editions/1892/review.json --overlay editions/1892/overlay.json \
  --resolutions editions/1892/resolutions.json --output reviewed.db
health-brain browse reviewed.db --passage home-physician:0219 --limit 2
```

Choose a new output path for each build. No output is promoted until the
review, decisions, ordered slices, identity map and navigation index agree.
`browse` quotes the original transcription, not proposed readings.

In SQLite, `SELECT record FROM evidence WHERE kind='edition' AND key='coverage'`
returns the counts. Other edition keys are `inventory`, `overlay`, `review`
and `resolutions`. Look up `unit`, `passage`, `successor` or `token` by ID
or word; `segment`, `residual` and `decision` use one-based sequence keys
(order by `CAST(key AS INTEGER)`). `exceptions` lists illegible readings
and unclassified residuals. `history` preserves the correction log verbatim.

## Check a source citation

Use a unit ID from `browse` with the released 1892 book:

```sh
health-brain evidence @book --unit home-physician:1892:u:a2e69345ac2d47b8ac33810aab69055209c04c2fe9758a0ec2f8c44106af7a10 > spans.json
health-brain evidence @book --verify spans.json
```

Each record binds a quote to the source revision, unit and PDF scan.
Offsets count Unicode scalars from zero, excluding `end`. For a shorter
quote, narrow the range and text together within one piece. Verification
checks every quote in the supplied order, not the truth of a claim.
Use the released `1892-book.sqlite` in place of `@book` for offline use.

## Inspect reading structure and proposed claims

`health-brain reading 1892-book.sqlite` emits reading links. Add `--tables`
for the table evidence. `--tables --reviews links.json` checks an array of
links with `cell` and `support` citations, `reviewer`, `role` (`population`,
`unit` or `exception`) and `decision` (`supported` or `disputed`).
A neighboring paragraph is not automatically a
continuation. Do not use unresolved references as verified targets.

`health-brain registry > contract.json` exports the closed vocabulary, role
definitions, reader grammar, evidence constraints and query templates.
`health-brain registry --verify contract.json` rejects any incompatible contract.
`health-brain claims 1892-book.sqlite proposals.json` checks proposals, not
their editorial acceptance. Supply schema 2 and the `digest` from that export
as `contract`, alongside `claims` and `patterns` arrays. Do not relabel older
batches without reviewing their roles and evidence against the new contract.
To inspect a named role, run `health-brain registry --source 1892-book.sqlite
--claims proposals.json --relation sign --role to_sign --unit UNIT_ID`.
The filter returns proposals in their asserted direction, not verified facts.
Add `--characteristic` for signs described that way by the author, or
`--frequency usual` for an explicit frequency. A `{"kind":"characteristic"}`
detail never implies frequency. Cite both frequency and negation for “usually
absent”. Unrecognized or misplaced cues require review even on agreement.
Use ordered, nonoverlapping citations for each role. A heading alone cannot
support treatment.
Each claim needs `subject`, `predicate` and `object` arrays of source citations,
a `relation` such as `sign`, and a `qualifiers` array. A qualifier has a
`target` (`claim`, `subject`, `relation` or `object`), `evidence` citations
and a `detail` such as `{"kind":"frequency","value":"usual"}`. Omit silent
dimensions. Unknown vocabulary goes to `vocabulary_review`, not the graph.

Use the returned claim IDs as `members` of an explicit `combination` or
`sequence` pattern. Supply `kind`, `members`, `membership` evidence and
`order` evidence (empty for combinations) alongside the original claims.
A partial list of signs is not evidence of an ordered pattern.

Care proposals distinguish `treats_condition`, `relieves_symptom`,
`prevents_complication` and `supports_recovery` from `general_care`.
Cite `quantity`, `measure`, `route` and `schedule` exactly as printed.
For a `stop_when` or other restriction, use an `applies_to` detail
whose value is the ID of the specific care claim, preparation step or
formulation in the same batch. Cite the target and the connection. An
ingredient alone is not a scope target.
Use `expected_benefit` for predictions and `reported_result` with cited
attribution for observations. These are historical assertions, not instructions.

## Audit discovery hints

From the original bundle root, run `health-brain hints 1892-book.sqlite`
(or specify `--root DIRECTORY`). This checks the original hints file against
the edition inventory and emits the full ledger. Each set names the original
passage and line; `modern` aliases, `ask` questions and the `gist` summary
are numbered from **1 within each kind**, including repeats. `passage_aliases`
is the separate reading-order map from original IDs to normalized units, not
a list of units to rank.

`health-brain hints 1892-book.sqlite --lookup "spasmodic croup"` shows only
matching modern aliases (case-insensitive, whole term) with book-wide counts.
A passage-only hit cannot rank a unit, even if there is just one. Neither
aliases nor summaries are quotations, identity links or ingredient evidence.

For reviewed discovery scope, add `--reviews FILE` with a JSON array. Each
entry names `passage`, `kind`, `ordinal`, exact hint `text`, `reviewer`,
`rationale` explaining why that hint applies to that unit, and `evidence`
(an array of source spans as returned by `health-brain evidence`). Cite only
the part of one unit belonging to this passage. Only the reviewer judges
meaning; the command checks binding and provenance, not editorial judgment.
A reviewed hit is still a search aid, never a source assertion.

## Compare reviewed mentions

`health-brain identity links.json` takes a schema-1 document with `editions`,
`snapshot` and `links`. Each edition supplies a `database` path, independently
pinned `sha256`, and `reviews` containing a `claim`, `reviewer` and `rationale`.
Start with empty snapshot and link arrays to obtain evidence revisions and
claim IDs. Put the exact mounted revisions in `snapshot`. Link endpoints
name an `evidence_revision` and `claim` ID. Retain the original editions
when changing snapshots: traversal depends on both endpoints being mounted.

Use `health-brain identity links.json --lookup fever` to search whole words
in reviewed mentions. `groups` keeps signs, care subjects and named conditions
separate. Each hit retains the original directed `claim`, matching `position`
and registry `role`, edition revision, claim ID and `applies_to` restrictions.
If a linked care step has its own restrictions, `step_restrictions` groups
them under that step's claim ID. Keep each condition with its target. A
shared name, neighboring sentence or page break never creates a link.
`direct_relief` is not `associated_illness_care`: the latter cites the sign
IDs and revisions in `via_signs`. Follow `navigation` for the reviewed links.
Shared wording can find a mention but cannot establish identity. Hints and
modern codes are not evidence inputs.

An endpoint's optional `position` is `subject` (default) or `object`.
To link a sign to its synonym in a relief claim, use both object endpoints
with an explicit equivalence or independent identification. For subtype,
use `basis` with `kind: "subtype"`, `narrower: "left"` or `"right"` and
a cited `statement` anchored to the narrower mention, such as “X is a Y
and a Z”. Record one link per parent, each with `comparison: {"kind":"none"}`,
`reviewer` and `rationale`. A broader lookup includes narrower hits without
moving their assertions. Cycles, including those through aliases, fail.

For a reviewed source ambiguity, add an entry to the optional top-level
`uncertainties` array with `evidence_revision`, `reviewer`, `reason` and
ordered `evidence` spans, **not** a disputed claim or link. A matching lookup
returns only an `expand` ID. Pass it to `health-brain identity links.json
--expand ID` to read that quotation, citation and reason.

## Look up historical and modern names

```sh
health-brain names @book build reviewed-names.json names.json
health-brain names @book lookup names.json hives --expect DIGEST
health-brain names @book lookup names.json nettle-rash --expect DIGEST --expand ID
```

Use the pinned database path instead of `@book` for a local edition.
Keep the build's `names_sha256` separately as `DIGEST`. Lookup returns
the matching name, verified alternatives and the original printed citation
for each meaning. Expand one returned ID for the decision and sources.
A sign and a disease can share a spelling without sharing an ID. No result
means no verified name match; `hints` is a separate discovery aid.

The reviewed register contains `concepts` and a `sources` map. Each
concept has a permanent `id`, `scope`, `printed` evidence object, `reviewer`,
`rationale` and `names` array. Each alternative records `label`, `reviewer`,
`rationale` and a `basis` with `kind`:

- `explicit`: the cited `statement` connecting both names and the `mention`
  of the alternative. For paired `headings`, cite the complete consecutive
  pieces as `first` and `second` and the alternative as `mention`.
- `independent`: cite the `mention` and both reviewed identifications
  (`sol` and `glm`). Each records `provider`, `model`, `receipt_sha256`,
  `concept` (the ID), `label` and matching identifying `evidence`. Retain
  the original receipts for the edition audit.
- `modern`: cite the external `source` key, `version` and `entry`. The
  source record supplies `version`, `citation`, `license` and
  `license_reviewer`. The human reviewer verifies equivalence in context;
  a term suggested by a search engine is not a review.

Keep reviewer decisions and stable IDs under editorial control. Build a
new file after a change or withdrawal and publish the new digest with
the edition. This index never changes source quotations or claims.

## Capture an editorial reading

To compile a closed grammar offline, use `health-brain registry --grammar care`
or `health-brain readings BOOK --unit UNIT_ID --ledger DIRECTORY --grammar`.
The latter uses section headings and marked introductions, keeps the full
article and limits citations to its actual selectors. Use `--grammar all` to
inspect the full vocabulary. Branches are `observation`, `course`, `care`
and `preparation`; timing, restrictions and outcomes can span branches.
An unknown or conflicting route falls back to the full vocabulary. A
branch result cannot establish complete coverage.

The `schema` field is for a decoder supporting JSON Schema `anyOf` and
`const`. A valid label does not prove the quote exists or supports it.
Grammar export makes no model request and does not change OMP capture:
plain JSON capture below is locally validated, not constrained sampling.

`health-brain readings 1892-book.sqlite --unit UNIT_ID --ledger DIRECTORY`
compares frozen readings offline. **Each inference run, including a blind
reread, needs explicit prior owner authorization.** `--capture-family glm`
requests one reading from `zai/glm-5.4`; `--capture-family gpt` selects
`openai-codex/gpt-5.6-sol`. Use `--capture` only for an authorized pair.
These options send the target with its governing article and can incur
provider charges. Neither reader sees the other's answer. Request one JSON
answer without tools. Rust checks the grammar, actual provider, original
quotes and qualified claims locally. Invalid submissions are not sent back
for another answer. Keep each `.started` file and its receipt; investigate
incomplete attempts rather than repeating them. The registry supplies
the base grammar. Only `where` is specialized to the article's exact selectors
(`target`, adjacent `previous`/`next`, and `unit:N` for more distant parts).
The rules digest binds this runtime grammar; offline replay checks it and the
ordered context again. Use a fresh directory for changed bindings.

`verified` contains matching role evidence, `disputed` the remaining
union. Only two clean `no_relevant_assertion` readings can close an empty
unit automatically. `--bindings` shows the receipt directory and expected
bindings without inference. `--require-complete` fails on incomplete input,
pending decisions or vocabulary gaps. Passing one unit is not release approval.

When a claim or citation fails in an otherwise readable submission,
`readings` can report a `partial` audit. `retained` lists individually
anchored proposals, not approved facts. `rejected` identifies failed rows.
Indices are zero-based in the original answer; dependent patterns, flags
and subject changes remain deferred. To inspect one retained proposal
with its source highlights and governing article, run
`health-brain adjudicate 1892-book.sqlite --unit UNIT_ID --ledger DIRECTORY --inspect glm:0`
(replace `glm:0` with the family and original index). This is read-only.
A partial reading still fails the completeness check, even if both readers
agree on everything retained. It cannot authorize decisions or publication.

Use `health-brain adjudicate 1892-book.sqlite --ledger DIRECTORY --unit UNIT_ID --queue`
to walk the source review queue offline. Repeat `--unit` for more sections.
It shows one item at a time, prioritizing risks like warnings and age limits.
Add `--context` for the whole article. Pass `--after CURSOR` using the
displayed cursor to continue with the same inputs. Check rejected rows,
deferred dependencies and each unit's coverage against the source, even
where readings agree. Advancing the cursor never records approval. A changed
queue requires restarting without `--after`.

In that directory, `flags.json` binds additional checks to the two `inputs`
digests. Each flag needs a `check`, `detail` and source `evidence`. Distinguish
`wrong_label` (name the candidate) from `missing_label` (blocks publication).
`health-brain adjudicate 1892-book.sqlite --unit UNIT_ID --ledger DIRECTORY`
shows one pending card with highlighted citations and retrieval consequences.
Repeat `--unit` to prioritize risks across a batch. Judge what the authors
wrote, not whether it is medically correct today. Related readings each have
their own decision. Supply `--decision FILE` with a JSON object containing
the displayed `proof`, `reviewer`, `rationale`, source `evidence` array and
`disposition`. Use one of:

- `"rejected"` or `"source_indeterminate"` (keep cited uncertainty, no edge).
- `{"select":{"candidate":CARD_ID,"support":FINDINGS}}` to adopt the exact
  reading as `human_adjudicated`, never as automatic agreement.
- `{"correct":{"claim":CLAIM,"support":FINDINGS}}` for a new normalized
  claim in the same format as the candidate. Use `--addition FILE` instead
  with one unit and the `addition_proof` from `readings` as `proof` for a
  claim missing from both readings.

FINDINGS is an object with separate `entailment` and `qualifications`
explanations. Cite all roles. Stage every correction and addition before
the unit's one blind round. Only when authorized, `adjudicate` with
`--capture BATCH_DIGEST` requests that frozen round. Neither family sees
any editorial input. Only an exact supported match from both can enter
`corroborated_corrections`; otherwise use the returned card for rejection
or source uncertainty. Never retry. Keep the entire ledger immutable:
`readings --require-complete` replays these records as well as any
`decisions.json` map (card ID to rejection or uncertainty only).

### Review directly from the book

For an authorized audit, freeze a disjoint held-out list of complete
`[chapter, article]` paths as JSON before seeing answers. Run
`freeze BOOK --ledger DIR --edition --held-out FILE --audit-plan`.
Keep the plan and its digest independently. Review every held-out and
sampled article against the book. Replay with `--audit-sha256 DIGEST`
instead of `--audit-plan`. A rule must match independent findings on
held-out material and the separate chapter sample. Any mismatch blocks
all remaining uses of that rule until individually reviewed. Omitting
both audit options requires individual source reviews throughout.

For an authorized **first** reading of an unresolved unit use
`readings BOOK --ledger DIRECTORY --unit UNIT_ID --extract-residual`.
This runs Rust first. It refuses unresolved structure, whole deterministic
proposals and previous attempts. Opus sees the complete article and closed
ontology, never candidate answers. `--source-plan` reopens the same receipt
offline. Inspect anchored claims, failed support checks, invalid evidence
and explicit abstentions separately. Include `anthropic/claude-opus-5-6`
in the draft contributors. Opus cannot verify its own proposals.

For a new review use `readings BOOK --ledger DIRECTORY --unit UNIT_ID --source-plan`.
It returns the unit directory, article binding, source pieces, original
attempts and required disposition keys. Use the original ledger: don't
discard a failed reading. Do not mix this route with legacy editorial
decisions or blind rounds. Resolve vocabulary gaps before proceeding.
For rejected reader rows, `anchor_candidates` suggests uniquely located
target quotations with a wrong occurrence number or a space in place of a
page join. Each suggestion names the rejected row and citation path. Check
the original role and context: the suggestion neither repairs the receipt
nor approves a claim. Repeated wording is left for review.

In registry v2, cite “most frequent” as a literal `degree` on the relation.
Include the stated comparison set and any antecedent in its ordered evidence.
Cite “perhaps” separately as `modality: uncertain` targeting `degree`.
The book asserts a cause but hedges its rank. Neither `--uncertain-link`
nor `--frequency frequent` should match on that ranking alone. Reopen
affected evidence before publishing; never mix reader revisions.

A `vocabulary_blocked` plan lists the original flag keys and exact citations.
After a documented owner decision, keep `source-vocabulary.json` beside the
original receipts with the blocked `binding`, `owner`, `approval` reference
and `items` keyed by every gap. Each item needs its exact `evidence`,
`rationale` and `disposition`: `"context"` for source wording without an
edge or `{"existing":"RELATION"}` for an existing relationship. Reopen
the plan for the new binding. Reject the proposed label for context-only
items; otherwise include the existing claim covering the cited wording.
Both require independent source verification. This cannot add a relation.
An unscoped plate label or heading matching its title can be independently
reviewed as `no_relevant_assertion`. It cannot supply a medical claim.

`temporal_candidates` proposes explicit “After …, … should be …” event
orderings from the continuous text, retaining stated durations and “until”
limits. These are drafts, not approvals. Check the referents and surrounding
restrictions; no sentence or source piece is discharged by a match.
`cause_candidates` links an explicit “most frequent causes” introduction
to numbered items in source order. Each item retains its own citation.
Following sentences still need review; the numbers do not imply chronology.
For “After this … may be …” the preceding stage is a **proposed**
antecedent, including its duration and endpoint. The alternatives remain
together until an editor checks which instructions apply to each.

1. In the unit directory, write `source-draft.json` with `binding`, `author`,
   `claims` and `patterns` in the registry's normalized evidence format,
   and `decisions` keyed by every obligation. Each decision needs
   `rationale`, source `evidence`, and `disposition`: `{"include":["ID"]}`,
   `"rejected"` (candidate only), `"no_relevant_assertion"` (empty piece
   only), or `"source_indeterminate"`. To compute IDs before writing decisions,
   add `--map-records FILE` to `--source-plan`. Supply a JSON object with
   the plan's `binding`, normalized `claims` and `patterns`. `piece_records`
   lists the records using each piece; `unmapped` lists obligations with
   no automatic mapping, **not** approved empty pieces. This offline command
   never writes a draft or a decision. Cite each `piece:N` in full and include
   every record using it.
2. Run `--source-plan` again. An independent editor checks the exact draft
   against the entire article, not the first editor's reasoning alone. In
   `source-check.json` record the returned `draft_sha256`, `reviewer` and
   `findings` keyed by each record ID and `decision:KEY` for each decision.
   Every finding requires `supported` (boolean), separate `entailment` and
   `qualifications` explanations, and source `evidence` covering all roles.
   Use stable editor identities. The ledger records attestations, not
   authenticated signatures.
3. `readings --require-complete` and `freeze` check both files offline.
   Missing, changed, unsupported or self-approved material blocks closure.
   Original attempts remain in the audit; only independently checked
   records enter the scoped snapshot. This is not approval of the edition.

Instead of a human `source-check.json`, a model-authored draft may use
`readings BOOK --ledger DIR --unit ID --verify-source opus` (or `glm`,
`gpt`, `kimi`). Kimi uses `kimi-code-global/k3.1-pro`, a separate family
for drafts that already involve GPT, GLM and Claude. This explicitly
requests one independent check. Name the author
as `provider/model` and list **all** contributing model identities,
including the author, in `contributors`. The reviewer must come from a
different base family. The review sees the complete article, source spans,
proposals and dispositions, not the editor's rationale or benchmark answers.
Rust supplies each citation under its role in the record, such as
`/subject/0` or `/qualifiers/0/evidence/0`. Reviewers must verify each
occurrence separately. An omitted, extra, or rejected role blocks approval.
A started check cannot be retried. Replay without `--verify-source`.
Missing findings, conflicting identities or reported omissions block
closure. Send substantive disputes and the audit sample to the owner.
Model-verified evidence is reported separately from human adjudication.

For an explicit source dispute, keep the original files intact. After the
owner decides, use `--source-plan` to obtain `draft_sha256` and
`disputed_receipt_sha256`. Record these as `draft_sha256` and `receipt_sha256`
in `correction/resolution.json` alongside `owner`, `decision`, `rationale`
and cited `evidence`. Run `--source-plan` for the new binding. Put the changed
`source-draft.json` in `correction/`, including prior contributors and the
disputing reviewer as contributors. The corrected records require their own
independent check. Retries, nested corrections and rationale-only edits
cannot clear a dispute.
New Opus source checks use Anthropic's native JSON schema with a single
isolated OMP request hook and no provider tools. Missing or repeated hook
execution blocks approval. Other review providers use plain JSON followed
by Rust validation. Historical receipts replay with their original decoder.

## Measure extraction before review

For exposed development material, run
`health-brain shadow --db "$BOOK" --development units.json --output decisions.json`.
Supply a JSON array of unit IDs, not answers. One ID selects the complete
article. The offline screen runs the same Rust constructions as source
review, deduplicates shared claims and reports untouched source spans and
escalations. An anchored span is not proof of meaning or completeness.
The new file is inspection-only, never a blind result or an approved ledger.
`symptom_leads` in this screen and `--source-plan` show the printed
predicate and description together, including qualified lists. They do not
infer a condition from the heading or count as claims or completed coverage.

New `--extract-residual` requests use the same heading-based branch as
`--grammar auto`. Mixed or unknown cues retain the full vocabulary. The
reader still sees the whole article. A branch-only result, including `none`,
leaves every piece subject to source review; it does not trigger another
model call. Historical attempts replay under their original grammar.

Use private benchmark inputs only. The source reference, predictions and report
are not part of the installed book. `benchmark` replays the frozen trial offline;
it does not make another model call. Keep its output away from readers.

```sh
section-inventory --db "$BOOK" reference "$REFERENCE"
health-brain benchmark --db "$BOOK" --trial "$TRIAL" --reference "$REFERENCE" > "$REPORT"
```

Compare development and held-out results separately. The Rust pass and the
escalated readings have independent scores. Invalid submissions and unbound
citations are reported separately from precision on anchored proposals. An
unmatched proposal has not earned credit; that is not a judgment about the
medical accuracy of the book. No rule earns automatic approval by abstaining.

After scoring, `health-brain vocabulary --db "$BOOK" --trial "$TRIAL" --reference "$REFERENCE"`
checks that every gap from the reference and valid first submissions has a
source-backed decision. It cannot install a label or approve a graph. A detail
kept in context must remain available in the cited passage.

For individual assertion arrays, use `score --reference FILE --predictions FILE`
with optional `--equivalences FILE` for independently reviewed boundaries.
For unmatched assertions, `alignment` separates missing citation overlap,
ambiguous pairings and boundary candidates. Only a unique pairing in both
directions enters label diagnostics. Overlap never earns credit on its own.
Duplicate predictions still count as false positives.
Inspect an **unverified** snapshot with `query --db BOOK --graph FILE --unit ID`.
Use `--relation NAME` or `--term TEXT` to narrow the results, `--offset` to
continue, or `--expand ID` to read the cited units across pages. Section
restrictions are separate records, not automatically applicable to every remedy.

### Check reviewed retrieval separately

`health-brain identity INPUT --check-paths CASES --case-sha256 SHA256` runs
the same grouped lookup as `--lookup`. Pin the exact case file independently.
This check does not change first-pass extraction scores or grant publication.

The JSON object pins `registry`, `snapshot` and `link_revision`. Its
`questions` map keys are question IDs. Each value contains `query`,
`unsupported`, `hits` and `uncertainties` (expected expandable notice IDs).
For an unsupported query require no hits. Each expected hit names `edition`
(the mounted evidence revision), `group`, `role`, `claim`, `via_signs`
(revision/claim pairs) and `attachments` (target/dependent claim ID pairs).
Use both pairs for a treatment → step → stop condition path. Moving the
condition onto a different step fails, as do missing or unexpected answers.
The independent editor must check the selected IDs against the source.
For a reviewed pattern, list the required pattern IDs in `patterns`.
Matching only one member does not return an ordered sequence.

To test the frozen ledger directly, add `--expect REVISION` and one of
`--lookup TERM`, `--expand NOTICE` or `--check-paths CASES --case-sha256 SHA256`
to `freeze`. Include every unit of each selected article. These actions
replay independent source reviews and use their evidence revision directly,
not a second set of claims. Unreviewed neighbors or agreement alone block
lookup. The resulting scope is not a whole-edition release.

## Freeze and rebuild reviewed evidence offline

Use `freeze BOOK --ledger DIRECTORY --edition --coverage` to reconcile the
ledger with **all source units**, not just those with review directories.
Missing or stale reviews fail the command. With `--unit` instead of
`--edition`, the same report describes only the requested scope.
Counts separate independently adjudicated records from rejected candidates,
source uncertainty, empty pieces and reader abstentions. Residual attempts
and their initial support blockers are reported separately from final
dispositions. Rejections count under the proposed relation, not as verified
graph records. `unclassified`
means a decision without a validated relationship label. Coverage alone
does not establish that independently required answers were retrieved.

To find the book's own wording, including reviewed pieces with no claims,
use `freeze` with the same scope, `--expect REVISION --source-search TERM`.
Matches are literal and case-insensitive; they are citations, not asserted
answers. Follow `next_offset` with `--offset` (`--limit` accepts 1–100).
Replace the search with `--source-piece ID` for the original quotation.
A citation cannot be opened against a different evidence revision.

```sh
health-brain freeze 1892-book.sqlite --ledger DIRECTORY --unit UNIT_A --unit UNIT_B > snapshot.json
health-brain freeze 1892-book.sqlite --ledger DIRECTORY --unit UNIT_B --unit UNIT_A --expect REVISION
```

Retain the first output's `evidence_revision` separately as `REVISION`.
Cite a record by **that revision and its record ID**. `--expect` rejects a
different snapshot. Keep the pinned database and immutable ledger with it:
`freeze` never calls a reader, and always replays both receipts, attempts,
checks, decisions and any blind round through `readings --require-complete`.
Unit order does not matter. The manifest records the review scope, rules,
family and relation registries, original bindings, audit, proof-backed
records and endpoint-role index. It does not approve a whole edition.

Before requesting bindings or collecting readings, put external revision
pins in `DIRECTORY/dependencies.json` when a review depends on them. For
example, a reference may rely on a separately reviewed table heading:

```json
{
  "column": {"kind":"header","revision":"header-review-3","units":[],"requires":[]},
  "folio": {"kind":"reference","revision":"reference-2","units":["UNIT_A"],"requires":["column"]}
}
```

Use immutable revision IDs for `context`, `header`, `reference`, `identity`
or `rule` inputs. `units` lists direct consumers; `requires` names other pins.
Pins bind the full dependency chain but cannot add claims or verify links.
Source article context and the compiled registry are always bound automatically.

To rebuild the same scope against changed dependencies, add `--previous
snapshot.json --revision REVISION` and write to a new file. A failed gate
exits nonzero with errors, reusable units and affected old reviews, proofs,
records and index postings, **not** a new revision. Preserve the old ledger;
use fresh authorized readings for invalidated units in the new ledger. A
definition-only change permits replay of unchanged reviews against their
original registry and exact prompt if the grammar, constraints and every
used definition still match. Rejected, proposed and blind readings count
too. An empty review depends on all definitions: a broader meaning could
make a previously irrelevant passage relevant. Keep the latest snapshot
and pin for subsequent incremental rebuilds.
Never treat an older citation as pointing at the new revision.

## Browse without loading the book into a prompt

```sh
health-brain index --root /path/to/bundle --manifest editions/1892/manifest.json \
  --overlay editions/1892/overlay.json --output inspection.db
health-brain browse inspection.db --limit 2
health-brain browse inspection.db --passage home-physician:0219 --limit 2
```

Open an item's `handle` with `health-brain browse inspection.db HANDLE`.
Follow a unit's `first_page` for the original transcription. `previous` and
`next` point to neighboring entries, not continuations. When `more` is true,
repeat the same query with `--after TOKEN` using the returned `after` value.
A read returns at most ten entries or text fragments (800 scalars each).
The inspection database is local, not a reviewed publication.
 
## Isolated installer proof

On macOS arm64 or Linux
arm64/x86_64, `cargo fetch --locked` followed by `sh tests/install/run.sh`
builds an isolated test release, generates an ephemeral signing key and runs
the installation checks in disposable homes. Linux needs user and network
namespaces. The test release uses `install [--dry-run] [--cli-only]
[--bin-dir PATH]`. The default installs the complete signed fixture; tools-only
mode must be explicit. Only fixture builds allow a loopback release origin.

For full acceptance, run `sh tests/bootstrap/run.sh` and
`sh tests/install/run.sh --reviewed reviewed.db` on each target. The latter
uses OpenSSL for a short-lived loopback HTTPS endpoint and `jq` for the
navigation checks. It installs a signed local copy of the reviewed export,
checks ordered pagination and the exact PDF 139 excerpt, and removes the
temporary homes. Without `--reviewed` it tests the lifecycle only. The
public bootstrap address is routed locally inside the isolated harness.

`--version` identifies the invoked binary. `status` shows what is installed
and `doctor` checks its integrity offline. Run `update --check` for download
sizes, then `update` to apply a compatible release. Use `uninstall --dry-run`
before `uninstall`. Removal keeps books, their inventory and user files;
resolve any reported conflict in place before reinstalling.
