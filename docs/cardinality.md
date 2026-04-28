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
3. The answer must fit the existing commitments in `docs/scope.md` and
   `docs/lqp.md`: scope flows down, results flow up, and scalar
   expressions are ordinary LQP nodes rather than expressions owned by a
   table operator.

This document chooses a cardinality stack attached to every LQP type.
That stack is the local information an annotator, builder, or executor
needs to decide whether a node runs once, pointwise over rows, or
pointwise inside nested rows.

## Commitments

Three earlier design choices shape the model:

- **Single-tier LQP.** Per `docs/lqp.md`, `BinaryExprNode(+, l, r)` is a
  normal LQP node. It does not live inside a projection operator. So the
  node's own input and output types must say whether it is scalar or
  pointwise addition. If one operand starts at a shorter cardinality, the
  builder inserts a `LiftNode` before the binary node; the binary node
  itself receives exact-cardinality inputs.
- **Scope symmetry.** Per `docs/scope.md`, annotation and execution both
  use `visit(node, scope) -> result`. Tables cannot require a second
  hidden row-context scope that only one phase understands.
- **NQL nests.** A struct field can itself be many-shaped. A table is not
  a separate island in the planner; it is a struct value whose
  cardinality says "many rows".

## Terminology

### Alignment

An **alignment** is a nominal row axis. Two values with the same
alignment in the same stack position correspond pointwise at that level.
Object identity is enough for the prototype.

Operators that create or change row sets mint alignments:

- In the current prototype, catalog registration creates the alignment
  for a table's rows, and `ScanNode(customer)` surfaces that
  catalog-stored alignment.
- A future filter over `customer @ (A,)` will produce `customer @ (A',)`
  because the row set changed.
- A future relationship traversal from `customer @ (A,)` to orders will
  produce an inner alignment, giving orders type `struct{...} @ (A, B)`.

Alignments are compile-time identities — meaning "not runtime data,"
not "per-query." In our prototype an alignment is created once when a
table is registered with the catalog and persists for the catalog's
lifetime; every scan of that table surfaces it. Operators that change
row sets (filter, future aggregates, etc.) mint fresh alignments when
they do.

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

The rightmost alignment is the innermost axis. Aggregate and single-row
slice operators pop the rightmost axis. Filter-like operators replace
the rightmost axis with a fresh one.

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
like `customer{c: customer.name}` read pointwise per row without any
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

`StructType.fields` stores field types **relative to the struct's own
cardinality**.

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
customer{doubled: age * 2}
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
customer{x: age}{y: x}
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

This rule is used by dot access, projection input-frame references,
bare projection fields, and `*`.

The helpers in `nql/types.py` give names to the two directions and
to the type relation that decides whether two operands can be
combined:

- **`lift_cardinality(t, prefix)`** — composes `prefix ++ t.cardinality`.
  Used wherever a relative field type needs to become effective
  (field access, input-frame resolution).
- **`lower_cardinality(t, prefix)`** — strips `prefix` from
  `t.cardinality`. Used by the projection rule when storing a
  binding's effective type as a relative field type.
- **`common_cardinality(x, y)`** *(Stage 2)* — pure type relation
  returning the longer of two prefix-related stacks (the target
  both can be lifted to), or `None` if neither is a prefix of the
  other. The annotator uses it; the LQP builder consults its result
  to decide where to insert `LiftNode`s.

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

### `{*}` Over a Table

`{*}` means the same thing for tables as for structs: include every
input field that the projection has not already emitted. Under
cardinality, each input field reaches the projection body via
`FieldAccess`, which lifts the field's relative type by the input's
cardinality. So `customer{*}` produces a struct whose fields are
`name : text @ (A,)`, `age : int @ (A,)` (effective) — each lifted
to `(A,)` for free, then relativized back to `()` when stored. No
new mechanism.

### Projection Relativizes Bindings

A projection over input `e : struct{...} @ K` preserves `K`.

Each binding expression is annotated with an effective type. Before it
is stored as an output field, its cardinality is checked against `K` and
then relativized:

| Binding effective cardinality | Allowed? | Stored field cardinality |
| --- | --- | --- |
| `K` | yes | `()` |
| shorter prefix of `K` | yes, after lift | `()` |
| strict extension of `K`, such as `K ++ (B,)` | yes for nested fields | `(B,)` |
| unrelated to `K` | no | n/a |

