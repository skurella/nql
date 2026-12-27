# Notes: the row "Types and catalog interfaces" of the Rust port

Working notes, not for merging. Checked against `origin/rust-port` 886627a
and `origin/main` e9b2b33.

## Split

The owner: 1 and 2 are one PR, split again if it is too big.

1. **Types.** Alignment, axis, cardinality, primitive / struct / list types,
   comparing and composing them, first lists, type text. Also corrects the
   plan page and `lib.rs`.
2. **Values.** `Value` with types as values and error values, the machine
   representations, whether a value has a type.
3. **Catalog interfaces.** Schema catalog, type catalog with conversions,
   signatures and the choice of one, scalar functions, aggregates, the
   function catalog. Functions that build plan nodes are the Builder row's.

No stage for the conformance harness: it compares a query's type, which
needs the builder.

## Working design

- `Alignment` is a shared pointer to its origin; two are equal when they are
  the same pointer. A map keyed by alignments holds them, so no address is
  reused while it lives.
- `==` on types compares alignments and `?`. Python uses two looser
  comparisons only: without alignments (node checks), and without
  alignments or `?` (`common_type`).
- The type text (`TypeFormatter`) is in Python's `planner/lqp/format.py`;
  in Rust it is in `types`, since it uses no plan.
- A type as a value is a fifth machine representation, beside bool, i64,
  f64 and text.

## What will change the interfaces later

- #192, #194, #195, #204 (on `main`, not on `rust-port`): add `cast_to`,
  `type_syntax` and a depth limit on `first_error`. They change no catalog
  interface. Not ported here.
- #205 (open): only adds conversions to the default type catalog.
- #189 (open, draft): declares signatures by type patterns with a variable
  `T`, and replaces the aggregate's own signature lookup. It would reshape
  the third PR's aggregates and signatures, not the first two.
