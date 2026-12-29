# Spike review tools

Throwaway scripts the Fable reviewers wrote for the differential checks in
`rust/SPIKE.md` ("Reviews by area"). Kept so the checks can be rerun;
paths inside them point at the scratchpad they were written in and need
adjusting. Not maintained.

- `c1-parser/`: `deep.py` depth probes (255–2,000,000 levels, 34 shapes);
  `mut.py` mutates `.ambr` snapshots to check the harness detects it;
  `fuzz3.py` an early grammar-based generator (superseded by
  `python/tools/parse_diff.py`).
- `c4-builder/`: compares Rust and Python on plans, errors, every
  reachable node's source span and every AST node's type (`batch.rs` is a
  batch subcommand added to a scratch copy of `nql-cli`; `pybatch.py` the
  Python side; `mut.py` AST-fragment mutation; `tmpl.py` templated
  `group`/optional/cast queries; `cmp.py`, `cmp.sh`, `tally.py` compare).
- `c5-executor/`: random typed values through the result JSON writer
  against `json.dumps`, and float formatting against `repr`.
- `c6-tooling/`: `raw.py` and the Rust files dump the tooling JSON
  (plan graph, type spans, schema) unsorted, to compare key order with
  Python's dicts; `hand.py` hand-made value-writer cases.
- `c7-bridge/`: `cmp.mjs` strict raw comparison of the Pyodide and wasm
  bridges (since built into the snapshot test as `strictCompare.mjs`);
  `gen.mjs` glue-instance reuse probe; `nan.mjs`, `depth.mjs` probes.
- `rebase/`: the rebase's reviews. `executor/`: `gen.py` calls Python's
  executor helpers on random values and `diff_tmp.rs` replays them in
  Rust (100,000 cases); `gen_mut.py` breaks the shapes. `syntax/`: token
  and postfix-chain fuzzers around `parse_probe.py`.
  `builder/`: `run.sh` compares, for a file of queries, error, type, plan
  text, every node's span and every AST node's type and plan node
  (177,000 queries); `stack.py` and `frames.py` measure the stack per
  construct; `blow.py` times types that double at each step.
  `tooling/`: checks of `rust_diff.py` itself. `fab.py` and `fab2.py` feed
  it made-up Rust outcomes, which it must not explain away; `kw.py`
  compares parse errors after renaming keywords; `probe*.py` and `full.py`
  run it on hand-written queries, optionally with Python's operators
  computing 64-bit results; `plant*.py` plant parser bugs. `shared-types.patch`: finding 1 in
  `rust/SPIKE.md`.