The first prototype may reject some rows in this table until the
corresponding lift or nested-field operation exists. The invariant above
is still the target shape.

Worked example:

```nql
customer{name, doubled: age * 2}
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
annotator accepts operands whose cardinalities are in a prefix
relationship, computes the longer cardinality as the target, and the
builder inserts `LiftNode`s for any operand whose cardinality is shorter
than the target.

So there are two distinct checks:

- **Annotation compatibility:** original operand cardinalities must be
  equal or prefix-related. This determines the target cardinality and the
  scalar result type.
- **LQP validity:** after the builder inserts lifts, the actual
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
| `(A, B)` | `(A, C)` | error | error | shared outer axis, divergent inner axes |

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
customer{tag: 1}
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

For the first table prototype, a lift can be implemented with a donor
edge: the lift reads the donor's row count and repeats the producer's
value to match it.

```text
LiftNode(producer=Lit(1), donor=Scan(customer)) : int @ (A,)
```

That donor-edge form is enough for singleton lifts and struct lifts
inside a projection. Later reference-site lifts will need more metadata:
the target outer stack, fresh alignment minting for `as`, and an
explicit syntactic opt-in for nesting unrelated sources. (Same-source
references don't need a "drop the matching alignment" dedup step at
the lift, because the catalog-shared alignment scheme means same-source
values already arrive carrying the outer scope's alignment by
identity.) The narrow prototype lift should either be named
accordingly or be designed so those fields can be added without
changing the meaning of existing nodes.

Lift insertion sites in the first useful table prototype:

- **Projection binding.** If a binding's effective cardinality is a
  shorter prefix of the projection input cardinality, lift it to the
  projection input cardinality before wiring it into the output
  `ProjectionNode`.
- **Binary expression.** If the operands are prefix-compatible but not
  equal, lift the shorter operand to the longer operand's cardinality.
  The `BinaryExprNode` then receives two exact-cardinality inputs.
- **Struct literal in a table projection.** If a struct literal adopts
  the enclosing projection's cardinality, lift each field to that
  cardinality before assembling the struct. This keeps the runtime value
  row-shaped at every row rather than lifting a whole singleton struct
  after construction.

For:

```nql
customer{doubled: age * 2}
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

The exact-input invariant gives the executor a simpler contract: binary
operators zip or map over already-aligned values. They do not decide how
to lift shorter inputs.

## Reference-Site Lift

Reference-site lift is the future mechanism for reading a value from an
outer or unrelated scope inside a more deeply many-shaped context.

Example:

```nql
customer{orders: .orders{owner: name}}
```

Assume `.orders` has type `struct{id: int} @ (A, B)` and outer `name`
has type `text @ (A,)`. Inside the orders projection, the active
cardinality is `(A, B)`. Reading `name` should produce `text @ (A, B)`:
the customer name is repeated for each order of that customer.

The future reference-site lift rule is an ordered stack operation, not
a set subtraction:

1. Compute the active projection cardinality `S` from input frames in
   scope.
2. Read the referenced value's effective cardinality `V`.
3. Let `pfx` be the longest prefix of `V` that is also covered by `S`
   in the same order.
4. If any alignment from `S` appears in `V` outside that prefix, reject
   the reference; that would mean the value already contains an active
   axis in the wrong position.
5. Insert a lift whose target cardinality is `S ++ V[len(pfx):]`.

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

This is not required for the first flat-table prototype, but the
cardinality model should leave room for it. In particular, a same-
source reference such as `customer{name: customer.name}` should not
mint a new alignment merely because the catalog name is mentioned
again — and under catalog-shared alignment, it doesn't.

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

The LQP type model is independent of runtime layout. For the POC
executor, use row-major values because they match the language
semantics directly. Conceptually:

```text
Scalar = int | float | str | bool
Row    = dict[str, Value]
Table  = list[Row]
Struct = dict[str, Value]
Value  = Scalar | Struct | Table
```

The actual implementation collapses Row/Table/Struct into one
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
- `customer{}` evaluates to `[{}, {}, ...]`; the row list carries the
  length even with no fields. This requires `ProjectionNode` to carry
  an explicit `input` edge whenever its output cardinality is
  non-empty (see [docs/lqp.md](lqp.md)) — without it, an empty-bindings
  projection has no path to its input and can't size the output.
  The same edge is the canonical donor for binding-site lifts.
