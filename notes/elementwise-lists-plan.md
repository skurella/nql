# Plan: elementwise operators between lists

Working notes for the alignment work after #124. Not for merging.

## Settled by the owner

- Equal cardinality means equal shape: the same number of elements at every
  depth for every child, in the same order, so an elementwise operation is
  possible.
- Structural alignment identity (an alignment records its origin) is the target;
  a rewrite may declare two alignments equal. Representatives / union-find are
  deferred (stale branch `alignment-representatives`).
- Sharing repeated lifts: "Let's see the code, it'd be nice if it's not too
  complex. Otherwise we'll do that in an optimization."
- Elementwise operators between lists: wanted ("For sure").
- For enclosing context K: support K++A with K, K with K++B, and K++C with K++C.

## Branches (pushed, stacked, one commit each, last rebased before #141)

- `lift-regroup-mints-alignment` (d3031c0): a lift with
  0 < zip_depth < len(donor cardinality) mints `Minted.REGROUPED`: it freshens
  the producer's axis at zip_depth if one exists, otherwise the first axis of
  each nested list field of the element. Corpus queries
  `degrees.{y: years, w: degrees.{o: y.year, i: years.year}}` and
  `degrees.{d: it, x: degrees.{o: d.years.year, i: years.year}}`; test
  `test_equal_cardinality_has_equal_shape`. Fixes a bug on main.
- `share-repeated-lifts` (5bf235a): builder memo
  `_lifts[(producer, donor, zip_depth)]`, keeping the first read's span.
- `pointwise-between-lists` (e0c4b0f): `_visit_binary_expr` accepts two list
  operands with `same_cardinality`; error for different rows suggests a
  projection. Tour example
  `customers.orders.items.price * customers.orders.items.quantity`.

## Open decisions for the owner

1. PR split. Recommendation: the lift fix and lift sharing together in one PR
   now; elementwise operators stacked on it.
2. Field access and operators: through every list axis, or at most one?
   Recommendation: at most one.
3. In the K rule, are A, B and C single axes or sequences of axes?

## Rebase work when resuming

- Main gained #141, #142, #145, #149, #150, #91, #163 since the last rebase.
- #141: take main's side for deleted test files; queries go into their family
  in `tests/queries.py`; catalogs in `tests/catalogs.py`; then
  `uv run pytest --snapshot-update` without -n/-k.
- #145: `Scope` class, `scope.context`, `Context.input`, OutputFrame.
- #142: right-deep `Dot`/`Bracket`, `xs.f[p]` means `xs.(f[p])`; re-check the
  filter examples in the elementwise branch and show the owner any change.
- #150: put `_lifts` beside `_field_accesses`.
- #91: reuse `with_fresh_first_list` / `has_fresh_first_list` from
  `nql/types/alignments.py` instead of the lift branch's own helpers; also check
  no new alignment occurs in the producer or donor.
- #163: docs moved to `docs/directions/2026-11-23-alignment-identity.md` and
  `docs/implementation/` pages; new terms "projection" (`x.(e)`) and
  "struct projection" (`x.{…}`).
- Before each PR: independent review rounds and a querydiff before/after,
  including generated list-list operator queries.
