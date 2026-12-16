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
| Struct projection `x.{…}` | the cardinality of `x` up to its immediate elements | Each field's type is its value's type without the result's list levels. Carries an explicit `input` edge when its cardinality is non-empty. |
| Projection `x.(e)` | the cardinality of `x` up to its immediate elements, followed by the axes of `e` | No node of its own: the LQP of `e`. |
| Lift | `producer @ C -> producer @ (donor.cardinality ++ C[zip_depth:])` | Zips the first `zip_depth` axes with the donor and broadcasts over the rest. Donor's value is read only for shape. [Lifts](lifts.md#pairing-by-position) says where the builder inserts one. |
| Binary scalar op | exact input cardinality | The operand at the enclosing context `K` is lifted to the other by a `LiftNode` (`zip_depth = len(K)`) before the binary node; two lists are an annotation error. |
| Unary scalar op | preserves operand cardinality | Pointwise if non-singleton. |
| Cast | preserves operand cardinality | |
| Filter | `K ++ (A,) ++ R -> K ++ (A',) ++ R` | `A` is the first axis past `K`. Keeps or drops the elements on `A`, lists when `R` is non-empty. Fresh alignment for `A` because the row set changes. |
| GroupBy | `K ++ (A,) -> K ++ (G,)`, plus `value @ (V,)` | Groups the immediate elements, the rows on `A` ([group](../language/group.md)). Fresh grouped alignment because row set and order change; fresh nested `value` alignment because each group contains a subset of original rows. |
| Aggregate | `K ++ (A,) ++ R -> K`; `single`: `-> K ++ R'` | Folds `A`, the first axis past `K`; its elements are `@ R`, lists when `R` is non-empty ([aggregates](../language/aggregates.md)). `single` gives the one element, so its result is at `K ++ R'`, where the first list on each path into the element gets a fresh alignment ([alignments](alignments.md)). |
| Single row slice `[0]` | `(..., A) -> (...)` | Explicit many-to-one conversion (downcast a one-axis many-shaped value to a singleton). |
| Range slice | `(..., A) -> (..., A')` | Fresh innermost alignment. |
| `sort` | `K ++ (A,) ++ R -> K ++ (A',) ++ R` | `A` is the first axis past `K`. Reorders the elements on `A`, lists when `R` is non-empty ([sort](../language/sort.md)). Fresh alignment for `A` because the order changes. |
| Flatten | `K ++ C -> K ++ (F,)`, `C` at least two axes | Concatenates every axis in `C` into one list with a fresh alignment F, once per row of `K`: `flatten(degrees.years.modules)` is every module. |
| List literal `[e1, …]` | elements at `K ++ R` -> `K ++ (L,) ++ R'` | One list per row of `K`; `L` and the axes of `R'` are fresh. |
| Union `T @ (..., A), T @ (..., B)` | both inputs' innermost replaced by a fresh shared alignment C; outer prefixes must match | Mints a fresh innermost alignment from two inputs whose innermost alignments are typically unrelated. The outer prefixes must be alignment-equal; the innermost are not (combining them is union's job). |

`group` doesn't fit a single-row entry in this table — its output is
grouped sub-tables, not a scalar collapse, so it's materially different
from aggregate even when the top-level cardinality transition looks
similar.

An aggregate shortens a cardinality and a `LiftNode` extends it;
`FilterNode` and `ProjectionNode` preserve its depth (a `ProjectionNode`
without fields may keep only a prefix of its input's axes; the
`ProjectionNode` docstring says when the builder makes one).

`??`, `has_value` and `!` are `CoalesceNode`, `HasValueNode` and
`AssertPresentNode`; each acts on the value its operand has in each row
of `K` ([resolving optional values](../language/resolving-optional-values.md)).

Single-row slices, range slices and union are planned:
[slices](../language/slices.md), [union](../language/union.md).
