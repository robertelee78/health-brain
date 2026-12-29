# health-brain

A Rust CLI for inspecting evidence in historical medical texts. These texts
describe historical practice, not current medical advice.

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
