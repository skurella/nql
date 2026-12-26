# Plan: "Corpus export" (second Rust PR into `rust-port`, stacked on "Rust workspace and CI" #171)

Branch `rust-corpus-export`, from `rust-workspace-and-ci`. Squash-merged into `rust-port`.

## Goal

The plan doc (`docs/directions/2026-12-09-rust-port.md`, "Keeping Rust correct" → "The corpus as JSON",
and groundwork row "The corpus as JSON"): "The test catalogs, the families and the equivalence lists
are Python code, and so is the playground's sample catalog. A Python tool writes them to a committed
JSON file, kept current by a test, which Rust reads." The orchestrator moved this from groundwork on
`main` to `rust-port`: `python/tools/export_corpus.py`, its test
`python/tests/tools/test_export_corpus.py`, and the export under `rust/corpus/`. Python on `rust-port`
changes only through catch-up merges of `main`; each catch-up regenerates the export. Owner decided:
JSON, not YAML.

Readers of the export:
- The conformance harness (next PR): for each family, its queries, its catalog, and which
  `.ambr` file holds its snapshots (it reads Python's `.ambr` snapshots directly, spike decision 1).
- `stdlib`'s tests (row "Standard types…"): every catalog's values conform to their types.
- Later, the builder/executor via the harness, and the `nql-wasm` row's playground test (catalogs,
  incl. `sample`).

Constraint from `AGENTS.md`: "A fact lives in the object it describes… not a naming convention (a
list name's suffix), a string to look up, or a scan of module globals." The spike's exporter scans
`vars(catalogs)` for `build_*_catalog`, `vars(queries)` for family variable names and the
`_EQUIVALENCES` suffix, and `vars(module)` of each snapshot test. This plan avoids every one.

## Files

```text
python/tools/export_corpus.py              the exporter; `uv run python tools/export_corpus.py`
python/tests/tools/__init__.py             empty (each test directory has one)
python/tests/tools/test_export_corpus.py   the committed export equals what the exporter writes now
rust/corpus/corpus.json                    the export
.github/workflows/ci.yml                   a PR touching rust/corpus/ is not rust_only
```

## The export (`rust/corpus/corpus.json`)

```json
{
  "catalogs": {
    "casts": [ {"name": "...", "type": T, "value": V}, ... ],
    "optional": [...],
    "sample": [...],
    "university": [...]
  },
  "families": [
    {"test": "test_values", "catalog": "university", "queries": ["42", "0", ...]},
    ...
  ]
}
```

- **catalogs**: keyed by name, sorted. Each a list of its entries in `catalog.names()` order.
- **A type** `T` = `{"element": E, "cardinality": [{"alignment": A, "optional": bool}, ...], "optional": bool}`;
  `E` = `{"primitive": "int"}` or `{"struct": [{"name": "...", "type": T}, ...]}` (field order kept).
- **An alignment** `A` is a string naming one alignment of the catalog: its `CatalogEntry` path; a
  second, third… distinct alignment object with the same path is `path#2`, `path#3`, in the order
  the writer meets them (the `casts` and `optional` catalogs make one per axis). Equal strings within
  one catalog = one alignment. (Spike decision 8.)
- **A value** `V` is plain JSON, read by its type: `null`, `true`/`false`, ints as JSON integers of any
  size (`casts` holds 2^53 + 1; serde_json reads it exactly as i64/u64), floats as Python's
  `json.dumps` writes them (always with `.` or `e`, so `1.0` stays a float to serde_json), text,
  lists, objects in field order. The spike wrapped floats as `{"float": x}`; not needed: the type says
  float, and `json.dumps` never writes a float as `1`. NaN and ±inf are not JSON: `allow_nan=False`,
  so the exporter fails if a catalog ever holds one (none does), and that catch-up decides an
  encoding.
