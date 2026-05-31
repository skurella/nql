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

### Types are values

A type expression evaluates to a first-class runtime **value** of type
`TypeType`. A bare `struct(name: text)`, `text[]`, or `int` query is legal and
produces a type value; type values nest inside ordinary values
(`{t: struct(x: int)}`) and, because `TypeType` is cardinality-bearing, can be
columns:

```nql
students{kind: int}     -- a table with a `kind: type` column, "int" on every row
{a: int, b: text[]}     -- a struct value whose fields are the type values int and text[]
```

The scalar names (`int`, `text`, …) resolve to type values only when they are
**not** bound in scope, so a local binding still shadows them: in
`{int: 5, x: int}` the `x` reads the sibling `5`, not the type.

**Type vs value is positional.** `struct(name: text)` is a *type*; the
struct-literal `{name: text}` is a *value* — a struct whose field `name` holds
the type value `text`. Keeping the `struct(...)` keyword (rather than reusing
`{...}` for both) is what preserves this: `struct(a: int)` says "this is a
type", which a bare `{a: int}` cannot. Conceptually `struct(a: int)` is sugar
for `{a: int}::type` (cast a struct-of-types to the type it describes); both
notations could coexist once `::` lands.

`TypeType` has no surface syntax — you can't write the type of a type — so
there is no type-of-type regress to resolve. If a `typeof` ever lands, the type
of `{a: int}` is simply "a struct of types".

### Composing types, and the constant boundary

`struct(a: int)` ≡ `{a: int}::type`: a struct *type* is a struct *value whose
fields are type values*, reinterpreted as the type it describes. So a type
constructor (`struct(...)`, postfix `[]`) is annotated **primarily as a regular
value** — its fields/operand resolve through ordinary scope, sharing the exact
field-resolution path as a struct literal, so a field can reference an earlier
sibling just like any value:

```nql
struct(a: int, b: a)   -- `b` resolves to sibling `a`; the type is struct(a: int, b: int)
{t: int, u: struct(x: t)}   -- `u` is struct(x: int): `t` is the sibling type value
{t: int, u: t[]}            -- `u` is int[]
```

Bolted on top of that value resolution is **constant resolution**: the
constructor's *shape* (the `TypeValue` it denotes) is found by following each
operand to the sub-expression that produces its value and reading that
producer's shape. A literal type carries its shape directly; a sibling follows
to its producer; a reference across a projection's input frame follows
`(input_expr, field_name)` to where that field was *defined* (by node id); and a
field access (`s.t`) follows into the producing struct. So the constant shape is
recovered across projection boundaries and field accesses alike — the
cardinality of a column doesn't make its shape any less constant:

```nql
students{t: int}{u: struct(x: t)}   -- `u` is struct(x: int): `t` traces to the defining `int`
students{t: int}{u: t}{v: struct(x: u)}   -- chains across both boundaries
{s: {t: int}, u: struct(x: s.t)}    -- `s.t` traces through the field access to `int`
```

This shape is tracked in a side structure keyed by node (`type_literals` in the
annotator), **not** on `TypeType` itself: a type stays a type, and we don't put
a value on it, exactly as `IntType` doesn't carry `42`. Tracing producers
(rather than carrying the shape on the type) is what keeps the value off the
type while still recovering it across frames.

What's deferred is an operand whose shape can't be traced to a producer — a
field synthesized by a construct we don't follow (a group's `value`), or a
genuinely data-sourced type value. That errors with *"type value here must be a
constant"*:

```nql
students{k: int, c: cohort}.group_by(c){m: struct(x: value.k)}   -- error: `value` is synthesized
```

(*Passing* such a value around is still fine — only building a *new* type from
it is deferred.) That boundary moves with the `::` cast — which will accept a
type *argument* and assert it is
statically known at the cast site — and ultimately with dynamic typing, which
owns constructing types at runtime. Until then a constructed type's shape must
be known at annotation time.

### Serializing a type value to JSON

