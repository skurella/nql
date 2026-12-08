---
type: implementation
title: "Alternatives to cardinality"
summary: "Three designs considered instead of a cardinality on every type: a separate `TableType`, a `ColumnType<T, A>` wrapper and a column-major runtime."
---

# Alternatives to cardinality

Designs that were considered instead of a [cardinality](cardinality.md)
on every type.

## Separate `TableType`

One option is to add `TableType(row_type)` and keep scalar/struct types
unchanged. That is simple at the surface, but it pushes row context into
operator structure. For:

```nql
customer.{doubled: age * 2}
```

`age * 2` would need to know it is inside a struct projection over a table in order to
run per row. That conflicts with single-tier LQP, where `BinaryExprNode`
is a peer node with its own output type. Cardinality keeps the row
context on the expression's type instead.

## `ColumnType<T, A>`

Another option is to add a special column wrapper. A flat field access
would produce `ColumnType<int, A>`. This works for flat tables but does
not compose as naturally for nested tables. Cardinality generalizes it:

```text
ColumnType<int, A> == int @ (A,)
Nested column      == int @ (A, B)
```

No separate wrapper kind is needed.

## Column-Major Runtime as the Primary Model

Column-major storage is attractive for vectorized execution and column
pruning. But as the primary POC runtime model, it obscures semantics:
empty struct projections need out-of-band row counts, nested rows need custom
materialization, and user-facing results require conversion.

Row-major execution makes the semantics easy to inspect. The LQP still
has enough type information for a future column-major backend.
