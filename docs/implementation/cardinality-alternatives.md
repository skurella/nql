---
type: implementation
title: "Alternatives to cardinality"
summary: "Designs considered instead of nested list types with a cardinality read from every type: a separate `TableType`, a `ColumnType<T, A>` wrapper, an element at a stored cardinality and a column-major runtime."
---

# Alternatives to cardinality

Designs that were considered instead of nested list types, from which
every type's [cardinality](cardinality.md) is read.

## Separate `TableType`

One option is to add `TableType(row_type)` and keep scalar/struct types
unchanged. That is simple at the surface, but it pushes row context into
operator structure. For:

```nql
customer.{doubled: age * 2}
```

`age * 2` would need to know it is inside a struct projection over a table in order to
run per row. That conflicts with single-tier LQP, where `ScalarFunctionNode`
is a peer node with its own output type. Cardinality keeps the row
context on the expression's type instead.

## `ColumnType<T, A>`

Another option is to add a special column wrapper. A flat field access
would produce `ColumnType<int, A>`. This works for flat tables but does
not compose as naturally for nested tables. A list type that nests and
carries its alignment generalizes it:

```text
ColumnType<int, A> == list[A](int)      == int @ (A,)
Nested column      == list[A](list[B](int)) == int @ (A, B)
```

No separate column kind is needed.

## An element at a stored cardinality

Before list types nested, a type was an element, a primitive or
a struct, at a stored cardinality: `NqlType(element, cardinality,
optional)`, with a struct's field types relative to the struct's
cardinality. It suits rectangular data, as NumPy's dtype and shape do,
and it kept the axis stack that lifts, `K` and `zip_depth` work on at
hand. It was replaced because struct types and list types then nested
two different ways: comparing, walking and finding the common type of a
type went through struct fields and a separate axis stack, and whether a
value may be null was recorded twice, on the element and on each axis.
Nested, as in Arrow, DuckDB and Awkward Array, a list level is a type
like any other, `?` is one flag on any type, and the axis stack is read
from the type where it is needed.

## Column-Major Runtime as the Primary Model

Column-major storage is attractive for vectorized execution and column
pruning. But as the primary POC runtime model, it obscures semantics:
empty struct projections need out-of-band row counts, nested rows need custom
materialization, and user-facing results require conversion.

Row-major execution makes the semantics easy to inspect. The LQP still
has enough type information for a future column-major backend.
