Rust needs the test corpus that Python's tests run: the catalogs, the query families and the equivalence lists, plus the playground's sample catalog. They are Python code, so `python/tools/export_corpus.py` writes them to `rust/corpus/corpus.json`, and a test fails when that file is stale. A catch-up that changes any of them reruns the tool.

The conformance harness, which comes next, reads Python's snapshots from the `.ambr` files, so they are not in this file.

## The file

- **`catalogs`**: `university`, `optional`, `casts` and `sample`, each with its entries' types and values. A type nests as `NqlType` does:

  ```json
  {"name": "cohort", "type": {"kind": {"primitive": "int"}, "optional": false}}
  ```

  A list names its alignment by an index into its catalog's `alignments`, so two lists share an alignment exactly when they have the same index. Paths cannot serve as the identity: every alignment of the casts catalog has the path `casts`.
- **`corpus`**: 20 families and 6 equivalence lists, in the order `tests/queries.py` defines them. An equivalence list says what its pairs share, e.g. `"kind": "same type, plan and result"`.
- **Values are plain JSON, read by their type.** The tool fails on a value this cannot hold: one that does not have its type, an int beyond 64 bits, NaN, an infinity, or a type or an error as a value. JavaScript's `JSON.parse` rounds the casts catalog's 9007199254740993, so the web tests must not read catalog values that way.
- **Layout.** A list or object that fits in 100 columns is on one line, for reading on GitHub: 2,972 lines, against 3,884 from `json.dumps(indent=2)`.

## CI

The Python job checks that the file is current, so a PR that touches `rust/corpus/` is no longer Rust-only. Only `rust/crates/` and the files at the top of `rust/` are.

## Checked by hand

- A checker that shares no code with the tool compared the file with Python: types, which lists share an alignment, values with int and float told apart, and order.
- A small serde reader that rejects unknown fields read the whole file.
