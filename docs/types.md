# Types

The user-facing syntax for **writing** and **rendering** an `NqlType`. The
internal type model (cardinality stacks, `Alignment`) lives in
`docs/cardinality.md`; this document covers only the surface form.

> **Scope.** Today this grammar backs the test catalog and round-trip tests.
> It is the substrate the future `::` operator (and any schema/parameter
> syntax) will reuse — `::` itself is not yet implemented.

## Grammar

A type is built from three things:

- **scalars** — `int`, `text`, `float`, `bool`, `timestamp`
- **`struct(field: type, ...)`** — a record; fields may be any type, nested
- **`[]`** — a postfix marker adding one cardinality axis

```
int
text[]                                  -- an array of text
struct(name: text, age: int)            -- a singleton struct
struct(name: text, age: int)[]          -- a table with columns name, age
struct(orders: struct(total: float)[])[]-- rows, each with a nested orders table
float[][]                               -- a nested array of floats
```

There is no dedicated `table(...)` type: a table is just `struct(...)[]`.
`[]` composes — stacking it nests axes, and it applies to scalars
(`text[]`, an array of text, is the type of `customers.name`) as well as
structs.

## Alignment-agnostic by design

Internally each `[]` is a nominal `Alignment` (`docs/cardinality.md`): two
columns from the same scan share a row axis, two from different scans do not.
The surface syntax **cannot** express *which* axis — it only counts them. So:

- `parse_type` mints a **fresh** `Alignment` per `[]`. The parsed type has the
  right cardinality *arity* but no shared-axis identity with anything else.
- `render_type` collapses axis identity back to `[]`-depth, hiding alignments.

Because identity is unwritable, two independently parsed tables are
*structurally* equal but never `==` (their `Alignment` objects differ).

## Round-trip invariant

The exact invariant is on **strings**:

```
render_type(parse_type(s)) == s        -- for every canonical type string s
```

`parse_type` and `render_type` are inverses on the writable subset of types.
The reverse direction (`parse_type(render_type(t))`) recovers `t` only *up to
alignment identity* — same fields, same `[]`-depth, fresh axes — which is why
the round-trip test compares rendered strings rather than raw type equality.

## Note: two renderers

This `render_type` is the user-facing form. `lqp_format.TypeFormatter` is a
separate, internal debug renderer that deliberately *shows* alignments
(`{name: text} @ (A,)`) for inspecting the cardinality machinery in LQP
snapshots. They serve different audiences and are not interchangeable.
