# Cardinality

How NQL represents "one value", "many corresponding values", and
nested many-shaped values in the contributor-facing type system and LQP.
This is the design behind table support, but the document is not a
user-facing language spec. User docs may continue to say `table(a int)`
where this document says `struct{a: int} @ (A,)`.

## The Question

NQL currently has scalar values and struct values. Tables add two
requirements:

1. A type must say whether a value is singleton, table-shaped, or nested
   table-shaped.
2. The answer must fit the existing commitments in [scope.md](scope.md)
   and [lqp.md](lqp.md): scope flows down, results flow up, and scalar
   expressions are ordinary LQP nodes rather than expressions owned by a
   table operator.

This document chooses a cardinality stack attached to every LQP type.
That stack is the local information the LQP builder or executor
needs to decide whether a node runs once, pointwise over rows, or
pointwise inside nested rows.

## Commitments

Three earlier design choices shape the model:

- **Single-tier LQP.** Per [lqp.md](lqp.md),
  `BinaryExprNode(+, l, r)` is a
  normal LQP node. It does not live inside a projection operator. So the
  node's own input and output types must say whether it is scalar or
  pointwise addition. If one operand starts at a shorter cardinality, the
  builder inserts a `LiftNode` before the binary node; the binary node
  itself receives exact-cardinality inputs.
- **Scope symmetry.** Per [scope.md](scope.md), building the LQP and
  execution both use `visit(node, scope) -> result`. Tables cannot require a
  second hidden row-context scope that only one phase understands.
- **NQL nests.** A struct field can itself be many-shaped. A table is not
  a separate island in the planner; it is a struct value whose
  cardinality says "many rows".

## Terminology

### Alignment

An **alignment** is a compiler-created token, with no runtime payload,
that marks where one list level of a value comes from. It says nothing
about which rows a list holds. Alignments come from two places:

- The catalog has one per table and one per nested list field,
  created with the catalog entry. They last for the catalog's lifetime:
  every `ScanNode` of the table surfaces them, and a nested field's
  alignment is shared by that field's list in every parent row.
- An operator that changes a row set mints a fresh one for its output:
  a filter over `customer @ (A,)` gives `customer @ (A',)`, and `group`
  mints one for its groups and one for `value`.

An alignment records its *origin*: the catalog entry it belongs to, or
what an operator minted it as (a filter's or `flatten`'s rows, `group`'s
groups, `group`'s `value`, a regrouping lift's lists). Each minted alignment is minted by exactly
one node, found by walking the plan.

A reference mints nothing, except through a lift that regroups (see
"Lifts"), so an alignment may repeat in a cardinality:
in `courses.{nested: courses}`, `nested` is at `(A, A)`. Alignments are
never compared to decide which rows two values pair by; the scope
decides that (see "Pairing by Position").

