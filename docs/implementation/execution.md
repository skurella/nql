---
type: implementation
title: "Execution"
summary: "The executor walks the LQP without a scope: values are row-major, the depth of the rows comes from the type's cardinality, and an error is a value."
---

# Execution

The executor (`python/nql/exec/executor.py`) walks the [LQP](lqp.md)
and produces a Python value. It has no scope: every name is already an
edge ([scope](scope.md#build-and-execution)). It memoizes each node's
value, so a node with several consumers is evaluated once.

## Values are row-major

The LQP type model is independent of runtime layout. A reference
row-major evaluator can use row-major values because they match the
language semantics directly.

A `dict` is a struct or a row depending on context; a `list` is a
table when its elements are dicts and a column when its elements are
scalars. Where a struct and a list of structs differ only by
type, the executor reads the depth from the node's or its inputs'
cardinality, not from the runtime shape. The scalar kernels are the
exception: they walk their operands' lists as they find them, which
exact inputs make safe ([invariants](invariants.md)).

Under row-major execution:

- `customer` evaluates to `[{"name": "Alice", "age": 30}, ...]`.
- `customer.name` evaluates to `["Alice", ...]` (column extraction
  by the same `FieldAccessNode` that handles struct field reads —
  dispatch on producer cardinality).
- `customer.{}` evaluates to `[{}, {}, ...]`; the row list carries the
  length even with no fields. This requires `ProjectionNode` to carry
  an explicit `input` edge whenever its output cardinality is
  non-empty — without it, an empty
  projection has no path to its input and can't size the output
  ([LQP](lqp.md#a-projection-keeps-an-edge-to-its-input)).
- Nested tables are ordinary fields whose values are lists of rows.

The type system and LQP still control behavior. A binary op whose output
type is `int @ (A,)` receives operands that are already both
`int @ (A,)`, so it can be executed by zipping rows or by extracting
columns. The language model does not require column-major storage.

A future optimized backend can lower the same LQP to column-major
vectors. That is an execution choice, not a different type model.

## Errors are values

A node whose computation fails, such as a
division by zero or `!` on null, gives an error value in that row
instead of raising, and nodes pass it along like any value. The
executor raises an error only if the query's result holds it, so the
plan carries no record of which rows a body applies to
([error propagation](../language/error-propagation.md)).

The plan may compute anything early, whole columns and row-independent
parts included, as long as an error from elsewhere does not propagate.
