# Cardinality

How NQL represents "one value", "many corresponding values", and
nested many-shaped values in the contributor-facing type system and LQP.
This is the design behind table support, but the document is not a
user-facing language spec. User docs may continue to say `table(a int)`
where this document says `struct{a: int} @ (A,)`.

## The Question

NQL currently has scalar values and struct values. Tables add three
requirements:

1. A type must say whether a value is singleton, table-shaped, or nested
   table-shaped.
2. A type must say whether two many-shaped values correspond row by row.
   Two `int` columns are only valid operands for `+` if their rows line
   up exactly after explicit lifts have been inserted.
3. The answer must fit the existing commitments in [scope.md](scope.md)
   and [lqp.md](lqp.md): scope flows down, results flow up, and scalar
   expressions are ordinary LQP nodes rather than expressions owned by a
   table operator.

This document chooses a cardinality stack attached to every LQP type.
That stack is the local information an annotator, builder, or executor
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
- **Scope symmetry.** Per [scope.md](scope.md), annotation and execution
  both use `visit(node, scope) -> result`. Tables cannot require a
  second hidden row-context scope that only one phase understands.
- **NQL nests.** A struct field can itself be many-shaped. A table is not
  a separate island in the planner; it is a struct value whose
  cardinality says "many rows".

## Terminology

### Alignment

An **alignment** is a nominal row axis. Two values with the same
alignment in the same stack position correspond pointwise at that level.
Nominal identity is enough for this design; two alignments match only
when they carry the same compiler-created token. The token has no
runtime payload; it is just a stable name for one row axis.

Operators that create or change row sets mint alignments:

- Catalog registration creates the alignment for a table's rows, and
  `ScanNode(customer)` surfaces that catalog-stored alignment.
- A future filter over `customer @ (A,)` will produce `customer @ (A',)`
  because the row set changed.
- A future relationship traversal from `customer @ (A,)` to orders will
  produce an inner alignment, giving orders type `struct{...} @ (A, B)`.

Alignments are compile-time identities — meaning "not runtime data,"
not "per-query." An alignment is created once when a table is
registered with the catalog and persists for the catalog's lifetime;
every scan of that table surfaces it. Operators that change row sets
(filter, group, etc.) mint fresh alignments when they do.

Alignments are not row counts. A one-row table still has cardinality
`(A,)`, not `()`.

### Cardinality

A **cardinality** is a stack of alignments:

```python
type Cardinality = tuple[Alignment, ...]
```

Notation:

| Notation | Meaning |
| --- | --- |
| `int @ ()` | one integer |
| `int @ (A,)` | one integer per row of axis A |
| `struct{name: text, age: int} @ (A,)` | a flat table of customer-shaped rows |
| `struct{id: int, total: float} @ (A, B)` | for each A row, many B rows |

The rightmost alignment is the innermost axis. Single-row slice
operators pop the rightmost axis. Aggregates keep only the axes their operand
shares with the enclosing context `K` (the rows the aggregate is evaluated
for; see the Aggregate row of the operator table), popping every axis past
them at once.
Filter-like operators replace the rightmost axis with a fresh one.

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
table's rows — the alignment is created once, at catalog registration
time, and shared across every reference to that catalog entry:

```text
catalog["customer"] : struct{name: text, age: int} @ (A,)
ScanNode(customer)  : struct{name: text, age: int} @ (A,)
```

This is the load-bearing choice that makes a same-source reference
like `customer.{c: customer.name}` read pointwise per row without any
dedup work: both occurrences see the same alignment object by
construction. `as` is what mints a *fresh* alignment when the user
genuinely wants a self-join; the underlying scan keeps its catalog
alignment.

A bare identifier like `customer` resolves through the ordinary
scope mechanism: a root `SchemaFrame` sits at the bottom of every
scope and lookups against it produce a `SchemaResolution(table_def)`
that the LQP builder lowers to a `ScanNode`. This makes "what is
`customer`?" a scope question, not a parser question — and gives
`as` a natural place to attach an alias (a `SchemaResolution`
extended with the alias name and a fresh alignment).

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
composes `(A,) + ()`, giving `int @ (A,)`, not `int @ (A, A)`.