- **families**: in `tests.queries.FAMILIES` order (definition order, the registry `Queries` keeps).
  - `test`: the snapshot test module that tests the family, whose snapshots are
    `tests/planner/snapshot/__snapshots__/<test>.ambr`. Found without scanning globals: import each
    module of the `tests.planner.snapshot` package (as `test_every_family_has_a_test` does) and read
    which family its `query_test(...)` call added to the registry `snapshot.tested` (set difference
    before/after the import; exactly one per module, except `test_every_family_has_a_test`, which
    adds none and is skipped because it adds none, not by name).
  - `catalog`: the catalog's name, from the exporter's explicit table
    `CATALOGS = {"university": build_university_catalog, "optional": build_optional_catalog,
    "casts": build_casts_catalog, "sample": make_catalog}` (`sample` is
    `web/python/sample_catalog.py`'s `make_catalog`, imported via `sys.path`). A family whose
    builder is not in the table is an error naming its first query, so a new catalog on `main`
    fails the test at the catch-up until it is added.
  - `queries`: as written.
- **Text**: `json.dumps(corpus, indent=2, ensure_ascii=False, allow_nan=False) + "\n"`, UTF-8.

**Equivalence lists are left out** (question 1 below).

## The exporter (`python/tools/export_corpus.py`)

Module docstring: what it writes, for whom, how to run it. Functions, each small:
`TypeWriter` (alignment names per catalog, keeps alignment objects alive so `id`s are stable),
`value_json`, `catalog_json(catalog)`, `family_tests() -> dict[Queries, str]`, `build_corpus()`,
`corpus_text()`, `main()` (writes the file). Types annotated; passes ruff, ruff format, pyright
(strict as the repo configures).

## The test (`python/tests/tools/test_export_corpus.py`)

`test_corpus_is_current`: the committed file's text equals `corpus_text()`; on failure the message
says to run `uv run python tools/export_corpus.py` from `python/`. One test; the exporter's own
asserts cover the rest (every family has one snapshot test and a known catalog).

## CI

The freshness test runs in the `python` job, which a `rust_only` PR skips. So `rust_only` becomes
false when any file under `rust/corpus/` changes (a hand edit of the export must run the test):

```sh
rust_only=$(only '^rust/|\.md$')
if grep -q '^rust/corpus/' <<<"$files"; then rust_only=false; fi
```

with a comment. (`python_only` stays as is; the export changes with `python/`.) AGENTS.md's CI
paragraph: add "(except `rust/corpus/`)" where it says a PR changing only `rust/` skips the Python
job.

## AGENTS.md

One fact, in the `rust/` layout line or the commands: `rust/corpus/corpus.json` is written by
`python/tools/export_corpus.py`, and a change to Python's queries or catalogs reruns it (the test
fails otherwise). Nothing else.

## Questions for the owner

1. **Equivalence lists.** The plan doc puts them in the export. On `main` they are found only by name
   (`PIPE_EQUIVALENCES`, …; the playground snapshot test scans `vars(queries)` for the suffix), and
   which kind each is ("same type, plan and result" or "same type and result") is written only in a
   comment. Options: (a) leave them out now, and a groundwork PR on `main` makes each a registered
   object with a name and its kind (as `Queries` registers itself in `FAMILIES`), which a catch-up
   then exports; (b) the exporter imports each list by hand, with its kind by hand: a new list on
   `main` is silently missed; (c) scan for the suffix, as the playground test does: breaks the
   rule. Recommendation: (a). No Rust row before the executor needs them.

## Verification

- `uv run python tools/export_corpus.py` then `uv run pytest tests/tools -q`; the full Python chain
  (ruff, format, pyright, pytest -n auto).
- Sanity of the export: counts (families = `len(FAMILIES)`, queries = sum), every family's `.ambr`
  file exists, and every family query appears as `# name: <test>[...` in it (spot-check; the harness
  does the real matching).
- Each alignment string in a type parses as `path` or `path#N`; for `casts`, the number of distinct
  alignment strings equals the number of distinct alignment objects.
- The `only` evaluation for: `rust/corpus/corpus.json` alone (rust_only false); `rust/` other files
  alone (true).


## Revision 1 (after review round 1 and the owner's decisions)

Owner decisions since: groundwork on `main` first — landed as #173 (d959de0): `Queries(name, catalog, queries)`,
`Equivalences(name, kind, catalog, pairs)` with `EquivalenceKind` ("same type, plan and result" / "same type and
result"), both registered in `tests.queries.CORPUS` in definition order, names unique; `tests.catalogs.Catalog(name,
build)` and `CATALOGS` (university, optional, casts); a family's snapshot test is `test_<name>` in
`tests/planner/snapshot/test_<name>.py` (so its snapshots are `__snapshots__/test_<name>.ambr`). The harness reads
`.ambr` files directly (owner confirmed). This PR starts after the catch-up brings #173 to `rust-port`.

Replaces the sections above where they conflict:

- **Export shape:**
  ```json
  {
    "catalogs": {"casts": C, "optional": C, "sample": C, "university": C},
    "corpus": [
      {"family": "values", "catalog": "university", "queries": ["42", ...]},
      {"equivalences": "pipe_equivalences", "kind": "same type, plan and result", "catalog": "university",
       "pairs": [["q1", "q2"], ...]},
      ...
    ]
  }
  ```
  `corpus` in `CORPUS` order; an entry's first key says what it is and holds its name (`family` or `equivalences`).
  `kind` is the `EquivalenceKind` value text. No `test` field: the snapshot file follows from the name by the
  convention #173 asserts. Catalog names come from `Catalog.name`; `sample` is `web/python/sample_catalog.py`'s
  catalog, named in the exporter (it is the site's, not the corpus's).
- **A catalog** `C` = `{"alignments": [{"path": "..."}, ...], "entries": [{"name", "type", "value"}, ...]}`.
  An axis's `"alignment"` is an index into `alignments` (review 8: no `path#N` string convention). Alignments are
  listed in the order the writer meets them.
