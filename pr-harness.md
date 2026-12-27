The check that keeps Rust equal to Python as the port grows: `nql-conformance` reads Python's snapshots, asks Rust for its description of the same query, and compares the two texts stage by stage. The stages are `ast`, `type`, `plan` and `result`.

Rust has built no stage yet, so nothing of Rust's is compared in this pull request. The next rows of the plan each add their stage to `describe.rs`, and the check starts to apply to it.

## How it works

1. `corpus.rs` reads the query families from `rust/corpus/corpus.json`. `snapshot.rs` reads the `.ambr` file of each, and `python.rs` pairs them up: every query has its snapshot and every snapshot its query.
2. `description.rs` splits a snapshot's text into its sections and checks that writing them back gives the same text. A new kind of section in Python therefore fails here and is not skipped.
3. `compare.rs` compares Python's section with Rust's at each stage Rust has built, and records every stage that differs.
4. `unmatched.json` lists what differs, one line per query:

   ```json
   {
     "values": {
       "{x: 1}": "plan"
     }
   }
   ```

   The test fails when the list is not what the comparison finds: a query that starts to differ, one that now matches, or one that differs at other stages. `cargo run -p nql-conformance -- update` rewrites the list. It is empty now.

`cargo test` runs this in the `rust` job, which also runs for a pull request that changes only `python/`.

## What the test shows today

On the real files, 1,622 snapshots: queries and snapshots pair up, every description is read without loss, nothing differs when Python's own descriptions stand in for Rust's, and one changed character is found at its query and stage.

## The plan's page

It drops the rows that have landed: "Workspace and CI", "The corpus as JSON" and "Conformance harness". "The playground's tests take their bridge" moves to the `rust-port` table, since it reads `rust/corpus/corpus.json`, which is only on this branch. What this pull request leaves for later is in the rows that will do it.

## Left for later rows

- Divergences, where Rust differs from Python on purpose, and printing Python's text beside Rust's for a query: Syntax, which has the first of both.
- Recording a panic in Rust, or a malformed description from it, as a difference; today it stops the run: Builder.