### Cardinality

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
([optional values](types.md#optional-values-proposed)). An axis is read together
with the axes before it; its alignment alone does not identify its
lists. `(C, L)` has two axes: courses, then each course's lectures.

The last axis is the innermost. The *enclosing context* `K` of an
expression is the cardinality of the innermost input frame around it,
`()` when there is none ([scope.md](scope.md)): the rows the expression
is evaluated for. A single-row slice pops the last axis, an aggregate
folds the first axis past `K`, and a filter replaces the alignment of the
last axis the path is walking with a fresh one.

The *immediate elements* of a list are the elements on its first axis
past `K`: for `arr = [[1, 2], [3]]` at the top level, `[1, 2]` and `[3]`,
not the numbers. Aggregates and `group` act on the immediate elements of
their input, and a step of a path on those of what it follows
([scope.md](scope.md)).

Two useful operations show up throughout the design:

- **Lift** brings a value to a longer cardinality over a donor
  (`LiftNode`): a name whose frame's context ([scope.md](scope.md)) is
  shorter than `K`, a literal in a row, or a binary operand at `K` whose
  other operand is longer (see "Pairing by Position").
- **Relativize** strips the enclosing context's axes from an effective
  type before storing it as a relative field type (see "Type
  Viewpoints").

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

For a projection:

```nql
customer.{doubled: age * 2}
```

The expression `age * 2` has effective type `int @ (A,)` after the
literal `2` is lifted to `(A,)`. The projection output has cardinality
`(A,)`, so the stored field type is the suffix relative to `(A,)`,
namely `int @ ()`:

```text
ProjectionNode : struct{doubled: int} @ (A,)
```

This keeps chained projections from double-counting alignments:

```nql
customer.{x: age}.{y: x}
```

The inner output is `struct{x: int} @ (A,)`. The outer read of `x`
composes `(A,) ++ ()`, giving `int @ (A,)`, not `int @ (A, A)`.

## Core Invariants

### Struct Fields Are Relative

For every struct `S @ C`, each field's stored type is relative to
one value of `S`. A field may itself be many-shaped, but only for axes
inside that field.

Examples:

```text
struct{name: text} @ (A,)
```

`name` is stored as `text @ ()`.

```text
struct{orders: struct{id: int} @ (B,)} @ (A,)
```

`orders` is stored as `struct{id: int} @ (B,)`, and field access from
the whole outer value produces `struct{id: int} @ (A, B)`.

### Field Access Composes Cardinality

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

### Singleton vs Many-with-One-Alignment Are Distinct Types

`int @ ()` and `int @ (A,)` are different types, even when the list
happens to hold one row. Row count is runtime data and never
enters type equality.

The user-facing route from a one-axis many-shaped value to a
singleton will be the explicit slice `[0]`:

```text
(struct{...} @ (A,))[0] : struct{...} @ ()
```

A future extension is pre-paid by this shape:

- **Alignments can carry metadata.** An alignment records only its
  origin. It is the natural place to hang row-count estimates,
  ordering flags, and similar facts the optimizer will want.

### `.{*}` Over a Table

`.{*}` means the same thing for tables as for structs: include every
input field that the projection has not already emitted. Under
cardinality, each input field reaches the projection's struct via
`FieldAccess`, which composes the input's cardinality with the field's
relative type. So `customer.{*}` produces a struct whose fields are
`name : text @ (A,)`, `age : int @ (A,)` (effective), then relativized
back to `()` when stored. No new mechanism.

### Pairing by Position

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
  `d < len(K)`; when `0 < d`, the lists it holds past `d` get fresh
  alignments (see "Lifts"). A table read inside a row (`d = 0`) is the whole
  table; a field of an outer current element is that element's field.
- **A literal** is lifted to `K` with `zip_depth` 0.
- **A binary operator** with one operand at exactly `K`, one value per
  row, lifts it to the other with `zip_depth = len(K)`. Two operands that
  are both lists in each row must be at the same cardinality, and pair
  element by element; at different cardinalities they are a type error.

### Projection Relativizes Fields

A projection over input `e : T @ C` preserves `C`. Each field is
visited in context `K = C`, so its effective type is `K ++ R`, and it
is stored as `R`. For example, in `customers.{name, totals: sales.total}`,
`sales` is lifted to `(A, B)` with `zip_depth` 0, and each customer row
stores `totals : int @ (B,)` — the full sales array. A struct literal
in a row stores its fields the same way, so
`customers.{report: {name: name, totals: sales.total}}` and
`customers.{name, totals: sales.total}` produce the same shape for
`name` and `totals`.

Worked example:

```nql
customer.{name, doubled: age * 2}
```

Assume:

```text
customer : struct{name: text, age: int} @ (A,)
```

Inside the projection:

```text
name       : text @ (A,)
age        : int @ (A,)
2          : int @ (A,)    lifted from int @ ()
age * 2    : int @ (A,)
```

Output:

```text
struct{name: text, doubled: int} @ (A,)
```

The output fields are `text` and `int`, not `text @ (A,)` and
`int @ (A,)`, because the outer struct already carries `(A,)`.

## Exact Inputs

Multi-input scalar operators require exact cardinality at their LQP
inputs. `BinaryExprNode(+, l, r)` is allowed only when `l.output_type`
and `r.output_type` have the same cardinality. Its result has that same
cardinality.

Users still get the expected behavior for expressions like `age * 2`,
but not because `BinaryExprNode` performs hidden cardinality widening.
Inside `K`, the operand at exactly `K` is lifted to the other (see
"Pairing by Position"). Two operands that are both lists in each row
(both longer than `K`) are a type error: write `items.(count * price)`,
not `items.count * items.price`. So `(A,)` with `(A,)` is valid as
`students.(cohort + cohort)` and an error as
`students.cohort + students.cohort`.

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

The error cases are deliberate. NQL's table model is nesting-shaped, not
Cartesian-shaped. Combining unrelated tables requires an explicit
operation that introduces nesting, join-like
filtering, flattening, or aggregation. A plain `+` does not invent a
Cartesian product.

The important LQP invariant is:

> Every multi-input scalar node consumes operands with exactly matching
> cardinality. Lift behavior is represented by explicit `LiftNode`s, not
> hidden inside operator evaluation.

## Lifts

The most basic lift repeats a singleton inside a table projection:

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
is still stored as `int @ ()` relative to the output table.

In the LQP, a lift has a producer edge and a donor edge. The producer is
the value being materialized at a new effective cardinality. The donor
supplies only row shape. It is not a join input, and runtime evaluation
does not inspect donor fields.

```text
LiftNode(producer=Lit(1), donor=Scan(customer)) : int @ (A,)
```

The same node also handles unrelated values embedded in row-shaped
projection fields or struct literals:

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
leading axes over which the producer is paired with the donor; it is
decided from the scope (see "Pairing by Position").
Evaluation walks producer and donor values together:

- zip the first `zip_depth` axes of producer and donor;
- broadcast the producer across the donor's remaining axes;
- keep whatever producer suffix remains as the inner value.

For `customers.{x: orders.{order_id, return_ids: returns.return_id}}`,
`returns` resolves in the customers input frame, whose context is
`(A,)`: the producer has cardinality `(A, C)` and the donor has
`(A, B)`, so `zip_depth` is 1. Evaluation zips the first axis. For each
customer, it keeps that customer's full `(C,)` list of returns and
attaches it to every `(B,)` order row for that customer, yielding
cardinality `(A, B, C')`. Each `(C')` list belongs to a customer, not to
the order row it sits under, so the lift *regroups* it and mints a fresh
alignment `C'`, minted as regrouped. Otherwise a value read per order,
also at `(A, B, C)`, could hold different lists at the same cardinality.
A lift regroups when `0 < zip_depth < len(donor cardinality)`: it zips
some axes and broadcasts over others. If the producer has an axis past
`zip_depth`, that axis gets the fresh alignment; otherwise the producer is
one element per zipped row, and each of the element's nested list fields
gets one for its first axis.
A value read twice in one context is lifted once, so both reads share the
fresh alignment: in `customers.{x: orders.{a: returns, b: returns}}`, `a`
and `b` are at the same cardinality.

The exact-input invariant gives runtime evaluation a simpler contract:
binary operators zip or map over operands at the same cardinality.
They do not decide how to lift shorter inputs.

## Reference-Site Lift

A name read inside a more deeply many-shaped context is lifted where it
is read (see "Pairing by Position"); "Outer Reference Inside Nested
Projection" below works an example.

A table named inside a projection over itself is the whole table:
`customer.{all: customer}` gives `all` at `(A, A)`. A self-join needs
no fresh alignment: `customer.{a: age, same_age: customer[age = a]}`
gives, for each customer, the customers with the same age.

## Execution Representation

The LQP type model is independent of runtime layout. A reference
row-major evaluator can use row-major values because they match the
language semantics directly. Conceptually:

```text
Scalar = int | float | str | bool
Row    = dict[str, Value]
Table  = list[Row]
Struct = dict[str, Value]
Value  = Scalar | Struct | Table
```

One compact representation collapses Row/Table/Struct into one
polymorphic union:

```python
type Value = Scalar | Struct | list[Value]
```

A `dict` is a struct or a row depending on context; a `list` is a
table when its elements are dicts and a column when its elements are
scalars. Dispatch is driven by the producer's `output_type.cardinality`,
not by the runtime shape.

Under row-major execution:

- `customer` evaluates to `[{"name": "Alice", "age": 30}, ...]`.
- `customer.name` evaluates to `["Alice", ...]` (column extraction
  by the same `FieldAccessNode` that handles struct field reads —
  dispatch on producer cardinality).
- `customer.{}` evaluates to `[{}, {}, ...]`; the row list carries the
  length even with no fields. This requires `ProjectionNode` to carry
  an explicit `input` edge whenever its output cardinality is
  non-empty — without it, an empty
  projection has no path to its input and can't size the output.
  The same edge is the canonical donor for the lifts of names and
  literals in its fields. LQP construction passes this input LQP down
  while lowering projection fields, so an embedded struct literal uses
  the same shape source.
- Nested tables are ordinary fields whose values are lists of rows.

The type system and LQP still control behavior. A binary op whose output
type is `int @ (A,)` receives operands that are already both
`int @ (A,)`, so it can be executed by zipping rows or by extracting
columns. The language model does not require column-major storage.

A future optimized backend can lower the same LQP to column-major
vectors. That is an execution choice, not a different type model.

## Operator Survey

This table records the intended cardinality transition for table-shaped
operators. Not all operators exist yet.

| Operator | Cardinality rule | Notes |
| --- | --- | --- |
| Scan | `() -> (A,)` | A is the catalog-stored alignment for the table; shared across all references to that catalog entry. |
| Field access | `struct{f: T @ R} @ C -> T @ (C ++ R)` | Composes producer and relative field cardinality. |
| Projection | preserves the input's cardinality | Fields are stored relative to the input's cardinality. Carries an explicit `input` edge when its cardinality is non-empty. |
| Lift | `producer @ C -> producer @ (donor.cardinality ++ C[zip_depth:])` | Zips the first `zip_depth` axes with the donor and broadcasts over the rest (see "Pairing by Position"). A lift that regroups mints a fresh alignment for the producer's axis at `zip_depth` (see "Lifts"). Donor's value is read only for shape. LQP construction inserts this for a name whose frame's context is shorter than `K`, a literal in a row, and a binary operand at `K` whose other operand is longer. |
| Binary scalar op | exact input cardinality | The operand at the enclosing context `K` is lifted to the other by a `LiftNode` (`zip_depth = len(K)`) before the binary node; two lists pair element by element when at the same cardinality, and are a type error otherwise. |
| Unary scalar op | preserves operand cardinality | Pointwise if non-singleton. |
| Filter | `P ++ (A,) ++ R -> P ++ (A',) ++ R` | `P ++ (A,)` are the axes the path is walking ([scope.md](scope.md)). Keeps or drops the elements on `A`, lists when `R` is non-empty. Fresh alignment for `A` because the row set changes. |
| GroupBy | `K ++ (A,) -> K ++ (G,)`, plus `value @ (V,)` | Groups the immediate elements, the rows on `A`. Over a nested list, flatten first: `group(flatten(courses.lectures), by: {week})` groups all lectures, and `group(courses.lectures, by: {week})` is a type error. Fresh grouped alignment because row set and order change; fresh nested `value` alignment because each group contains a subset of original rows. |
| Aggregate | `K ++ (A,) ++ R -> K` | Folds `A`, the first axis past `K`; its elements are `@ R`, lists when `R` is non-empty. Only `count` accepts list elements: `count(courses.lectures)` counts courses, `sum(courses.lectures.week)` is a type error, and `sum(flatten(courses.lectures.week))` totals every lecture. A table read in a row is lifted whole: `courses.{n: count(students)}` gives every course the total student count. Operands with no axis past `K` are type errors: `count(5)`, `sum(sum(students.cohort))`. Empty inputs are still many-shaped: `count(students[false])` and `sum(students[false].cohort)` return `0`, while `min`/`max`/`avg` over empty inputs currently raise at execution until optional result types exist. |
| Single row slice `[0]` | `(..., A) -> (...)` | Explicit many-to-one conversion (downcast a one-axis many-shaped value to a singleton). |
| Range slice | `(..., A) -> (..., A')` | Fresh innermost alignment. |
| `sort` | preserves stack | Ordered flag on the innermost alignment. |
| Flatten | `K ++ C -> K ++ (F,)`, `C` at least two axes | Concatenates every axis in `C` into one list with a fresh alignment F, once per row of `K`: `flatten(degrees.years.modules)` is every module. |
| Union `T @ (..., A), T @ (..., B)` | both inputs' innermost replaced by a fresh shared alignment C; outer prefixes must match | Mints a fresh innermost alignment from two inputs whose innermost alignments are typically unrelated. The outer prefixes must be alignment-equal; the innermost are not (combining them is union's job). |

`group` doesn't fit a single-row entry in this table — its output is
grouped sub-tables, not a scalar collapse, so it's materially different
from aggregate even when the top-level cardinality transition looks
similar.

For aggregates, `count(students)` reduces `students @ (A,)` to
`int @ ()`. Over a nested operand, the aggregate folds only the first
axis past `K`: at top level, `count(courses.lectures)` takes
`{...} @ (A, B)` to `int @ ()`, the number of courses, each element
being one course's lectures, while inside `courses.{n: count(lectures)}`
the context is `(A,)` and the same operand reduces to `int @ (A,)`, the
number of lectures of each course. To fold several axes, flatten them
first:
`degrees.{c: sum(flatten(years.modules.credits))}` concatenates
`int @ (A, B, C)` into `int @ (A, F)` and folds it to one total per
degree, `int @ (A,)`. Because the rule is relative to `K`, an
aggregate over a path that starts at the row (`count(lectures)` inside
`courses.{...}`) means the same thing whatever outer prefix the query
adds. In the same way, inside `courses.{...}`, `count(courses.lectures)`
counts all courses in every row, and
`students[cohort = max(students.cohort)]` keeps the students of the
latest cohort.
Compare this with `LiftNode`, which extends cardinality, and with
`FilterNode` and `ProjectionNode`, which preserve depth (a projection
without fields may keep only a prefix of its input's axes). See
`docs/lqp.md` for the `AggregateNode` shape and `docs/scope.md` for
why aggregates push no scope frame.

## Worked Examples

### Flat Scan and Projection

Query:

```nql
customer.{name, doubled: age * 2}
```

LQP types:

```text
Scan(customer)        : struct{name: text, age: int} @ (A,)
FieldAccess(name)     : text @ (A,)
FieldAccess(age)      : int @ (A,)
Lit(2)                : int @ ()
Lift(Lit(2))          : int @ (A,)
BinaryExpr(age, Lift(Lit(2)), *) : int @ (A,)  # both inputs are @ (A,)
Projection            : struct{name: text, doubled: int} @ (A,)
```

The projection output stores relative field types. That is why the final
type is `struct{name: text, doubled: int} @ (A,)`, not
`struct{name: text @ (A,), doubled: int @ (A,)} @ (A,)`.

### Chained Projection

Query:

```nql
customer.{x: age}.{y: x}
```

The inner projection:

```text
customer.{x: age} : struct{x: int} @ (A,)
```

The outer projection reads `x` through field access:

```text
FieldAccess(inner, "x") : int @ (A,)
```

The output:

```text
struct{y: int} @ (A,)
```

The key check is that `x`'s stored field type is `int @ ()`. If it were
stored as `int @ (A,)`, field access from the outer projection would
double-prepend A.

### Projecting a nested table field

Each customer has an `orders` field:

```nql
customer.{orders: orders.{id, total: price * quantity}}
```

Assume:

```text
order row      : struct{id: int, price: float, quantity: int}
customer       : struct{name: text, orders: order row @ (B,)} @ (A,)
customer.orders: order row @ (A, B)
```

The inner projection over orders preserves `(A, B)`:

```text
orders.{id, total: price * quantity}
  : struct{id: int, total: float} @ (A, B)
```

The outer projection has input cardinality `(A,)`. The `orders` field
has effective cardinality `(A, B)`, which is a strict extension of the
outer projection cardinality. Relativizing against `(A,)` stores only the
suffix:

```text
customer.{
  orders: struct{id: int, total: float} @ (B,)
} @ (A,)
```

That says each customer row has an `orders` field that is many-shaped
inside the row.

### Outer Reference Inside Nested Projection

```nql
customer.{name, orders: orders.{owner: name}}
```

Assume `orders` is a nested table field:

```text
customer : struct{name: text, orders: struct{id: int} @ (B,)} @ (A,)
```

Inside the orders projection:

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

### Top-Level Downcast to Singleton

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

### Equijoin by predicate

A filter compares fields from two independently scanned tables:

```nql
left_table.{joined: right_table[l_id = r_id]}
```

Walk-through:

- `left_table : struct{l_id, ...} @ (A,)`.
- `right_table : struct{r_id, ...} @ (B,)` — different catalog
  entry, different alignment.
- Inside the outer projection, the enclosing context is `(A,)`. Reading
  `right_table` produces `... @ (B,)`; the reference-site lift
  (`zip_depth` 0) prepends A → `... @ (A, B)`. The right_table is now nested under
  each outer row.
- Filter `[l_id = r_id]`:
  - Input is the lifted right_table at `(A, B)`.
  - Predicate: `l_id` from the outer input frame, `r_id @ (A, B)` via
    field access on the lifted right_table. `l_id` is lifted at its
    reference to `(A, B)` (`zip_depth` 1), so the equality receives
    exact-cardinality operands and returns `bool @ (A, B)`.
  - Filter rule replaces the last axis the path is walking: `(A, B) → (A, B')`.
- Field: `joined : struct{...} @ (A, B')`. Outer output:
  `struct{joined: struct{...} @ (B',)} @ (A,)`.

A correlated equijoin via lateral scope reference plus explicit lifts:
one `LiftNode` is the structural point where nesting happens, and
another makes the outer `l_id` exact-cardinality for the predicate.

## Alternatives Considered

### Separate `TableType`

One option is to add `TableType(row_type)` and keep scalar/struct types
unchanged. That is simple at the surface, but it pushes row context into
operator structure. For:

```nql
customer.{doubled: age * 2}
```

`age * 2` would need to know it is inside a table projection in order to
run per row. That conflicts with single-tier LQP, where `BinaryExprNode`
is a peer node with its own output type. Cardinality keeps the row
context on the expression's type instead.

### `ColumnType<T, A>`

Another option is to add a special column wrapper. A flat field access
would produce `ColumnType<int, A>`. This works for flat tables but does
not compose as naturally for nested tables. Cardinality generalizes it:

```text
ColumnType<int, A> == int @ (A,)
Nested column      == int @ (A, B)
```

No separate wrapper kind is needed.

### Column-Major Runtime as the Primary Model

Column-major storage is attractive for vectorized execution and column
pruning. But as the primary POC runtime model, it obscures semantics:
empty projections need out-of-band row counts, nested rows need custom
materialization, and user-facing results require conversion.

Row-major execution makes the semantics easy to inspect. The LQP still
has enough type information for a future column-major backend.

## Current Status

The first table slice now has the core cardinality machinery:
cardinality stacks, relative field-type helpers, scans, row-major table
execution, `LiftNode` insertion, nested table field access, and
reference-site lifts.
