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

Rust cannot parse yet, so no stage is compared on real queries in this PR. What it checks for real: every family's
queries and every snapshot match up. The comparison and the list are tested on small made-up descriptions.

## Terms

- **Description**: the text Python's `describe` (`python/tests/planner/snapshot/__init__.py`) writes for a query: a
  `query:` section, then what each stage makes of it, up to the first error.
- **Section**: a header (`query`, `ast`, ...) and its text.
- **Stage**: `ast`, `type`, `plan`, `result`, in this order. Each owns the sections it can end in:

  | Stage | Sections |
  | --- | --- |
  | `ast` | `ast`, `parse error` |
  | `type` | `type` |
  | `plan` | `plan`, `annotation error`, `unsupported` |
  | `result` | `result`, `execution error` |

## Files

```text
rust/crates/nql-conformance/
  Cargo.toml            adds serde and serde_json
  unmatched.json        the list, generated; `{}` now
  src/
    lib.rs              what the crate does; the modules
    corpus.rs           reads the families of rust/corpus/corpus.json
    snapshot.rs         reads one .ambr file into descriptions
    description.rs      Description, Section, Stage; splits a description's text into sections
    describe.rs         Rust's description of a query, and which stages are built; none yet
    compare.rs          the first stage where two descriptions differ; the list: read, write, compare
    main.rs             the command
  tests/conformance.rs  the test on Python's snapshots
AGENTS.md               the command, in the Rust commands block
```

## How it works

1. **Read.** For each family of the corpus, read `test_<name>.ambr`. Reading is strict: a line that does not fit the
   format, or a line at a section's start that is no known header, fails with the file and line. So a new kind of
   section in Python cannot be skipped silently.
2. **Match up.** Snapshots are found by their `query:` section, never by the `# name:` line, which escapes the query.
   The family's queries and its file's snapshots must be the same multiset (`single(ys)` is in the `optional` family
   twice), and every `.ambr` file must belong to a family.
3. **Compare.** For each query, take the stages Rust has built, in order. At each, the section of Python and that of
   Rust must have the same header and text, or both be absent (the query ended earlier). The query's outcome is the
   first stage that differs, or a match.
4. **Check against the list.** `unmatched.json` maps family -> stage -> queries, sorted, where the stage is the first
   that differs. The test asserts that it equals what step 3 found, and reports: differences not listed, listed
   queries that now match, and queries listed under another stage.

`describe.rs` holds `BUILT`, the stages Rust has built (none yet), and `describe(query, catalog)`, which gives their
sections. The Syntax row adds `ast` to both; no other file changes as stages arrive. The comparison takes the stages
and the describing function as arguments, so its tests pass made-up ones.

## The command

```sh
cargo run -p nql-conformance                 # print each unlisted difference, Python's text and Rust's, and counts
cargo run -p nql-conformance -- --update     # write unmatched.json from what differs now
```

The test's failure message names the second. Any other argument prints the usage and fails.

## CI

No change: `cargo test --workspace` in the `rust` job runs the test. That job also runs for a PR that changes only
`python/`, so a Python change to a snapshot is checked against Rust.

## Not in this PR

- Divergences.
- The equivalence lists: no snapshot holds them; the executor row checks them.
- The plan doc's row, which still lists divergences here: the owner is asked about that page's edits separately.

## Checks

- The Rust commands of `AGENTS.md`, each feature alone as well.
- On copies of the real files: a deleted snapshot, a renamed family, a changed query, an extra `.ambr` file, an
  unknown section header each fail, and say where.
- Unit tests: multi-line queries, blank lines inside a section (error snippets have them), a query that ends in each
  kind of error; the comparison's match, differing text, differing header, a section only one side has; the list's
  three kinds of report and a write-read round trip.
- A throwaway `describe` that returns Python's own sections for all four stages gives 1,622 matches, and with one
  character changed gives one difference: this shows the whole path on the real files.
