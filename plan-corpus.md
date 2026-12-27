# Plan: "Corpus export" (into `rust-port`)

Branch `rust-corpus-export`, from `origin/rust-port` (dc2d33eb, the first catch-up). Squash-merged. This text
replaces the earlier drafts and their revisions, which are in this branch's history.

## Goal

`docs/directions/2026-12-09-rust-port.md`, "Keeping Rust correct" -> "The corpus as JSON": the test catalogs, the
families, the equivalence lists and the playground's sample catalog are Python code; a Python tool writes them to a
committed JSON file, kept current by a test, which Rust reads.

Settled by the owner: JSON, not YAML; the tool, its test and the export live on `rust-port`; the conformance harness
(the next PR) reads Python's `.ambr` snapshots directly, so the export holds no snapshot text. Python on `rust-port`
otherwise changes only through catch-ups, and each catch-up regenerates the export.

Who reads the export:

| Reader | Needs |
| --- | --- |
| Conformance harness (next PR) | each family's name (its snapshots are `test_<name>.ambr`), catalog and queries |
| `stdlib` (types, operators) | every catalog entry's type and value |
| Executor | the equivalence lists, with what each pair shares |
| `nql-wasm`'s playground test | all of the above, in definition order, and the sample catalog |

## Files

```text
python/tools/export_corpus.py              the exporter
python/tests/tools/__init__.py             empty
python/tests/tools/test_export_corpus.py   the committed export is what the exporter writes now
rust/corpus/corpus.json                    the export
.github/workflows/ci.yml                   a change under rust/corpus/ runs the Python job
AGENTS.md                                  one line: when to rerun the exporter; the CI paragraph
```

## The export

```json
{
  "catalogs": {
    "casts": {
      "alignments": ["casts", "casts"],
      "entries": [
        {
          "name": "ys",
          "type": {
            "kind": {"list": {"alignment": 0, "item": {"kind": {"primitive": "int"}, "optional": false}}},
            "optional": true
          },
          "value": [1, 2]
        }
      ]
    }
  },
  "corpus": [
    {"name": "values", "catalog": "university", "queries": ["42", "0"]},
    {
      "name": "pipe_equivalences",
      "kind": "same type, plan and result",
      "catalog": "university",
      "pairs": [["count(students | it)", "count(students)"]]
    }
  ]
}
```

- **`catalogs`**, by name: the ones in `tests.catalogs.CATALOGS`, in its order, then `sample`, the playground's
  (`web/python/sample_catalog.py`). The exporter asserts `CATALOGS` has no `sample`.
- **`entries`** in registration order (`SchemaCatalog.names()`).
- **A type** has the two fields of `NqlType`, `kind` and `optional`. A kind has one key, which says what it is:
  `primitive` (its name), `struct` (a list of `{"name", "type"}`) or `list` (`{"alignment", "item"}`).
- **An alignment** is an index into the catalog's `alignments`, so two lists share an alignment exactly when they
  have the same index. The list holds each alignment's `CatalogEntry` path; several may have the same path. The
  exporter asserts that every alignment's origin is a `CatalogEntry`. Indexes are
  given as a walk of the entries meets them: a list before its item, struct fields in order.
- **A value** is plain JSON and is read by its type. The exporter asserts that each value conforms to its type
  (`tests.type_checked_executor.conforms`; an int where the type is float fails it) and that every int fits 64 bits.
  `json.dumps` with `allow_nan=False` raises on NaN and infinities, and always on a type or an error as a value. So a
  later catalog this encoding cannot hold fails at its catch-up. A reader needs 64-bit ints: `JSON.parse` in
  JavaScript rounds the casts catalog's 9007199254740993.
- **`corpus`** in the order of `tests.queries.CORPUS`: a family has `queries`; an equivalence list has `kind` (the
  text of its `EquivalenceKind`) and `pairs`. A reader that wants an equivalence list's queries takes each query of
  the pairs once, in order, as `Equivalences.queries` does.
- **Text:** JSON indented by 2, `ensure_ascii=False`, UTF-8, a final newline. A list or object that fits in 100 columns
  is on one line, for reading on GitHub: about 2,700 lines, against 3,700 from `json.dumps(indent=2)`, which gives the
  type `int` four lines. A small function does this; lists of queries and of entries always have one item per line.

## The exporter

Small typed functions, `match` on kinds as `nql/types/type.py` does; the encoding is described once, in the module
docstring. Run as a script it writes the file. `python/` is importable under `uv run` already. `web/python` goes on
`sys.path` only while the sample catalog is loaded, through `importlib.import_module` typed `Any` (pyright does not
resolve that folder). It refers to no page in `docs/directions/`.

## The test

`test_corpus_is_current` compares the committed text with what the exporter writes now, in-process. Its failure
message gives the command to run.

## CI

The Python job, which runs that test, is skipped for a PR that is `rust_only`, so a hand edit of the export would go
unchecked. `rust_only`'s pattern becomes `^rust/(crates/|[^/]+$)|\.md$`: the crates and the files at the top of
`rust/`. Any other folder, `rust/corpus/` included, runs the Python job (and the web unit tests; the site build stays
skipped, as `python_only` covers all of `rust/`). The comment says why.

## AGENTS.md

- After "A Python change that alters what any query plans…": a change to `tests/queries.py`, `tests/catalogs.py` or
  the sample catalog reruns `uv run python tools/export_corpus.py`.
- The CI paragraph: what makes a PR Rust-only now excludes `rust/corpus/`.

## Not in this PR

- The plan doc. Its groundwork table still lists "The corpus as JSON", and a direction page drops work that has
  landed. Editing a direction page needs the owner's word, and the catch-up session has a PR open for that page's
  facts: ask the owner when asking to open this PR.

## Checks

- The Python chain; `ci.yml` parses; the `only` function evaluated for `rust/corpus/corpus.json`, a crate file,
  `rust/Cargo.toml`, `rust/x.md`, and `rust/` with `python/`.
- The export read back with a short throwaway script: the counts of entries, families, pairs and queries equal
  Python's; rebuilding each type from the JSON gives one `same_type` accepts apart from alignments; two axes share an
  index exactly when Python has one alignment object.
- A mutation of `queries.py`, of a catalog value, and of the committed file each makes the test fail.

## Review

Reviewed on 2026-12-27 against dc2d33eb with a throwaway exporter; its findings are folded in above. One left as is: a
corpus entry is told apart by having `queries` or `pairs`, without a tag. For the harness: the `optional` family holds
`single(ys)` twice, so one query text has two snapshots.