## Core Invariants

### Struct Fields Are Relative

For every `StructType S @ K`, each field's stored type is relative to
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
producer : struct{f: T @ R} @ K
```

field access has type:

```text
producer.f : T @ (K ++ R)
```

This rule is used by dot access, projection input-frame references
(including a bare item `{f}`, which is `{f: f}`), and `*`.

Two useful operations show up throughout the design:

- **Lift** fits a value into a parent cardinality. For ordinary field
  access, where field types are relative to their producer, this has the
  same result as composing `parent ++ field_cardinality`. For projection
  bindings and embedded struct fields, lift also handles singleton
  values, natural nesting, and divergent embedding such as fitting
  `(A, C)` into `(A, B)` as `(A, B, C)`.
- **Lower** strips a parent cardinality from an effective type before
  storing that type as a relative field type.

Binary operators use a stricter compatibility relation: two operand
cardinalities are compatible only when one is a prefix of the other.
Lifts can make those operands exact before the `BinaryExprNode`, but
binary operators do not accept divergent axes such as `(A, B)` and
`(A, C)`.

### Singleton vs Many-with-One-Alignment Are Distinct Types

`int @ ()` and `int @ (A,)` are different types, even when A happens
to denote a one-row source. The empty stack `()` is prefix-compatible
with every cardinality and can be lifted explicitly with `LiftNode`;
binary operators themselves still receive exact-cardinality inputs.
`(A,)` always requires same-alignment matching at its position,
regardless of runtime row count. Row count is runtime data and never
enters type equality.

The user-facing route from a one-axis many-shaped value to a
singleton is the explicit slice `[0]`:

```text
(struct{...} @ (A,))[0] : struct{...} @ ()
```

Two future extensions are pre-paid by this shape:

- **Singleton extends to nullability.** "Exactly one" is one point on
  a small lattice; "0-or-1" (nullable) shares the same shape slot.
- **Alignments can carry metadata.** Today an alignment is opaque.
  Later it's the natural place to hang row-count estimates, ordering
  flags, and similar facts the optimizer will want.

### `.{*}` Over a Table

`.{*}` means the same thing for tables as for structs: include every
input field that the projection has not already emitted. Under
cardinality, each input field reaches the projection body via
`FieldAccess`, which lifts the field's relative type by the input's
cardinality. So `customer.{*}` produces a struct whose fields are
`name : text @ (A,)`, `age : int @ (A,)` (effective) — each lifted
to `(A,)` for free, then relativized back to `()` when stored. No
new mechanism.

### Cardinality Fit (Current Implementation)

The current implementation uses one conservative fit rule everywhere it
puts a value of cardinality `C` into a context at cardinality `K`
(projection bindings, embedded struct fields, reference-site lifts,
binary-operator alignment). The rule is parameterized by
`P = lcp(K, C)`, the longest common prefix of `K` and `C`.

Write `K = P ++ K'` and `C = P ++ C'`. Then:

- The **effective** cardinality of the value in its new context is
  `K ++ C'` (equivalently `P ++ K' ++ C'`).
- The **relative** cardinality at which it stores under `K` is `C'`,
  the suffix beyond the shared prefix `P`. Equivalently,
  `C' = effective[len(K):]` — exactly what's left of `C` after `P`
  is absorbed by `K`'s leading `P`.
