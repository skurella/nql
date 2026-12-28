---
type: implementation
title: "Operator cardinality"
summary: "The cardinality of each operator's result, given its inputs'."
---

# Operator cardinality

This table records the intended cardinality transition for table-shaped
operators. Not all operators exist yet.

| Operator | Cardinality rule | Notes |
| --- | --- | --- |
| Scan | `() -> (A,)` | A is the catalog-stored alignment for the table; shared across all references to that catalog entry. |
| Field access | `struct{f: T @ R} @ C -> T @ (C ++ R)` | The field's type under the producer's list levels. |
| Struct `{…}` | the enclosing context `K` | Each field's type is its value's type without `K`. A struct without fields is at `()`, lifted to `K`. |
| Projection `x.(e)`, `xs->(e)` | the cardinality of `x`, or of `xs` up to its immediate elements, followed by the axes of `e` | `e`'s cardinality; after `->`, joined (below) when `e` is a list. A struct projection `x.{…}` is `x.({…})`. Where the value the step is applied to is optional, see [the projection node](lqp.md#a-projection-holds-its-input-and-one-value). |
| A `->` step whose result is a list | `K ++ (A, B) ++ R -> K ++ (J,) ++ R` | Joins the elements' axis A and the lists' axis B into one with a fresh alignment J; `R` is kept. Of an optional list, `J` is optional. It lowers to a `FlattenNode`, as a call of `flatten` does. |
| Lift | `producer @ C -> producer @ (donor.cardinality[:depth] ++ C[zip_depth:])` | Zips the first `zip_depth` axes with the donor and broadcasts over the rest of its first `depth`. Donor's value is read only for shape. [Lifts](lifts.md#pairing-by-position) says where the builder inserts one. |
| Binary scalar op | exact input cardinality | The operand at the enclosing context `K` is lifted to the other by a `LiftNode` (`zip_depth = len(K)`) before the binary node; two lists are an annotation error. |
| Unary scalar op | preserves operand cardinality | Pointwise if non-singleton. |
| Cast | keeps the operand's axes | Keeps their alignments. From `depth` on, the target says which axes, and the element, are optional; `::?` makes the value at `depth` optional. |
| Filter | `K ++ (A,) ++ R -> K ++ (A',) ++ R` | `A` is the first axis past `K`. Keeps or drops the elements on `A`, lists when `R` is non-empty. Of an optional list, `A'` is optional. Fresh alignment for `A` because the row set changes. |
| GroupBy | `K ++ (A,) -> K ++ (G,)`, plus `value @ (V,)` | Groups the immediate elements, the rows on `A` ([group](../language/group.md)). Of an optional list, the grouped axis is optional. Fresh grouped alignment because row set and order change; fresh nested `value` alignment because each group contains a subset of original rows. |
| Aggregate | `K ++ (A,) ++ R -> K`; `single`: `-> K ++ R'` | Folds `A`, the first axis past `K`; its elements are `@ R`, lists when `R` is non-empty ([aggregates](../language/aggregates.md)); of an optional list, its result is optional. `single` gives the one element, so its result is at `K ++ R'`, where the first list on each path into the element gets a fresh alignment ([alignments](alignments.md)). |
| Single row slice `[0]` | `(..., A) -> (...)` | Explicit many-to-one conversion (downcast a one-axis many-shaped value to a singleton). |
| Range slice | `(..., A) -> (..., A')` | Fresh innermost alignment. |
| `sort` | preserves stack | Ordered flag on the innermost alignment. |
| Flatten | `K ++ C -> K ++ (F,)`, `C` at least two axes | Concatenates every axis in `C` into one list with a fresh alignment F, once per row of `K`: `flatten(degrees->[years->[modules]])` is every module. Of an optional list, `F` is optional. |
| List literal `[e1, …]` | elements at `K ++ R` -> `K ++ (L,) ++ R'` | One list per row of `K`; `L` and the axes of `R'` are fresh. |
| Union `T @ (..., A), T @ (..., B)` | both inputs' innermost replaced by a fresh shared alignment C; outer prefixes must match | Mints a fresh innermost alignment from two inputs whose innermost alignments are typically unrelated. The outer prefixes must be alignment-equal; the innermost are not (combining them is union's job). |

`group` doesn't fit a single-row entry in this table — its output is
grouped sub-tables, not a scalar collapse, so it's materially different
from aggregate even when the top-level cardinality transition looks
similar.

An aggregate shortens a cardinality and a `LiftNode` extends it;
`FilterNode` preserves its depth, and a `ProjectionNode` gives its
value's, which starts with its input's first `depth` axes (fewer than
the input's when the step's elements are themselves lists).

`??`, `has_value` and `!` are `CoalesceNode`, `HasValueNode` and
`CastNode` without a conversion; each acts on the outermost optional level of its
operand going inward from `K`: the value in each row of `K`, or, in a
list that is not optional, its first optional level
([resolving optional values](../language/resolving-optional-values.md)).

Single-row slices, range slices, `sort` and union are planned:
[slices](../language/slices.md), [sort](../language/sort.md),
[union](../language/union.md).
