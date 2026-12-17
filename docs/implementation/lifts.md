---
type: implementation
title: "Lifts"
summary: "A value is paired by position with the leading axes of its context and broadcast over the rest, always through an explicit `LiftNode`."
---

# Lifts

`K` is the [enclosing context](../language/enclosing-context.md) of an
expression, as a [cardinality](cardinality.md): the axes of the rows
the expression is evaluated for.

## Pairing by position

Inside `K`, every expression's cardinality starts with `K`: it is
evaluated once per row of `K`, and whatever follows `K` is a list in
each row. A value is paired with the first `zip_depth` axes of `K`
(`zip_depth` is the number of leading axes paired) and broadcast over
the remaining axes of `K`; the scope decides `zip_depth`, and
alignments are never compared:

- **A name** is paired with the rows of the context of the frame it
  resolves in, and broadcast over the rest of `K`. If that context has
  length `d` and the stored value is at `c`, the reference is at
  `K ++ c[d:]`, through a `LiftNode` with `zip_depth = d` when
  `d < len(K)`. A table read inside a row (`d = 0`) is the whole
  table; a field of an outer current element is that element's field.
- **A literal**, and a struct without fields, is lifted to `K` with
  `zip_depth` 0.
- **A scalar function's argument** at exactly `K`, one value per row, is
  lifted to the argument that is a list, when there is one, with
  `zip_depth = len(K)`.
- **The fallback of `??`**, one value per row of `K`, is lifted to the
  values it resolves with `zip_depth = len(K)` when they are the
  elements of a list.

So a name read inside a more deeply many-shaped context is lifted
where it is read:
[an outer reference inside a nested struct projection](worked-examples.md#outer-reference-inside-nested-struct-projection)
works an example.

## Exact inputs

Multi-input scalar operators require exact cardinality at their LQP
inputs. `FunctionNode(+, l, r)` is allowed only when `l.output_type`
and `r.output_type` have the same cardinality. Its result has that same
cardinality.

Users still get the expected behavior for expressions like `age * 2`,
but not because `FunctionNode` performs hidden cardinality widening:
inside `K`, the operands at exactly `K` are lifted to the one that is a
list. Two operands that are both lists in each row are an error
([operators](../language/operators.md#at-most-one-list-operand)).

| `K` | original left | original right | LQP inputs to binary op | result | Meaning |
| --- | --- | --- | --- | --- | --- |
| `()` | `()` | `()` | `(), ()` | `()` | scalar operation |
| `()` | `(A,)` | `()` | `(A,), (A,)` | `(A,)` | scalar lifted over A |
| `()` | `()` | `(A,)` | `(A,), (A,)` | `(A,)` | scalar lifted over A |
| `(A,)` | `(A,)` | `(A,)` | `(A,), (A,)` | `(A,)` | pointwise over A |
| `(A,)` | `(A, B)` | `(A,)` | `(A, B), (A, B)` | `(A, B)` | value per A row lifted over B |
| `(A,)` | `(A,)` | `(A, B)` | `(A, B), (A, B)` | `(A, B)` | same, reversed |
| `(A, B)` | `(A, B)` | `(A, B)` | `(A, B), (A, B)` | `(A, B)` | pointwise nested operation |
| `()` | `(A,)` | `(B,)` | error | error | both operands are lists |
| `(A,)` | `(A, B)` | `(A, D)` | error | error | both operands are lists |

## `LiftNode`

The most basic lift repeats a singleton inside a struct projection over a table:

```nql
customer.{tag: 1}
```

Types:

```text
customer : struct{name: text} @ (A,)
1        : int @ ()
tag      : int @ (A,) after lift
output   : struct{tag: int} @ (A,)
```

The LQP contains a lift from `int @ ()` to `int @ (A,)`. The output field
still has type `int @ ()`: a field's type does not include the output
table's list level.

In the LQP, a lift has a producer edge and a donor edge. The producer is
the value being materialized at a new effective cardinality. The donor
supplies only row shape. It is not a join input, and runtime evaluation
does not inspect donor fields.

```text
LiftNode(producer=Lit(1), donor=Scan(customer)) : int @ (A,)
```

The same node also handles unrelated values embedded in row-shaped
struct projection fields or struct literals:

```nql
customers.{report: {totals: sales.total}}
```

Here `sales` is `struct{...} @ (B,)` and the donor `customers` is
`struct{...} @ (A,)`. The lift materializes the producer at
`struct{...} @ (A, B)` by repeating the whole sales table once per
customer row, and `.total` reads it:

```text
FieldAccess(LiftNode(producer=Scan(sales),
                     donor=Scan(customers)), "total") : int @ (A, B)
```

Runtime evaluation does not interpret this as an optimized join or
physical query plan. Each lift carries `zip_depth`, the number of
leading axes over which the producer is paired with the donor, and
`depth`, the number of the donor's leading axes it lifts to: all of
them, except for a lift to a context whose input's elements are
themselves lists. Both are decided from the scope
([above](#pairing-by-position)).
Evaluation walks producer and donor values together:

- zip the first `zip_depth` axes of producer and donor;
- broadcast the producer across the donor's next axes, up to `depth`;
- keep whatever producer suffix remains as the inner value.

For `customers.{x: orders.{order_id, return_ids: returns.return_id}}`,
`returns` resolves in the customers input frame, whose context is
`(A,)`: the producer has cardinality `(A, C)` and the donor has
`(A, B)`, so `zip_depth` is 1. Evaluation zips the first axis. For each
customer, it keeps that customer's full `(C,)` list of returns and
attaches it to every `(B,)` order row for that customer, yielding
cardinality `(A, B, C)`.

The exact-input invariant gives runtime evaluation a simpler contract:
binary operators zip or map over operands at the same cardinality.
They do not decide how to lift shorter inputs.
