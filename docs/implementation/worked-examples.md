---
type: implementation
title: "Worked examples"
summary: "Seven queries traced through their types, cardinalities and lifts."
---

# Worked examples

Each query is traced through its effective types
([cardinality](cardinality.md)) and its [lifts](lifts.md).

## Flat Scan and Struct Projection

Query:

```nql
customer->{name, doubled: age * 2}
```

LQP types:

```text
Scan(customer)        : struct{name: text, age: int} @ (A,)
FieldAccess(name)     : text @ (A,)
FieldAccess(age)      : int @ (A,)
Lit(2)                : int @ ()
Lift(Lit(2))          : int @ (A,)
Function(*, age, Lift(Lit(2))) : int @ (A,)  # both inputs are @ (A,)
Struct                : struct{name: text, doubled: int} @ (A,)
Projection            : struct{name: text, doubled: int} @ (A,)
```

The struct's field types do not include its list level. That is why the final
type is `struct{name: text, doubled: int} @ (A,)`, not
`struct{name: text @ (A,), doubled: int @ (A,)} @ (A,)`.

## Chained Struct Projection

Query:

```nql
customer->{x: age}->{y: x}
```

The inner struct projection:

```text
customer->{x: age} : struct{x: int} @ (A,)
```

The outer struct projection reads `x` through field access:

```text
FieldAccess(inner, "x") : int @ (A,)
```

The output:

```text
struct{y: int} @ (A,)
```

The key check is that `x`'s stored field type is `int @ ()`. If it were
stored as `int @ (A,)`, field access from the outer struct projection would
double-prepend A.

## Projecting a nested table field

Each customer has an `orders` field:

```nql
customer->{orders: orders->{id, total: price * quantity}}
```

Assume:

```text
order row      : struct{id: int, price: float, quantity: int}
customer       : struct{name: text, orders: order row @ (B,)} @ (A,)
customer.orders: order row @ (A, B)
```

The inner struct projection over orders preserves `(A, B)`:

```text
orders->{id, total: price * quantity}
  : struct{id: int, total: float} @ (A, B)
```

The outer struct projection has input cardinality `(A,)`. The `orders` field
has effective cardinality `(A, B)`, which is a strict extension of the
outer struct projection cardinality. Relativizing against `(A,)` stores only the
suffix:

```text
customer->{
  orders: struct{id: int, total: float} @ (B,)
} @ (A,)
```

That says each customer row has an `orders` field that is many-shaped
inside the row.

## Outer Reference Inside Nested Struct Projection

```nql
customer->{name, orders: orders->{owner: name}}
```

Assume `orders` is a nested table field:

```text
customer : struct{name: text, orders: struct{id: int} @ (B,)} @ (A,)
```

Inside the orders struct projection:

```text
orders input : struct{id: int} @ (A, B)
name         : text @ (A,) as read from the customer input
name         : text @ (A, B) after the reference-site lift (zip_depth 1)
```

The inner output:

```text
struct{owner: text} @ (A, B)
```

The outer output stores the nested suffix:

```text
struct{
  name: text,
  orders: struct{owner: text} @ (B,)
} @ (A,)
```

## Top-Level Downcast to Singleton

Future query:

```nql
sort(customer, by: desc(age))[0]
```

- `customer : struct{name, age} @ (A,)`.
- `sort(customer, by: desc(age))` preserves the stack (ordered flag on the
  innermost alignment): `struct{name, age} @ (A,)`.
- `[0]` pops the last axis: `struct{name, age} @ ()`.

`[0]` is the user-facing route from a one-axis many-shaped value to
a singleton. There is no implicit downcast.

## Equijoin by predicate

A filter compares fields from two independently scanned tables:

```nql
left_table->{joined: right_table[l_id = r_id]}
```

Walk-through:

- `left_table : struct{l_id, ...} @ (A,)`.
- `right_table : struct{r_id, ...} @ (B,)` — different catalog
  entry, different alignment.
- Inside the outer struct projection, the enclosing context is `(A,)`. Reading
  `right_table` produces `... @ (B,)`; the reference-site lift
  (`zip_depth` 0) prepends A → `... @ (A, B)`. The right_table is now nested under
  each outer row.
- Filter `[l_id = r_id]`:
  - Input is the lifted right_table at `(A, B)`.
  - Predicate: `l_id` from the outer input frame, `r_id @ (A, B)` via
    field access on the lifted right_table. `l_id` is lifted at its
    reference to `(A, B)` (`zip_depth` 1), so the equality receives
    exact-cardinality operands and returns `bool @ (A, B)`.
  - Filter rule replaces the axis it filters, the first past `K`: `(A, B) → (A, B')`.
- Field: `joined : struct{...} @ (A, B')`. Outer output:
  `struct{joined: struct{...} @ (B',)} @ (A,)`.

A correlated equijoin via lateral scope reference plus explicit lifts:
one `LiftNode` is the structural point where nesting happens, and
another makes the outer `l_id` exact-cardinality for the predicate.

## Aggregate over a nested list

For aggregates, `count(students)` reduces `students @ (A,)` to
`int @ ()`. Over a nested operand, the aggregate folds only the first
axis past `K`: at top level, `count(courses->[lectures])` takes
`{...} @ (A, B)` to `int @ ()`, the number of courses, each element
being one course's lectures, while inside `courses->{n: count(lectures)}`
the context is `(A,)` and the same operand reduces to `int @ (A,)`, the
number of lectures of each course. A path of `->` steps joins the axes it
goes through: in `degrees->{c: sum(years->modules->credits)}`,
`years->modules->credits` is at `(A, F)`, and `sum` folds it to one total per
degree, `int @ (A,)`.
