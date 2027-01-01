---
id: ADR-001
status: accepted
---

# ADR-001: Installable Rust compiler and navigable source evidence

The owner accepted source normalization, the CLI installation and update lifecycle, and progressive source navigation. This architecture decision does not authorize implementation, packaging the book or starting a service.

## Context

Health Brain supplies book evidence to existing AI sessions. Its first source is the 1892 revision of *The Practical Home Physician and Encyclopedia of Medicine*, `cihm_40836.pdf`. The audit matched all 7,489 source segments in 2,481 passages to Markdown, in order. This checks transcription-to-passage fidelity, not the accuracy of every word against the scan. Correct text can still have the wrong subject. On PDF 139, printed 133, passage `home-physician:0219` joins the end of a general bronchitis formula to a new section on young children.

## Decision

Build a Rust compiler that reads an immutable source bundle and a versioned editorial overlay. Start with this book; accept subsequent books in the same documented input contract. Do not re-OCR the book, mutate the supplied files, or use model-generated summaries to repair evidence. The compiler produces an inspectable normalized corpus before any vectorization.

### 1. Inventory and provenance

- Identify work, edition, source revision, input digests, reading order and the exact edition of any supplied replacement. Preserve Markdown, `corrections.jsonl`, original passage IDs and paths. Treat `hints.jsonl` as optional discovery data linked by ID, never by row position.
- Account for every one-based scan position, including plates, blanks, film targets, duplicates, missing transcriptions and unresolved scans. Keep observed printed labels separate from inferred candidates. PDF 593 must not silently become printed 516. Record why PDF 189 uses an 1884 reading; cite PDF 194 for the active printed 179 text. Do not invent printed 1305–06.
- Record each segment's exact start and exclusive end in Unicode scalar values on its decoded UTF-8 page, without whitespace or Unicode normalization. Preserve source newlines. Match repeated text in reading order; stop on ambiguity that cannot be resolved by neighboring anchors. Record exact source spans for headings and meaningful non-body content as well as paragraphs. Classify unrepresented text instead of silently discarding it.

The scan is the visual reference. The supplied Markdown is the already-edited transcription; `corrections.jsonl` records provenance and must **not** be replayed. Bind editorial overlays to that transcription's digest and named layer before deriving structure. Reject a wrong-layer anchor even when its words match. Index-only spelling normalization, case folding and dehyphenation must map each token back to all contributing source spans. Test a word split across pages: the joined spelling must find it and highlight both original fragments without changing the quote.

### 2. Correct the smallest affected span

A unit is a contiguous discussion of one subject and role, potentially across pages. Split inside a passage or paragraph if the subject changes. Keep an ordered many-to-many map between source passages and units; never renumber source passages. Use edition-scoped unit IDs stable across unchanged rebuilds and explicit successor mappings for splits and merges. An original ID may resolve to multiple units.

Apply reviewed corrections by source identity, exact anchor and expected text. Reject stale, overlapping or contradictory edits. Preserve original and corrected structure separately. Formal headings, italic leads, running heads and unmarked changes are review signals, not automatic diagnoses. Preserve uncertain readings and conflicting interpretations. Mark unresolved boundaries for review and exclude affected spans from scoped claims until resolved.

### 3. Validate the edition

The compiler emits the normalized records, a scan ledger, correction history, coverage counts, unresolved cases and an input-to-output identity map. Every source segment must reconstruct exactly once in source order from its slices. A missing, shifted, duplicated or unaccounted slice blocks publication. No silently repaired references.

Release requires a scan-to-transcription review of the entire book, not only the audit sample. Reconcile content in both directions, including tables, lists, illustrations and their labels, glossary, indexes, forms and addenda. Preserve links to visual evidence and distinguish descriptions from printed words. Every exclusion needs a reviewer identity, a reason (for example, a blank reverse or duplicate scan) and a pointer to the retained copy when applicable. An unreviewed scan, missing recoverable content or unresolved subject boundary blocks release. A genuinely unreadable source may be recorded as such after review; never invent a reading to satisfy coverage.

### 4. Install, maintain and remove the compiler