- **Values** read by type, plain JSON (no `{"float": x}`), `allow_nan=False`. The exporter asserts each entry's value
  conforms to its type (`tests.type_checked_executor.conforms`), that every value at a float position is a Python
  `float` and at an int position an `int` (not `bool`) within i64. So a later catalog that breaks the encoding fails
  at the catch-up (review 9).
- **No snapshot-module discovery** (review 1 is moot): everything comes from `CORPUS`, `CATALOGS` and the sample
  catalog; the test runs in-process.
- **Imports** (review 4, 5): insert `PYTHON_DIR` and `web/python` into `sys.path` explicitly (as `querydiff.py`
  does); import the sample catalog with `importlib.import_module("sample_catalog")` typed `Any` (no pyright
  config change).
- **CI** (review 11): capture grep's status as `only()` does (status 2 fails the job); comment that a
  corpus-touching PR also runs the `web` unit tests (harmless).
- **Run command** (review 12): in the exporter docstring and the test's failure message; AGENTS.md gets one line
  under Common commands, nothing in the layout line.
- **Plan doc** (review 2): move the row "The corpus as JSON" from the `main` groundwork table to the `rust-port`
  table (Delivers: the exporter, its test and the export; Checked by: its test; After: Workspace and CI, and the
  catch-up of #173), and correct "After" cells that name it. Equivalence lists are in the export, so that text
  stays true. The row "The playground's tests take their bridge" is the orchestrator's (told).
- **Review 6, 7** belong to the harness: it locates `test_<name>.ambr` and matches each query by the body's
  `query:` section, not by the `# name:` id.


## Revision 2 (round 2, final; all minor)
1. Entries: `{"name", "catalog", "queries"}` (family) and `{"name", "kind", "catalog", "pairs"}` (equivalence list), told apart by `queries` vs `pairs`; no key-order meaning.
2. Only the i64-range assert beyond `conforms` (which already checks exact Python types).
3. The moved plan-doc row and the harness row say "every family query"; equivalence lists are first used by the executor and `nql-wasm` rows.
4. Exporter docstring: a reader derives an equivalence list's queries as each query of its pairs once, in first-occurrence order (`Equivalences.queries`).
5. Assert `"sample" not in CATALOGS`.
6. `sys.path` inserts happen inside the corpus-building function (web/python) and the script entry (PYTHON_DIR), not at import.
7. Note for the "Standard types" row: `timestamp` is a default primitive on main (ISO text values); no catalog uses it yet.
8. The moved row's "After" cell: "Workspace and CI; the catch-up that brings #173 (families and equivalence lists as objects)".


## Revision 3 (2026-12-26, rechecked against `main` at 421bec8a; not reviewed yet)

`main` changed how types are held (#170 "List types nest", #175 "Types are values"). An `NqlType` is now a
`kind` (`PrimitiveType`, `StructType` or `ListType(alignment, item)`) and `optional`; element and cardinality
are only a view computed from it. The `element` + `cardinality` type encoding above is replaced:

- **A type** `T` nests as `NqlType` does. One key names the kind, beside `optional`:
  - `{"primitive": "int", "optional": false}`
  - `{"struct": [{"name": "f", "type": T}, ...], "optional": false}`
  - `{"list": {"alignment": 0, "item": T}, "optional": false}`

  Example, `xss` of the casts catalog (`list(list(int))`), which has two alignments:
  `{"list": {"alignment": 7, "item": {"list": {"alignment": 8, "item": {"primitive": "int", "optional": false}},
  "optional": false}}, "optional": false}` (the indexes are illustrative).
- **Alignment indexes** are given in the order a walk of the catalog's entries meets them: a list before its item,
  struct fields in order.
- **Values:** no catalog holds a type as a value (`TypeValue`) or an `ErrorValue`. `json.dumps` raises on either, so
  a later catalog that holds one fails at the catch-up, and its encoding is decided then. `main`'s
  `nql.values.to_json_value` is not used: it writes a type as its text, which could not be told from a text value.
- `conforms` is still in `tests/type_checked_executor.py`; `CORPUS`, `CATALOGS`, `Queries` and `Equivalences` are
  unchanged. The rest of Revisions 1 and 2 stands.

Before coding: review this revision once against `rust-port` after the catch-up has landed.
