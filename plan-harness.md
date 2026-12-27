# Plan: "Conformance harness" (into `rust-port`)

Branch `rust-conformance-harness`, from `origin/rust-port` (1fad341a, the corpus export). Squash-merged.

## Goal

`docs/directions/2026-12-09-rust-port.md`, "Keeping Rust correct" -> "Conformance", and the row "Conformance harness":
Rust reads Python's snapshots, builds the same description of each query and compares the text, stage by stage as the
port grows. A generated list names the snapshots Rust does not match yet; the test fails on an unlisted difference and
on a listed match.

Settled by the owner:
- The harness reads the `.ambr` files directly; the queries and their catalogs come from `rust/corpus/corpus.json`.
- Divergences (where Rust differs on purpose) are left to the Syntax PR, which brings the first real one.
- The crate is `nql-conformance`.

Rust cannot parse yet, so no stage of Rust's is compared in this PR. What is checked on the real files: every family's
queries and snapshots match up, every description is read without loss, and the comparison finds no difference when
Python's own descriptions stand in for Rust's.

## Terms

- **Description**: the text Python's `describe` (`python/tests/planner/snapshot/__init__.py`) writes for a query: a
  `query:` section, then what each stage makes of it, up to the first error.
- **Section**: a header (`query`, `ast`, ...) and its text.
- **Stage**: `ast`, `type`, `plan`, `result`, in this order. Each owns these sections:

  | Stage | Sections |
  | --- | --- |
  | `ast` | `ast`, `parse error` |
  | `type` | `type` |
  | `plan` | `plan`, `annotation error`, `unsupported` |
  | `result` | `result`, `execution error` |

  An `annotation error` or `unsupported` ends a query before it has a type; it is compared at `plan`.

## Files

```text
rust/crates/nql-conformance/
  Cargo.toml            serde and serde_json; a library besides the binary
  unmatched.json        the list, generated; `{}` now
  src/
    lib.rs              what the crate does; the modules
    corpus.rs           reads rust/corpus/corpus.json
    snapshot.rs         reads an .ambr file into the text of its snapshots
    description.rs      Description, Section, Stage: from text and back
    describe.rs         Rust's description of a query, and the stages Rust has built: none yet
    compare.rs          the stages where two descriptions differ; the same over the whole corpus
    unmatched.rs        the list: read, write, and how it differs from what was found
    main.rs             the command that writes the list
  tests/conformance.rs  the test on Python's snapshots
rust/Cargo.lock
AGENTS.md               the command, in the Rust commands block
```

## How it works

1. **Read the corpus.** An entry is a family or an equivalence list, a serde enum that rejects unknown keys, so a new
   kind of entry fails. The harness uses the families; the equivalence lists have no snapshots.
2. **Read the snapshots.** Family `x` has `test_x.ambr`; every `.ambr` file belongs to a family. The reader splits
   lines on `\n` only, and fails on a line that does not fit the format.
3. **Split a description into sections.** At column 0, a line that is not blank is a known header; a blank line belongs
   to its section (Python's `textwrap.indent` leaves blank lines alone); every other line starts with two spaces.
   `type`, and a one-line `query`, are written on the header's line. The reader asserts that writing the sections back
   gives the same text, so a change of the format in Python fails here.
4. **Match up.** A snapshot is found by its `query` section, never by its `# name:` line, which escapes the query. The
   family's queries and the snapshots' are the same multiset (`optional` has `single(ys)` twice).
5. **Compare.** For each query and each stage Rust has built, the sections of Python and Rust have the same header and
   text, or both are absent. Every stage that differs is recorded, not only the first: a query whose plan text differs
   can still lose its result later, and that must show.
6. **Check against the list.** `unmatched.json` maps family -> query -> the stages that differ, as one string:

   ```json
   {
     "values": {
       "{a: 1, b: a + 1}": "plan result",
       "{x: 1}": "plan"
     }
   }
   ```

   One line per query, so progress on a query is a one-line diff. Families and queries are sorted, a query once. The test
   asserts that the file's text is what `update` would write now, and names each query that is not listed but
   differs, is listed but matches, or is listed with other stages.

`describe.rs` holds `BUILT`, the stages Rust has built (none yet), and `describe(query, catalog)`, which gives their
sections; `catalog` is the catalog's name. The Syntax row adds `ast` to both, and nothing else in the harness changes
as stages arrive. The comparison of two descriptions is a pure function. The pass over the corpus takes the stages and
the describing function, so that a test can pass its own.

## The command

`cargo run -p nql-conformance -- update` writes `unmatched.json`. The test's failure message names it. Any other
arguments print the usage and fail.

## CI

No change: `cargo test --workspace` in the `rust` job runs the test. That job also runs for a PR that changes only
`python/`, so a Python change to a snapshot is checked against Rust.

## Not in this PR

- Divergences.
- Printing a query's differences, Python's text beside Rust's: the Syntax row adds it, when there is text to look at.
- A panic in Rust's stages as a difference rather than the end of the run: nothing can panic yet. The first row with a
  partly built stage adds it.
- The equivalence lists' own check: the executor row.
- The plan doc's row, which still lists divergences here: the owner is asked about that page's edits separately.

## Checks

- The Rust commands of `AGENTS.md`, each feature alone as well.
- `tests/conformance.rs`, on Python's real files: the list is current; and, with Python's own descriptions given as
  Rust's for all four stages (looked up by catalog and query: one query can be in families on different catalogs),
  nothing differs, while one changed character gives exactly that query and stage.
- Unit tests, on small made-up text: a multi-line query, blank lines in a section, each kind of error; an unknown
  header and a wrong indent fail; two descriptions that match, differ in text, differ in header, and where one side
  lacks the section; the list's three kinds of report, and writing then reading it.
- By hand, on copies of the real files: a deleted snapshot, a renamed family, a changed query and an extra `.ambr` file
  each fail and say where.

## Review

Reviewed on 2026-12-27 by a fresh reviewer, with a throwaway reader on all 1,622 snapshots: every description splits
and writes back identically, and the multisets agree. Its findings are folded in above. Taken differently: panics and
printing are left out rather than built, since nothing can exercise them yet.
