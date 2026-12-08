---
type: implementation
title: "Cardinality"
summary: "Every LQP type is an element at a cardinality, a stack of axes; a struct's field types are stored relative to the struct."
---

# Cardinality

How NQL represents "one value", "many corresponding values", and
nested many-shaped values in the contributor-facing type system and LQP.
This is the design behind table support, but the page is not a
user-facing language spec. User docs may continue to say `table(a int)`
where this page says `struct{a: int} @ (A,)`.

Every node in the [logical query plan](lqp.md) has an `NqlType`: an
element type, a primitive or a struct, and a cardinality. The
cardinality is the local information the LQP builder or executor needs
to decide whether a node runs once, pointwise over rows, or pointwise
inside nested rows. Two design choices shape the model:

- **Single-tier LQP.** Per [LQP](lqp.md),
  `BinaryExprNode(+, l, r)` is a
  normal LQP node. It does not live inside a projection operator. So the
  node's own input and output types must say whether it is scalar or
  pointwise addition. If one operand starts at a shorter cardinality, the
  builder inserts a `LiftNode` before the binary node; the binary node
  itself receives exact-cardinality inputs.

- **NQL nests.** A struct field can itself be many-shaped. A table is not
  a separate island in the planner; it is a struct value whose
  cardinality says "many rows".

## Cardinality

A **cardinality** is a stack of axes, one per level of list:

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

Each axis of a cardinality records whether a list along it may be null, and
`NqlType` whether its element may be null. The plan text writes an optional
element as `int?` and marks the alignment of a list that may be null:
`int @ (A?,)` is an optional list, and `int @ (A, B?)` a list of optional
lists.

The last axis is the innermost. As a cardinality, the
[enclosing context](../language/enclosing-context.md) `K` of an
expression is the axes of the rows it is evaluated for, and the
[immediate elements](../language/enclosing-context.md#immediate-elements)
of a list are the elements on its first axis past `K`. Inside `K`,
every expression's cardinality starts with `K`.

Two useful operations show up throughout the design:

- **Lift** brings a value to a longer cardinality over a donor
  (`LiftNode`): a name whose frame's context ([scope](scope.md)) is
  shorter than `K`, a literal in a row, or a binary operand at `K` whose
  other operand is longer ([lifts](lifts.md)).
- **Relativize** strips the enclosing context's axes from an effective
  type before storing it as a relative field type (below).

For short examples, `int` means `int @ ()`.

## Type Viewpoints

There are three useful ways to talk about a type. Keeping them separate
avoids ambiguity in `FieldDef.field_type`.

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

A bare identifier like `customer` resolves through the ordinary
scope mechanism: a root `SchemaFrame` sits at the bottom of every
scope and lookups against it produce a `ScanNode`. This makes "what is
`customer`?" a scope question, not a parser question.

### Relative Field Type

`StructType.fields` stores field types **relative to the cardinality of
the type whose element the struct is**.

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

The `orders` field is stored as `... @ (B,)` relative to one customer
row. Its effective type, when read from the whole customer table, is
`... @ (A, B)`.

This is the load-bearing invariant:

> `FieldDef.field_type` is relative to the containing struct's
> cardinality. Reading a field composes the producer's cardinality with
> the stored relative field type.

### Effective LQP Type

Every LQP node has an effective type. This is the type used for operator
dispatch and for compatibility checks:

```text
FieldAccess(customer, "age") : int @ (A,)
BinaryExpr(age, Lift(Lit(2)), *) : int @ (A,)
```

Effective types can become field types only after relativizing them
against the struct being built.

[Worked examples](worked-examples.md#flat-scan-and-projection) traces
`customer.{name, doubled: age * 2}` in full, and the
[chained projection](worked-examples.md#chained-projection)
`customer.{x: age}.{y: x}` shows why the stored type is relative: the
outer read of `x` composes `(A,) ++ ()`, giving `int @ (A,)`, not
`int @ (A, A)`.

## Field Access Composes Cardinality

For:

```text
producer : struct{f: T @ R} @ C
```

field access has type:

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

## Projection Relativizes Fields

A projection over input `e : T @ C` preserves `C`. Each field is
visited in context `K = C`, so its effective type is `K ++ R`, and it
is stored as `R`. For example, in `customers.{name, totals: sales.total}`,
`sales` is lifted to `(A, B)` with `zip_depth` 0, and each customer row
stores `totals : int @ (B,)` — the full sales array. A struct literal
in a row stores its fields the same way, so
`customers.{report: {name: name, totals: sales.total}}` and
`customers.{name, totals: sales.total}` produce the same shape for
`name` and `totals`.

The designs considered instead of a cardinality on every type are in
[alternatives to cardinality](cardinality-alternatives.md).