At runtime a type value stays **structured** — it is the `TypeValue` shape, not
a string — so future type operations (`::`, `typeof`, reflection) can work
structurally. The executor returns that shape unchanged; rendering to a string
is a presentation concern that happens only at the JSON boundary, in
`nql/exec/serialize.py` (`value_json_default`, the single Value→JSON path used
by both the tests and the web playground).

A type value serializes to its **canonical NQL string** — exactly what
`render_type` produces:

| type value         | JSON                 |
| ------------------ | -------------------- |
| `int`              | `"int"`              |
| `text[]`           | `"text[]"`           |
| `struct(a: int)[]` | `"struct(a: int)[]"` |

This is a deliberately flat, string encoding rather than a structural one
(`{"a": "int"}`): a string never runs out of room (nullability `int?`, unions,
aliases all extend the surface grammar and serialize for free), and it can't
collide with struct *data* — a struct value `{a: "int"}` is the JSON object
`{"a": "int"}`, distinct from the type string `"struct(a: int)"`. Operations on
types belong inside NQL, not on the emitted JSON, so there is no need for the
JSON to be structurally indexable.

It is **output-only**: we don't parse a type back out of JSON. The encoding is
lossy in the abstract (you can't tell `"int"` the type from `"int"` the text
without the schema), but every NQL value is statically typed, so the type is
always known from the query — the lossiness would only bite a future `Any`,
which doesn't exist yet.

## Three representations

```mermaid
flowchart LR
    src["source string"]
    tv["TypeValue (alignment-free IR)"]
    nt["NqlType (cardinality + alignments)"]

    src -->|parse_type| tv
    tv -->|render_type| src
    tv -->|lower| nt
```

`parse_type` runs the string through the real pipeline and takes the resulting
type value (a type expression is ordinary NQL); `lower` mints the alignments.

- **`TypeValue`** (`ScalarShape` / `StructShape` / `ArrayShape`) is the
  alignment-free shape a type expression evaluates to. It says *what* the type
  is, not *which* row axes it shares with anything.
- **`NqlType`** is the planner's type: a `TypeValue` instantiated with concrete
  `Alignment`s on its cardinality stack.

`lower(tv)` mints **one fresh `Alignment` per array axis** — the *only* place
row axes are created from a written type, used when registering a schema entry
(`schema_type(s)` = `lower(parse_type(s))`).

Only the `src ↔ tv` *render* edge (`render_type`) and the `TypeValue` IR itself
live in prod `nql/type_syntax.py` — those are what the annotator and serializer
need. The `src → tv` edge has no dedicated prod evaluator: `parse_type` reuses
the real pipeline, executing the type expression (it is ordinary NQL) and taking
the type value out of the result. That plus `lower` (hence `schema_type`) is a
test convenience in `tests/type_strings`: production parses no type strings and
builds catalogs as `StructType`/`FieldDef` directly. The diagram is the
conceptual model; a future `::` cast that needs `lower` at runtime would re-home
it where it's used. There is no reverse `NqlType → TypeValue` direction today —
nothing needs to drop alignments back off a planner type — so none is coded.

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
equality just works: two independently parsed tables are `==`. (The
pre-`TypeValue` representation could never be `==` — fresh `Alignment`s always
diverged.)

## Note: two renderers

`render_type` is the user-facing form. It lives in `nql/type_syntax.py` and is
reused across layers: the JSON serializer (`nql/exec/serialize.py`) renders a
type *value* with it, and `lqp_format` uses it to print a `literal` node that
carries one. Keeping it in `type_syntax` (not in `exec`) is deliberate — it
depends only on the type IR, so both the planner and exec layers reuse it
without one depending on the other.
`lqp_format.TypeFormatter` is a *separate* internal debug renderer that
deliberately *shows* alignments (`{name: text} @ (A,)`) for inspecting the
cardinality machinery in LQP snapshots; it and `render_type` serve different
audiences and are not interchangeable.