- Nested tables are ordinary fields whose values are lists of rows.

The type system and builder still control behavior. A binary op whose
output type is `int @ (A,)` receives operands that are already both
`int @ (A,)`, so it can be executed by zipping rows or by extracting
columns. The prototype does not need column-major storage to validate
the language model.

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
| Lift | `producer @ K -> producer @ donor.cardinality` | Materializes a value at a larger cardinality. Donor's value is read only for its row count (`len`). Stage 2 introduces this for binding-site and operand-site lifts; reference-site lifts add `as` freshness and nesting authorization later. |
| Binary scalar op | exact input cardinality | Prefix-compatible original operands are made exact by `LiftNode`s before the binary node. |
| Unary scalar op | preserves operand cardinality | Pointwise if non-singleton. |
| Filter | `(..., A) -> (..., A')` | Fresh innermost alignment because row set changes. |
| Aggregate | `(..., A) -> (...)` | Pops innermost alignment. Input must be non-empty — `5.count()` is a type error. |
| Single row slice `[0]` | `(..., A) -> (...)` | Explicit many-to-one conversion (downcast a one-axis many-shaped value to a singleton). |
| Range slice | `(..., A) -> (..., A')` | Fresh innermost alignment. |
| `order_by` | preserves stack | Ordered flag on the innermost alignment. |
| Relationship traversal | `K -> K ++ (B,)` | Fresh inner B under each outer row. |
| Flatten | `(..., A, B) -> (..., C)` | Merges two innermost levels into fresh C. |
| Union `T @ (..., A), T @ (..., B)` | both inputs' innermost replaced by a fresh shared alignment C; outer prefixes must match | Mints a fresh innermost alignment from two inputs whose innermost alignments are typically unrelated. The outer prefixes must be alignment-equal; the innermost are not (combining them is union's job). |

`group_by` is a planned operator that doesn't fit a single-row entry
in this table — its output is grouped sub-tables, not a scalar
collapse, so it's materially different from aggregate even when the
top-level cardinality transition looks similar. Shape is deferred to
its own design.

## Worked Examples

### Flat Scan and Projection

Query:

```nql
customer{name, doubled: age * 2}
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
customer{x: age}{y: x}
```

The inner projection:

```text
customer{x: age} : struct{x: int} @ (A,)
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
customer{orders: .orders{id, total: price * quantity}}
```

Assume:

```text
customer : struct{name: text} @ (A,)
.orders  : struct{id: int, price: float, quantity: int} @ (A, B)
```

The inner projection over orders preserves `(A, B)`:

```text
orders{id, total: price * quantity}
  : struct{id: int, total: float} @ (A, B)
```

The outer projection has input cardinality `(A,)`. The `orders` binding
has effective cardinality `(A, B)`, which is a strict extension of the
outer projection cardinality. Relativizing against `(A,)` stores only the
suffix:

```text
customer{
  orders: struct{id: int, total: float} @ (B,)
} @ (A,)
```

That says each customer row has an `orders` field that is many-shaped
inside the row.

### Outer Reference Inside Nested Projection

Future query:

```nql
customer{name, orders: .orders{owner: name}}
```

Inside the orders projection:

```text
orders input : struct{...} @ (A, B)
name         : text @ (A,) before reference-site lift
name         : text @ (A, B) after reference-site lift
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
left_table{joined: right_table[l_id = r_id]}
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
    field access on the lifted right_table. The predicate builder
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
customer{same_age: nest customer as c2[c2.age = age]}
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
    binding); `age @ (A,)` from outer scope. The predicate builder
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
customer{doubled: age * 2}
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

Row-major execution makes the semantic prototype simpler. The LQP still
has enough type information for a future column-major backend.

## Prototype Milestones

The first implementation can land in reviewable commits without making
each commit a complete user-facing language slice.

1. Add cardinality stacks, relative field-type helpers, scans, and
   row-major table execution. This checkpoint may reject singleton lifts
   such as `customer{tag: 1}`.
2. Add basic `LiftNode` insertion for singleton-to-table lift and scalar
   operations such as `age * 2`; binary operators continue to require
   exact-cardinality inputs.
3. Add nested table producers, reference-site lifts, and explicit syntax
   for nesting and alias freshness.

The important invariant across all milestones is that `StructType.fields`
remain relative, while LQP node `output_type`s remain effective.
