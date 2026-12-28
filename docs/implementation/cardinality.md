---
type: implementation
title: "Cardinality"
summary: "List types nest as struct types do; a type's cardinality is the axes of its outer list levels, and a field's type excludes its struct's list levels."
---

# Cardinality

How NQL represents "one value", "many corresponding values", and
nested many-shaped values in the contributor-facing type system and LQP.
This is the design behind table support, but the page is not a
user-facing language spec. User docs may continue to say `table(a int)`
where this page says `struct{a: int} @ (A,)`.

Every node in the [logical query plan](lqp.md) has an `NqlType`: a
primitive, a struct or a list, and whether it may be null. List types
nest as struct types do: `courses->[lectures->week]` is a list, per course,
of lists, per lecture, of ints. A type's *cardinality* is the axes of its
outer list levels, read from the type, and what is under them is its
*element*: `int @ (C, L)` has cardinality `(C, L)` and element `int`.
The cardinality is the local information the LQP builder or executor
needs to decide whether a node runs once, pointwise over rows, or pointwise
inside nested rows. Two design choices shape the model:

- **Single-tier LQP.** Per [LQP](lqp.md),
  `FunctionNode(+, l, r)` is a
  normal LQP node. It does not live inside a struct projection operator. So the
  node's own input and output types must say whether it is scalar or
  pointwise addition. [Lifts](lifts.md#exact-inputs) says what
  it receives.

- **NQL nests.** A struct field can itself be many-shaped. A table is not
  a separate island in the planner; it is a struct value whose
  cardinality says "many rows".

## Axes and notation

A **cardinality** is a stack of axes, one per outer level of list of a
type, which `cardinality_of` reads from it and `wrap` puts back around
an element:

```python
type Cardinality = tuple[Axis, ...]  # Axis(alignment, optional)
```

Notation:

| Notation | Meaning |
| --- | --- |
| `int @ ()` | one integer |
| `int @ (A,)` | one integer per row of a list with alignment A |
| `struct{name: text, age: int} @ (A,)` | a flat table of customer-shaped rows |
| `struct{id: int, total: float} @ (A, B)` | for each A row, many B rows |
| `int? @ (A?,)` | a list of optional integers that may itself be null |

An *axis* is one position in a cardinality: one level of list nesting,
with one list per row of the axes before it. It records its alignment and
whether such a list may be null
([optional values](../language/optional-values.md)). An axis is read together
with the axes before it; its alignment alone does not identify its
lists. `(C, L)` has two axes: courses, then each course's lectures.

Each level of a type records whether it may be null: a list level
whether its list may be, the element whether it may be. The plan text
writes an optional
element as `int?` and marks the alignment of a list that may be null:
`int @ (A?,)` is an optional list, and `int @ (A, B?)` a list of optional
lists.

The last axis is the innermost. As a cardinality, the
[enclosing context](../language/enclosing-context.md) `K` of an
expression is the axes of the rows it is evaluated for, and the
[immediate elements](../language/enclosing-context.md#immediate-elements)
of a list are the elements on its first axis past `K`.

Two useful operations show up throughout the design:

- **Lift** brings a value to a longer cardinality over a donor
  (`LiftNode`); [lifts](lifts.md#pairing-by-position) says where.
- **Relativize** strips the enclosing context's list levels from a
  field's effective type to give the field's type (below).

For short examples, `int` means `int @ ()`.

## Type Viewpoints

There are three useful ways to talk about a type. Keeping them separate
avoids ambiguity about what `FieldDef.field_type` includes.

### Schema Type

A schema type is row-relative. It describes the shape of one row and
does not mention the table's outer alignment:

```text
struct{name: text, age: int}
```

The catalog stores the row schema together with the alignment of the
table's rows:

```text
catalog["customer"] : struct{name: text, age: int} @ (A,)
ScanNode(customer)  : struct{name: text, age: int} @ (A,)
```

### Field Type

`StructType.fields` stores each field's type, a type like any other. It
**does not include the list levels the struct is under**.

For a flat table:

```text
customer : struct{name: text, age: int} @ (A,)
```

The `name` field is stored as `text @ ()`, not `text @ (A,)`, because it
is a scalar field within each customer row.

For a nested table field:

```text
customer_with_orders :
  struct{
    name: text,
    orders: struct{id: int, total: float} @ (B,)
  } @ (A,)
```

The `orders` field has type `... @ (B,)`: one customer row's orders.
Its effective type, when read from the whole customer table, is
`... @ (A, B)`.

This is the load-bearing invariant:

> `FieldDef.field_type` does not include the containing struct's list
> levels. Reading a field puts the field's type under the producer's
> list levels.

### Effective LQP Type

Every LQP node has an effective type. This is the type used for operator
dispatch and for compatibility checks:

```text
FieldAccess(customer, "age") : int @ (A,)
Function(*, age, Lift(Lit(2))) : int @ (A,)
```

Effective types can become field types only after relativizing them
against the struct being built.

[Worked examples](worked-examples.md#flat-scan-and-struct-projection) traces
`customer->{name, doubled: age * 2}` in full, and the
[chained struct projection](worked-examples.md#chained-struct-projection)
`customer->{x: age}->{y: x}` shows why a field's type excludes the
struct's list levels: the
outer read of `x` composes `(A,) ++ ()`, giving `int @ (A,)`, not
`int @ (A, A)`.

## Field Access Composes Cardinality

For:

```text
producer : struct{f: T @ R} @ C
```

where `T @ R` is the field's type, field access has type:

```text
producer.f : T @ (C ++ R)
```

This rule is used by dot access, input-frame references
(including a shorthand field `{f}`, which is `{f: f}`), and `*`.

## Singleton vs Many-with-One-Alignment Are Distinct Types

`int @ ()` and `int @ (A,)` are different types, even when the list
happens to hold one row. Row count is runtime data and never
enters type equality.

The user-facing route from a one-axis many-shaped value to a
singleton will be the explicit slice `[0]`:

```text
(struct{...} @ (A,))[0] : struct{...} @ ()
```

## Struct Projection Relativizes Fields

A struct projection `e->{…}` gives one struct per immediate element of `e`:
its cardinality `C` is that of `e` up to its immediate elements
([operator cardinality](operator-cardinality.md)). Each field is
visited in context `K = C`, so its effective type is `T @ (K ++ R)`, and
its type is `T @ R`. For example, in `customers->{name, totals: sales->total}`,
`sales` is lifted to `(A, B)` with `zip_depth` 0, and each customer row
stores `totals : int @ (B,)` — the full sales array. A struct literal
in a row stores its fields the same way, so
`customers->{report: {name: name, totals: sales->total}}` and
`customers->{name, totals: sales->total}` produce the same shape for
`name` and `totals`.

The designs considered instead of nested list types are in
[alternatives to cardinality](cardinality-alternatives.md).
