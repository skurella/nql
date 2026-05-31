# Types

How types are written, and how the written form relates to the planner's
cardinality-bearing `NqlType`. The internal type model (cardinality stacks,
`Alignment`) lives in `docs/cardinality.md`; this document covers the surface
syntax and the representations either side of it.

## Types are expressions

There is **one** grammar. A type expression — `int`, `struct(name: text)`,
`text[]` — is an ordinary expression, parsed by the same parser as every
query. Its inferred type is `TypeType` (the type of a type value).

The three building blocks:

- **scalars** — `int`, `text`, `float`, `bool`, `timestamp` (bare name refs)
- **`struct(field: type, ...)`** — a record constructor; fields may be any type
- **`[]`** — a postfix that arrays the preceding type (one cardinality axis)

```nql
int
text[]                                  -- an array of text
struct(name: text, age: int)            -- a singleton struct
struct(name: text, age: int)[]          -- a table with columns name, age
struct(orders: struct(total: float)[])[]-- rows, each with a nested orders table
float[][]                               -- a nested array of floats
```

There is no dedicated `table(...)` type: a table is just `struct(...)[]`. `[]`
composes — stacking it nests axes, and it applies to scalars (`text[]`, the
type of `customers.name`) as well as structs.

`struct` and the scalar names are **contextual**, not reserved: `{struct: 1}`
and `t.struct` still parse, because type syntax is only recognized where a type
is being formed.

### The ringfence (until `::` lands)

Because types are expressions, you *could* write one where a value is
expected. For now that is an error — **a type value cannot be used as a data
value** (`{t: struct(x: int)}`, a bare `struct(name: text)` query, `text[]` as
a query all fail annotation). This keeps the unified grammar without committing
to runtime type values or reflection; the restriction lifts when those land.
`TypeType` itself has no surface syntax — you can't write the type of a type —
so there is no type-of-type regress to resolve yet.

## Three representations

```mermaid
flowchart LR
    src["source string"]
    tv["TypeValue (alignment-free IR)"]
    nt["NqlType (cardinality + alignments)"]

    src -->|parse_type| tv
    tv -->|render_type| src
    tv -->|lower| nt
    nt -->|abstract| tv
```

`parse_type` is `const_eval_type` after parsing; `lower` mints the alignments
and `abstract` drops them.

- **`TypeValue`** (`ScalarShape` / `StructShape` / `ArrayShape`) is the
  alignment-free shape a type expression evaluates to. It says *what* the type
  is, not *which* row axes it shares with anything.
- **`NqlType`** is the planner's type: a `TypeValue` instantiated with concrete
  `Alignment`s on its cardinality stack.

`lower(tv)` mints **one fresh `Alignment` per array axis** — the *only* place
row axes are created from a written type, used when registering a schema entry
(`schema_type(s)` = `lower(parse_type(s))`). `abstract(t)` is the inverse:
it drops alignments, folding each cardinality axis back into an `ArrayShape`.

Lowering naturally produces the *relative* representation
(`docs/cardinality.md`): `lower("struct(a: int, b: int)[]")` gives a struct
with cardinality `(A,)` whose fields `a`, `b` carry no cardinality of their own
— the columns share the table's one axis implicitly. The surface syntax cannot
express axis *sharing*, and it never needs to.

## Round-trip invariant

The exact invariant is on **strings**:

```
render_type(parse_type(s)) == s        -- for every canonical type string s
```

Because a `TypeValue` carries no alignment identity, ordinary structural
equality just works: two independently parsed tables are `==`, and
`abstract(lower(tv)) == tv`. (The pre-`TypeValue` representation could never be
`==` — fresh `Alignment`s always diverged.)

## Note: two renderers

`render_type` (and `render_nql_type`, which is `render_type ∘ abstract`) is the
user-facing form. `lqp_format.TypeFormatter` is a separate, internal debug
renderer that deliberately *shows* alignments (`{name: text} @ (A,)`) for
inspecting the cardinality machinery in LQP snapshots. They serve different
audiences and are not interchangeable.