- A `LiftNode` is needed iff `K' ≠ ()` (i.e., the effective
  cardinality differs from `C`). When `K' = ()` and `C' ≠ ()`, the
  value is already row-shaped at the right depth ("natural
  nesting"); when `K' = C' = ()`, no transform is needed.

This formula handles the relationships the current implementation
supports:

| `K` | `C` | `P` | `K'` | `C'` | Effective | Relative |
| --- | --- | --- | --- | --- | --- | --- |
| `(A,)` | `(A,)` | `(A,)` | `()` | `()` | `(A,)` | `()` |
| `(A,)` | `()` | `()` | `(A,)` | `()` | `(A,)` | `()` |
| `(A,)` | `(A, B)` | `(A,)` | `()` | `(B,)` | `(A, B)` | `(B,)` |
| `(A,)` | `(B,)` | `()` | `(A,)` | `(B,)` | `(A, B)` | `(B,)` |
| `(A, B)` | `(A, D)` | `(A,)` | `(B,)` | `(D,)` | `(A, B, D)` | `(D,)` |

The last row is the load-bearing case: when `K` and `C` share an
outer prefix but diverge after it, only the divergent tail `C'` is
embedded under `K`'s full depth. The shared `P` is *absorbed* by
`K`'s leading `P` rather than duplicated. Embedding a value at
cardinality `(A, D)` under `K = (A, B)` produces effective
`(A, B, D)`, **not** `(A, B, A, D)`.

The suffixes after the shared prefix must be disjoint in this
implementation. Fitting `C = (A, C, D)` into `K = (A, B, C)` would
otherwise produce `(A, B, C, C, D)`, duplicating `C` after the stacks
have already diverged. The current system reports this as a cardinality
error rather than silently reordering or double-counting axes.

This disjoint-suffix restriction is not meant to describe every lift a
future query language could make meaningful. For example, a language
with explicit axis reordering or richer nesting operators might allow a
value at `(A, C, E)` to be placed under `(A, B, C, D)` with effective
cardinality `(A, B, C, D, E)`: the shared `C` would be recognized after
entering the parent suffix, rather than rejected merely because it is
not part of the longest common prefix. That could be legal with clear
syntax and semantics. NQL does not do that today; its fit rule only
absorbs the longest common prefix and requires the remaining suffixes to
be disjoint.

Whether the fit is *allowed* in a given site is policy that
depends on the syntactic context:

- **Projection bindings and embedded struct literals** allow all
  four cases. They are the same site syntactically (a struct body
  whose enclosing context has cardinality `K`), and per invariance
  they must accept the same fits: a divergent binding inside a
  struct literal that the user could have written `{name: ..., x:
  divergent}` cannot become illegal just by being unwrapped to
  `name, x: divergent`. Any case with `K' ≠ ()` triggers a
  `LiftNode` whose target is `K ++ C'`.
- **Binary operators** require fit at exactly the operands'
  effective cardinalities, which forces `K' = ()` or `C' = ()`.

### Invariance Under Outer Prefix

Every cardinality manipulation must commute with extension under a
shared outer prefix:

> A cardinality change `C₁ → C₂` is legal iff `Q ++ C₁ → Q ++ C₂`
> is legal, for every prefix `Q`. The same applies to fit, lift,
> and binary-operator compatibility.

This falls out of the LCP formulation because
`lcp(Q ++ K, Q ++ C) = Q ++ lcp(K, C)`. The divergent tails `K'`
and `C'` are unchanged when both sides are raised under `Q`, so the
fit rule produces the same effective and relative cardinalities
relative to the larger context.

Concretely: if `(b,)` lifts to `(b, c)` when placed under
`K = (b,)`, then `(a, b)` lifts to `(a, b, c)` when placed under
`K = (a, b)`. If `(b,) + (c,)` is rejected as unrelated, then
`(a, b) + (a, c)` is also rejected. The shared outer alignment
never changes the answer.

Every operation on cardinality stacks must preserve this invariant. In
particular, projection fit and binary-operator compatibility both reduce
to operations on the divergent suffixes `K'`, `C'` beyond the longest
common prefix — which is exactly why the LCP, not "is one a prefix of
the other", is the right primitive for fit.

### Projection Relativizes Bindings

A projection over input `e : T @ K` preserves `K`.

Each binding expression is annotated with an effective type `C`.
Direct projection bindings and embedded struct literals are the
same site under the fit rule (see "Cardinality Fit" above): both
accept all four cases of `K' / C'` divergence, with parent
cardinality `K` and splitting `K = P ++ K'`, `C = P ++ C'`:

| Case | Stored relative |
| --- | --- |
| `K' = ()`, `C' = ()` (`C = K`) | `()` |
| `K' = ()`, `C' ≠ ()` (`C` strictly extends `K` — natural nesting) | `C'` |
| `K' ≠ ()`, `C' = ()` (`C` is a strict prefix of `K`) | `()` after a prefix `LiftNode` to `K` |
| `K' ≠ ()`, `C' ≠ ()` (divergent tails — embedding required) | `C'` after an embedding `LiftNode` to `K ++ C'` |

The divergent case broadcasts the binding's value across the
projection's row shape: for each `K`-row, the field stores the full
`C'`-shaped value of the binding for that row's slice. For example,
`customers.{name, totals: sales.total}` has `K = (A,)` and `C = (B,)`,
so `P = ()`, `K' = (A,)`, `C' = (B,)`, and LQP construction inserts a
`LiftNode` materializing `int @ (B,)` at `int @ (A, B)`. Each
customer row stores `totals : int @ (B,)` — the full sales array.

Per invariance, the same construction works at any deeper outer
context. In a projection at `K = (A, B)`, a binding at `(A, D)` (so
`P = (A,)`, `K' = (B,)`, `C' = (D,)`) lifts to `(A, B) ++ (D,) =
(A, B, D)` — the shared `(A,)` is absorbed by `K`'s outer level
rather than duplicated — and stores as `(D,)`-shaped under each
`(A, B)` row.

Wrapping or unwrapping a binding in a struct literal is a no-op
under fit: `customers.{report: {name: name, totals: sales.total}}`
and `customers.{name, totals: sales.total}` produce the same shape
for `name` and `totals`, just nested under `report` or not. This is
why direct bindings and embedded struct literals share one rule.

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
2          : int @ ()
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
but not because `BinaryExprNode` performs hidden cardinality widening. The
static typing accepts operands whose cardinalities are in a prefix
relationship, computes the longer cardinality as the target, and LQP
construction inserts `LiftNode`s for any operand whose cardinality is
shorter than the target. In fit-rule terms: binary ops require either
operand to be a (non-strict) prefix of the other, equivalently
`K' = ()` or `C' = ()` after splitting on the LCP. The divergent
case (both rests non-empty) is rejected; per the invariance
principle, this rejection is independent of any shared outer
prefix, so `(A, B) + (A, D)` is rejected for the same reason
`(B,) + (D,)` is.

So there are two distinct checks:

- **Static compatibility:** original operand cardinalities must be
  equal or prefix-related. This determines the target cardinality and the
  scalar result type. Also, at least one of them must be a prefix of
  the enclosing context `K`. An operand whose cardinality is not a
  prefix of `K` has levels beyond `K` (a list), and an operator
  between two lists is a type error: write `items.(count * price)`,
  not `items.count * items.price`. So `(A,)` with `(A,)` is valid as
  `students.(cohort + cohort)` and an error as
  `students.cohort + students.cohort`.
- **LQP validity:** after LQP construction inserts lifts, the actual
  `BinaryExprNode` operands must have exactly the target cardinality.

| original left | original right | LQP inputs to binary op | result | Meaning |
| --- | --- | --- | --- | --- |
| `()` | `()` | `(), ()` | `()` | scalar operation |
| `(A,)` | `()` | `(A,), (A,)` | `(A,)` | scalar lifted over A |
| `()` | `(A,)` | `(A,), (A,)` | `(A,)` | scalar lifted over A |
| `(A,)` | `(A,)` | `(A,), (A,)` | `(A,)` | pointwise over A |
| `(A, B)` | `(A,)` | `(A, B), (A, B)` | `(A, B)` | outer value lifted over inner B |
| `(A,)` | `(A, B)` | `(A, B), (A, B)` | `(A, B)` | same, reversed |
| `(A, B)` | `(A, B)` | `(A, B), (A, B)` | `(A, B)` | pointwise nested operation |
| `(A,)` | `(B,)` | error | error | unrelated row axes |
| `(A, B)` | `(A, D)` | error | error | shared outer axis, divergent inner axes |

The error cases are deliberate. NQL's table model is nesting-shaped, not
Cartesian-shaped. Combining unrelated tables requires an explicit
operation that introduces nesting, relationship traversal, join-like
filtering, flattening, or aggregation. A plain `+` does not invent a
Cartesian product.

The important LQP invariant is:

> Every multi-input scalar node consumes operands with exactly matching
> cardinality. Lift behavior is represented by explicit `LiftNode`s, not
> hidden inside operator evaluation.

## Lifts

A **lift** is an LQP node that materializes a value at a larger
cardinality.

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
projection bindings or struct literals:

```nql
customers.{report: {totals: sales.total}}
```

Here `sales.total` is `int @ (B,)` and the donor `customers` is
`struct{...} @ (A,)`. The lift materializes the producer at
`int @ (A, B)` by repeating the whole sales array once per customer row:

```text
LiftNode(producer=FieldAccess(Scan(sales), "total"),
         donor=Scan(customers)) : int @ (A, B)
```

Runtime evaluation does not interpret this as an optimized join or
physical query plan. Each lift carries `zip_depth`, the number of
leading levels over which the producer is paired with the donor; LQP
construction computes it from the types (today, the length of the
producer's and donor's longest common prefix). Evaluation walks
producer and donor values together:

- zip the first `zip_depth` levels of producer and donor;
- broadcast the producer across the donor's remaining levels;
- keep whatever producer suffix remains as the field's inner value.

For `customers.orders.{order_id, return_ids:
customers.returns.return_id}`, the producer has cardinality `(A, C)` and
the donor has `(A, B)`, so `zip_depth` is 1. Evaluation zips on `A`.
For each customer, it keeps that customer's full `(C,)` return ID list
and attaches the list to every `(B,)` order row for that customer,
yielding cardinality `(A, B, C)`.

Later reference-site lifts will need more metadata: the target outer
stack, fresh alignment minting for `as`, and an explicit syntactic
opt-in for nesting unrelated sources. (Same-source references don't
need a "drop the matching alignment" dedup step at the lift, because
the catalog-shared alignment scheme means same-source values already
arrive carrying the outer scope's alignment by identity.)

Lift insertion sites, phrased in terms of the fit rule (see
"Cardinality Fit" above) with parent cardinality `K` and producer
cardinality `C`, `P = lcp(K, C)`, `K = P ++ K'`, `C = P ++ C'`:

- **Projection binding or embedded struct field.** Both are the
  same site under the fit rule. Any field with `K' ≠ ()` gets a
  `LiftNode` whose target is `K ++ C'`. A literal `1` inside
  `customers.{...}` (with `customers @ (A,)`) has `K' = (A,)`, `C' = ()`, so it lifts
  to `(A,)`. `sales.total @ (B,)` inside the same projection has
  `K' = (A,)`, `C' = (B,)`, so it lifts to `(A, B)`. A field whose
  `C` shares an outer prefix with `K` but diverges (e.g.,
  `K = (A, B)`, `C = (A, D)`, giving `P = (A,)`, `K' = (B,)`,
  `C' = (D,)`) lifts to `(A, B, D)` — the shared `(A,)` is
  absorbed by `K`'s outer level rather than duplicated.
- **Binary expression.** If the operands' cardinalities are
  prefix-compatible but not equal (one is a strict prefix of the
  other), lift the shorter operand to the longer. The
  `BinaryExprNode` then receives two exact-cardinality inputs.

For:

```nql
customer.{doubled: age * 2}
```

the binary expression is not:

```text
BinaryExpr(FieldAccess(age) @ (A,), Lit(2) @ ())
```

It is:

```text
BinaryExpr(
  FieldAccess(age) @ (A,),
  LiftNode(Lit(2), donor=FieldAccess(age)) @ (A,)
) : int @ (A,)
```

The exact-input invariant gives runtime evaluation a simpler contract:
binary operators zip or map over already-aligned values. They do not
decide how to lift shorter inputs.

## Reference-Site Lift

Reference-site lift is the future mechanism for reading a value from an
outer or unrelated scope inside a more deeply many-shaped context.

Example:

```nql
customer.{orders: .orders.{owner: name}}
```

Assume `.orders` has type `struct{id: int} @ (A, B)` and outer `name`
has type `text @ (A,)`. Inside the orders projection, the active
cardinality is `(A, B)`. Reading `name` should produce `text @ (A, B)`:
the customer name is repeated for each order of that customer.

The future reference-site lift rule is an ordered stack operation, not
a set subtraction. It is the fit rule (see "Cardinality Fit") with
`S` as parent and `V` as field, plus an axis-ordering guard:

1. Compute the active projection cardinality `S` from input frames in
   scope.
2. Read the referenced value's effective cardinality `V`.
3. Let `pfx = lcp(S, V)`, the longest prefix of `V` that is also
   a prefix of `S` (i.e., `P` in the fit rule's notation).
4. If any alignment from `S` appears in `V` outside that prefix, reject
   the reference; that would mean the value already contains an active
   axis in the wrong position. (This guard is stricter than the
   projection fit rule and keeps `as` from accidentally producing a
   lift target with duplicated alignments.)
5. Insert a lift whose target cardinality is `S ++ V[len(pfx):]`
   (the fit rule's effective cardinality, `S ++ V'`).

For the example, active `S = (A, B)` and value `V = (A,)` give
`pfx = (A,)`, so the target is `(A, B) ++ () = (A, B)`, not
`(A, B, A)`. Under catalog-shared alignment this works because when
the value comes from the same catalog entry as the outer scope's input,
its A is the same A object.

The rejection case is an axis-ordering guard. If active `S = (A, B)` but
the referenced value has `V = (C, A)`, then A is already active but appears
inside the value after unrelated C, not as the shared prefix. Producing
`(A, B, C, A)` would double-count A, while silently reordering to
`(A, B, C)` would change the nesting meaning. NQL rejects this instead of
inventing an implicit axis reorder.

Three cases that this rule handles uniformly:

- *Same-source reference.* `customer.age` inside a `customer @ (A,)`
  projection. Scope walking gives `int @ (A,)`; the active stack is
  `(A,)`; the target is still `(A,)`; the column is read at its native
  alignment, pointwise per row. Today this works without an explicit
  lift because the catalog-shared A is already present on the value.
- *Cross-source reference (nesting).* `right_table` inside a
  `left_table @ (A,)` projection. Scope walking gives `... @ (B,)`;
  the active stack is `(A,)`; the target is `(A, B)`.
  Every left row holds the right_table value in this slot. Such a
  reference will require an explicit `nest` keyword so silent
  nesting can't happen by accident.
- *Nested cross-source.* A reference to an outer-scope value inside
  a two-deep projection — active `(B, A)`, value `text @ (B,)` —
  has target `(B, A)`. The outer alignment is preserved at its natural
  position; no double-counting.

This is not required for basic table projection, but the cardinality
model should leave room for it. In particular, a same-source reference
such as `customer.{name: customer.name}` should not mint a new alignment
merely because the catalog name is mentioned again — and under
catalog-shared alignment, it doesn't.

A **self-join** is the case where the user *does* want a fresh
alignment for a second reference to the same source. Two opt-ins:

- **`as`** controls *freshness*. `customer as c2` mints a fresh
  alignment C for that reference, defeating the catalog-shared
  identity that makes plain `customer` read pointwise.
- **`nest`** controls *nesting authorization*. A reference whose
  effective lift produces an extension (the cross-source case, or the
  fresh-aliased self-source case) requires an explicit `nest` so
  silent nesting can't happen by accident.

`as` and `nest` are orthogonal. A same-source pointwise read uses
neither; cross-source nesting uses `nest`; self-join uses both.
Detailed surface syntax is deferred.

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
  non-empty — without it, an empty-bindings
  projection has no path to its input and can't size the output.
  The same edge is the canonical donor for binding-site lifts. LQP
  construction passes this input LQP down while lowering projection
  items, so input-frame references and embedded struct literals use the
  exact same shape source.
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
| Field access | `struct{f: T @ R} @ K -> T @ (K ++ R)` | Composes producer and relative field cardinality. |
| Projection | preserves input `K` | Bindings are relativized into output fields. Carries an explicit `input` edge when `K` is non-empty. |
| Lift | `producer @ C -> producer @ (donor.cardinality ++ C')` where `C' = C[len(lcp(donor.cardinality, C)):]` | Materializes a value per the fit rule (see "Cardinality Fit"). Subsumes prefix lifts (when one of `donor.cardinality`, `C` is a prefix of the other, in which case `C' = ()` or no lift is needed) and embedding lifts (when their tails diverge after a shared prefix `P`). Donor's value is read only for shape. LQP construction inserts this for binding-site, operand-site, and embedded-struct field lifts; reference-site lifts add `as` freshness and nesting authorization later. |
| Binary scalar op | exact input cardinality | Prefix-compatible original operands are made exact by `LiftNode`s before the binary node. |
| Unary scalar op | preserves operand cardinality | Pointwise if non-singleton. |
| Filter | `(..., A) -> (..., A')` | Fresh innermost alignment because row set changes. |
| GroupBy | `(..., A) -> (..., G)` plus `value @ (V,)` | Fresh grouped alignment because row set and order change; fresh nested `value` alignment because each group contains a subset of original rows. |
| Aggregate | `P ++ C -> P`, `P = lcp(operand, K)`, `C` non-empty | `K` is the enclosing context: the row cardinality of the innermost projection, value projection, filter predicate or `group` `by:` frame whose input has rows (one over a single struct adds none), `()` at top level. Every axis in `C` is folded into one reduction. An operand that shares nothing with `K` is aggregated whole and lifted: `courses.{n: count(students)}` gives every course the total student count. Operands with no axis past `P` are type errors: `count(5)`, `sum(sum(courses.lectures.week))`. Empty inputs are still many-shaped: `count(students[false])` and `sum(students[false].cohort)` return `0`, and nested empties (a degree with no years) contribute nothing to the fold, while `min`/`max`/`avg` over empty inputs currently raise at execution until nullable result types exist. |
| Single row slice `[0]` | `(..., A) -> (...)` | Explicit many-to-one conversion (downcast a one-axis many-shaped value to a singleton). |
| Range slice | `(..., A) -> (..., A')` | Fresh innermost alignment. |
| `order_by` | preserves stack | Ordered flag on the innermost alignment. |
| Relationship traversal | `K -> K ++ (B,)` | Fresh inner B under each outer row. |
| Flatten | `(..., A, B) -> (..., C)` | Merges two innermost levels into fresh C. |
| Union `T @ (..., A), T @ (..., B)` | both inputs' innermost replaced by a fresh shared alignment C; outer prefixes must match | Mints a fresh innermost alignment from two inputs whose innermost alignments are typically unrelated. The outer prefixes must be alignment-equal; the innermost are not (combining them is union's job). |

`group` doesn't fit a single-row entry in this table — its output is
grouped sub-tables, not a scalar collapse, so it's materially different
from aggregate even when the top-level cardinality transition looks
similar.

For aggregates, `count(students)` reduces `students @ (A,)` to
`int @ ()`. Nested operands collapse every axis beneath the context, not
just the innermost one: at top level, `count(courses.lectures)` takes
`{...} @ (A, B)` to `int @ ()` (the total number of lectures), while
inside `courses.{n: count(lectures)}` the context is `(A,)` and the same
operand reduces to `int @ (A,)`. Likewise
`degrees.{c: sum(years.modules.credits)}` folds `int @ (A, B, C)` to one
total per degree, `int @ (A,)`. An operand that shares no axis with the
context, such as `students @ (D,)` inside `courses.{n: count(students)}`,
folds to `int @ ()` and the projection lifts it to every course row.
Because the rule is relative to `K`, an aggregate over a path that
starts at the row (`count(lectures)` inside `courses.{...}`) means the
same thing whatever outer prefix the query adds. Correlation goes by
alignment identity, not by how the path is written: inside
`courses.{...}`, `count(courses.lectures)` also shares the courses axis
and counts per course, while at top level it counts all lectures. For
the same reason, an aggregate over the context's own table is an error
rather than a whole-table total: `students[cohort = max(students.cohort)]`
and `courses.{n: count(courses)}` are rejected, because `students.cohort`
sits on the filter row's own axis. A filter mints a fresh alignment, so
`max(students[true].cohort)` reads the whole table.
Compare this with `LiftNode`, which extends cardinality, and with
`FilterNode` and `ProjectionNode`, which preserve depth. See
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
BinaryExpr(age * 2)   : int @ (A,)  # both inputs are @ (A,)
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

### Nested Relationship

Future query:

```nql
customer.{orders: .orders.{id, total: price * quantity}}
```

Assume:

```text
customer : struct{name: text} @ (A,)
.orders  : struct{id: int, price: float, quantity: int} @ (A, B)
```

The inner projection over orders preserves `(A, B)`:

```text
orders.{id, total: price * quantity}
  : struct{id: int, total: float} @ (A, B)
```

The outer projection has input cardinality `(A,)`. The `orders` binding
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
name         : text @ (A, B) after the binding-site lift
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

```nql
customer.order_by(age desc)[0]
```

- `customer : struct{name, age} @ (A,)`.
- `.order_by(age desc)` preserves the stack (ordered flag on the
  innermost alignment): `struct{name, age} @ (A,)`.
- `[0]` pops the innermost alignment: `struct{name, age} @ ()`.

`[0]` is the user-facing route from a one-axis many-shaped value to
a singleton. There is no implicit downcast.

### Equijoin Without a Declared Relationship

Future query — two independently-scanned tables joined by a
predicate, with no schema-level relationship:

```nql
left_table.{joined: right_table[l_id = r_id]}
```

Walk-through:

- `left_table : struct{l_id, ...} @ (A,)`.
- `right_table : struct{r_id, ...} @ (B,)` — different catalog
  entry, different alignment.
- Inside the outer projection, the active stack is `(A,)`. Reading
  `right_table` produces `... @ (B,)`; the reference-site lift
  prepends A → `... @ (A, B)`. The right_table is now nested under
  each outer row. (Surface form will require `nest` to make this
  explicit.)
- Filter `[l_id = r_id]`:
  - Input is the lifted right_table at `(A, B)`.
  - Predicate: `l_id @ (A,)` from outer scope, `r_id @ (A, B)` via
    field access on the lifted right_table. Predicate lowering
    lifts `l_id` to `(A, B)` before constructing the equality node, so
    the equality receives exact-cardinality operands and returns
    `bool @ (A, B)`.
  - Filter rule replaces the innermost: `(A, B) → (A, B')`.
- Binding: `joined : struct{...} @ (A, B')`. Outer output:
  `struct{joined: struct{...} @ (B',)} @ (A,)`.

A correlated equijoin via lateral scope reference plus explicit lifts:
one `LiftNode` is the structural point where nesting happens, and
another makes the outer `l_id` exact-cardinality for the predicate.

### Self-Join via `nest customer as c2`

Future query — a self-reference that *does* want a fresh alignment:

```nql
customer.{same_age: nest customer as c2[c2.age = age]}
```

`nest` authorizes the lift; `as c2` mints a fresh alignment C and
binds `c2`. Both are required: without `as`, the inner `customer`
shares the outer's catalog alignment and the comparison would
collapse to "every row equals itself"; without `nest`, an implicit
extension into a fresh alignment would be silent.

Walk-through:

- Outer projection over `customer @ (A,)`. Body scope: `(A,)`.
- `nest customer as c2`: `customer` resolves to the same catalog
  entry, `as c2` mints fresh C; the lifted reference's type is
  `customer @ (A, C)` and `c2` binds to it.
- Filter `[c2.age = age]`:
  - Input `customer @ (A, C)`.
  - Predicate: `c2.age @ (A, C)` (field access on the lifted
    binding); `age @ (A,)` from outer scope. Predicate lowering
    lifts `age` to `(A, C)` before constructing equality, so the
    predicate returns `bool @ (A, C)`.
  - Filter: `(A, C) → (A, C')`.
- Binding `same_age : struct{...} @ (A, C')`. Output:
  `struct{same_age: struct{...} @ (C',)} @ (A,)` — for each
  customer, the customers with the same age.

The single underlying `ScanNode(customer)` is shared (and CSE-able);
the fresh C alignment is what makes `c2.age` distinct from outer
`age` despite one underlying scan. Two `as`-aliased references
built from distinct AST sites are *not* CSE-equivalent — their
fresh alignments are distinct nominal identities by construction.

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
divergent projection embedding such as `(A, C)` under `(A, B)` as
`(A, B, C)`.

The remaining near-term gaps are language features rather than a
different type model: reference-site lifts, explicit syntax for nesting
unrelated sources, and alias freshness via `as`.