Ship the normalization tool as the `health-brain` Rust CLI from the first milestone. Follow the signed, user-local, receipt-based lifecycle of [agent-memory](https://github.com/robertelee78/agent-memory/tree/52e92a624d7b6e0cd54ae533b69f2a5a12182472), not its client hooks or project-memory features. Users should not need a checkout, Cargo, Python, an LLM or administrator privileges to install and inspect an existing export.

**Public release contract, not a live installer yet.** One line installs the complete default pack: the CLI, pre-ingested 1892 book and compatible query assets. One command updates them together. No separate import, model setup or local compilation.

```sh
curl -fsSL https://raw.githubusercontent.com/robertelee78/health-brain/main/install.sh | sh
```

```sh
health-brain update
```

For installer options replace `| sh` with `| sh -s -- --dry-run` or append other install flags after `sh -s --`. Forward `"$@"` unchanged to the verified `health-brain install`. A tools-only preview must not fetch book assets.

The bootstrap is limited to host selection, transport and verification before handing off to Rust. Trust begins with the published bootstrap; embed the Health Brain public key there, never download it beside the signature. Publish the fingerprint and a version-pinned bootstrap alternative for independent verification. Wrap the entire program in a single POSIX compound command as in agent-memory. Test cuts before the closing delimiter: no partial program may run. No install or update should start a service or edit client configuration.

ADR-001 proves the lifecycle with signed test assets in isolation. [ADR-003](ADR-003-rvf-packages.md) supplies the real edition and query assets for the public pack. Until then, do not advertise a complete pack or silently fall back to a CLI-only install. Explicit `--cli-only` selects a tools-only installation and persists that choice for updates.

| Operation | Contract |
|---|---|
| First install | Publish a copyable bootstrap command for macOS arm64 and Linux x86_64/arm64. Use host tools (`curl`, OpenSSH `ssh-keygen`) to obtain and verify the target binary against an independently trusted Health Brain release key before execution. All installer logic lives in Rust. |
| `health-brain install [--dry-run] [--bin-dir PATH] [--cli-only]` | Verify the signed release manifest, platform, version, artifact lengths and digests before activation. Restore missing managed files without overwriting modifications. An identical healthy install is a no-op. Preview lists changes and conflicts without changing the installation. |
| `health-brain --version`, `status`, `doctor` | Version identifies the invoked binary. Status summarizes the active version, path and receipt. Doctor checks managed files, links, permissions and interrupted transactions, returning a nonzero exit with a specific recovery action on failure. These commands are local and read-only. |
| `health-brain update --check` / `update` | Check reports current and proposed versions and download sizes per component without installing. Update fetches only changed managed artifacts, including book-only releases. Preserve the recorded destination and install mode. Refuse downgrades, unsupported formats or incompatible sets. No background updates or local re-ingestion. |
| `health-brain uninstall [--dry-run]` | Preview or remove only receipt-owned, unchanged runtime files and links. Identify modified or foreign files and preserve them. A later clean install must work. |

Default to `~/.local/bin/health-brain`, versioned runtimes under `$XDG_DATA_HOME/health-brain/runtime` and receipts and recovery state under `$XDG_STATE_HOME/health-brain/install`, falling back to `~/.local/share` and `~/.local/state`. The managed pack has its own inventory. Only the publisher's bundled edition follows release updates. Preserve independently imported books, sources, overlays, reviews, exports, PDFs, settings and user-selected pins. Never delete a data directory. Uninstall keeps book data and its identity ledger; reinstall validates and reuses unchanged data. Preserve modified files in place and name any conflict; require the operator to resolve it or choose a different destination rather than moving it automatically.

Serialize mutations. Preflight conflicts, stage and verify the new version, then switch the active runtime and reconcile its receipt under a recoverable transaction. Record owned paths, file digests, link targets, version and destination. Fail closed on unsupported hosts, failed verification, unknown receipts or unowned collisions. An interrupted operation must be safely resumable without guessing ownership; the last good version must remain usable or recoverable. No unsigned fallback.

### 5. Prepare progressive source navigation

Build a compact, ordered directory of sections and units in the canonical export. Each entry carries a stable edition/revision-qualified handle, short heading path, parent, child count, first-page handle, adjacent handles and source anchor references. Do not inline child arrays, full text or page images. Support bounded local inspection of a section's children, a unit and its cited page without loading the entire book into the caller's context. Distinguish adjacent text from continuations. Navigation is available without embeddings, a graph, MCP or a running server.

A result with more children provides the next page handle; a leaf explicitly reports no more. Bind handles to the source revision and parent; reject mismatched or stale handles rather than drifting to another edition. [ADR-004](ADR-004-retrieval.md) consumes these handles for guided follow-ups. This milestone supplies source structure, not semantic ranking or generated answers.

## Acceptance and delivery

Deliver the Rust import/normalize workflow and a reviewed overlay for the 1892 revision, not a server. Validate from the original files, not from temporary audit outputs. For this snapshot, reconcile 1,465 scans, 1,380 Markdown pages and 7,489 segments. Require exactly one disposition per scan with reasons for exclusions. Check all 1,058 multi-page passages and round-trip non-ASCII offsets. A changed anchor must fail without modifying input or replacing a valid build.

| Source IDs (prefix omitted) | Required result |
|---|---|
| 0218–0219 | 0219 segment 1 continues 0218; the child subject starts at segment 2. |
| 0394–0396 | Separate lead, uterine and infant colic. |
| 1280–1287 | Lacerated wounds start at 1280 segment 2; contused wounds at 1285. |
| 1936–1943 | Distinguish false and true croup, preserving comparisons and the return to false croup. |
| 0196 | A plate label alone is not an article or treatment. |

### Lifecycle and navigation acceptance

- Exercise signed install, dry runs, repeated install, repair, version, status, doctor, update check, upgrade, uninstall and reinstall in disposable homes on each supported target. Compare user files and corpus digests before and after. Demonstrate custom paths, a foreign executable, a modified managed file, bad signature, partial download, competing updates and interruption at activation and receipt write. Failed operations cannot claim success or lose the last working installation.
- Run the exact one-line bootstrap in clean disposable homes against isolated signed test releases. Reject truncated bootstrap input, missing verification tools, a wrong signer and tampered assets before activation. Exercise modified-file uninstall followed by conflict-safe reinstall, and the explicit CLI-only path.
- With a small page limit, enumerate the widest section without duplication or omission. Bind pagination to revision, parent and last child. Open the child subsection of 0219 by handle, then its PDF 139 transcription, without returning the preceding general formula as part of the child excerpt. Verify the original offset, a stale handle refusal and explicit end of navigation.

## Consequences

A corrected edition can be rebuilt and reviewed without destroying the transcription. Editorial review costs more than splitting on headings, but a vector index cannot recover missing scope. Audit counts are snapshot checks, not limits on future books. [ADR-002](ADR-002-evidence-graph.md) defines what can be asserted from these units. Withholding a disputed relationship never excludes the source passage from search or relaxes scan review, reconstruction or coverage requirements.
