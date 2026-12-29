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
  a filter over `customer @ (A,)` gives `customer @ (A',)`, `flatten` and a
  `->` step that joins lists mint one for the joined list, and `group`
  mints one for its groups and one for `value`. A list literal mints one
  for its list and for each axis of its elements. `single` mints one for
  the first list on each path into the element it gives: the element's
  own first axis when it is a list, otherwise the first axis of each
  nested list field. Those lists leave the rows of the folded list they
  were in; lists that shared an alignment share the fresh one, and the
  lists inside them keep theirs.

An alignment records its *origin*: the catalog entry it belongs to, or
what an operator minted it as (a filter's rows or a joined list, `group`'s
groups, `group`'s `value`, a list literal's lists, the lists of the
element `single` picked). Each minted alignment
is minted by exactly one node, found by walking the plan.

A reference mints nothing, so an alignment may repeat in a cardinality:
in `courses->{nested: courses}`, `nested` is at `(A, A)`. Alignments are
never compared to decide which rows two values pair by; the scope
decides that ([lifts](lifts.md#pairing-by-position)).

An alignment holds nothing that points into the plan, so it is
immutable, and alignments compare by object identity. A test checks
over the query corpus that each minted alignment is minted by exactly
one node; tooling can index which node minted an alignment when it
needs to.

A future extension is pre-paid by this shape:

- **Alignments can carry metadata.** An alignment records only its
  origin. It is the natural place to hang row-count estimates,
  ordering flags, and similar facts the optimizer will want.

What an equal alignment should guarantee, and the work planned on it,
is in the direction
[alignment identity](../directions/2026-11-23-alignment-identity.md).
