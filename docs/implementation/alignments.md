---
type: implementation
title: "Alignments"
summary: "An alignment marks where one list level of a value comes from: a catalog entry, or the operator that minted it."
---

# Alignments

An **alignment** is a compiler-created token, with no runtime payload,
that marks where one list level of a value comes from. It says nothing
about which rows a list holds. Alignments come from two places:

- The catalog has one per table and one per nested list field,
  created with the catalog entry. They last for the catalog's lifetime:
  every `ScanNode` of the table surfaces them, and a nested field's
  alignment is shared by that field's list in every parent row.
- An operator that changes a row set mints a fresh one for its output:
  a filter over `customer @ (A,)` gives `customer @ (A',)`, and `group`
  mints one for its groups and one for `value`. A list literal mints one
  for its list and for each axis of its elements.

An alignment records its *origin*: the catalog entry it belongs to, or
what an operator minted it as (a filter's or `flatten`'s rows, `group`'s
groups, `group`'s `value`, a list literal's lists). Each minted alignment
is minted by exactly one node, found by walking the plan.

A reference mints nothing, so an alignment may repeat in a cardinality:
in `courses.{nested: courses}`, `nested` is at `(A, A)`. Alignments are
never compared to decide which rows two values pair by; the scope
decides that ([lifts](lifts.md#pairing-by-position)).

An alignment holds nothing that points into the plan, so it is
immutable. Which node minted an alignment is a fact about the plan; a
walk finds it, and tooling can index it when needed. Alignments
compare by object identity, and a test checks over the query corpus
that each minted alignment is introduced by exactly one node.

A future extension is pre-paid by this shape:

- **Alignments can carry metadata.** An alignment records only its
  origin. It is the natural place to hang row-count estimates,
  ordering flags, and similar facts the optimizer will want.

What an equal alignment should guarantee, and the work planned on it,
is in the direction
[alignment identity](../directions/2026-11-23-alignment-identity.md).
