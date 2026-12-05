# Semi-structured data

A snapshot of the design discussion on querying data without a schema,
such as a JSON file whose shape is not declared. It records the design
space, the decisions taken so far and the questions left open, so that
the discussion can resume from this document alone.

**Decided** marks a decision the owner took; each can be revisited.
**Assumed** marks a working assumption made to move on. **Open** marks a
question not yet discussed. **Punted** marks a question discussed and
deferred.

The guiding principle: the core language must be consistent and concise,
with as few corner cases as possible. Breaking compatibility is fine.

## The problem

Every example uses one JSON file. The catalog entry `events` holds it as a
list of dynamic values, `list(dynamic)`; the entry `doc` holds the same
file as one dynamic value, `dynamic`.

```json
[
  {"id": 1, "user": {"name": "Ann", "age": 34},   "tags": ["new", "vip"], "amount": 10},
  {"id": 2, "user": {"name": "Bob"},              "tags": "vip",          "amount": "12.5"},
  {"id": 3, "user": null,                                                 "amount": null},
  {"id": 4, "user": {"name": "Cy", "age": "41"},  "tags": [],             "amount": [3, 4]}
]
```

`amount` is a number, a string, null or a list; `tags` is a list, a
single string, missing or empty; `user` is sometimes null and `user.age`
is a number, a string or missing.

The LQP builder types every node, gives it a
[cardinality](cardinality.md) and resolves every name
([scope.md](scope.md)) before execution. This file gives none of the
three. Cardinality is the hard part: whether `tags` adds an axis decides
where lifts go and what an aggregate folds, and here the answer differs
per row.

## How other languages do it

| Language | Navigate without a cast? | Operators on the raw value? | Missing vs JSON null | Failed conversion | Arrays |
|---|---|---|---|---|---|
| Snowflake `VARIANT` | yes, `v:user.name` gives `VARIANT` | some implicit casts | missing gives SQL NULL; JSON null is a `VARIANT` | `::` raises; `TRY_CAST` gives NULL | one value; `FLATTEN` to rows |
| BigQuery `JSON` | yes, `j.user.name` gives `JSON` | no: `INT64(j)`, `LAX_INT64(j)`, … | missing gives SQL NULL; JSON `null` is distinct | strict functions raise; `LAX_` convert or give NULL | `JSON_QUERY_ARRAY` then `UNNEST` |
| DuckDB `JSON` | yes, `->` and `->>` | no | missing gives NULL; JSON null is distinct | `CAST` raises; `TRY_CAST` gives NULL | one value; unnest explicitly |
| PartiQL / SQL++ | yes | yes, checked at run time | `MISSING` and `NULL` are distinct | permissive mode gives `MISSING`; strict mode raises | `[*]` paths, `FROM x, x.arr` |
| jq | yes | yes, checked at run time | both `null` | raises; `?` suppresses | `.[]` yields many results, so cardinality is decided at run time |
| TypeScript `unknown` / `any` | `unknown`: no, narrow first; `any`: yes | `unknown`: no; `any`: yes, unchecked | `undefined` vs `null` | n/a | n/a |
| C# `dynamic` | yes | yes, bound at run time | n/a | raises at run time | n/a |

## Decisions

### What a dynamic value allows before a cast (Decided)

`dynamic` is a new element type. Write `d` for a value of it.

| Option | Rule |
|---|---|
| Cast first (TypeScript `unknown`) | `d` admits only `d::T`. |
| **Navigate, then cast** (Snowflake, BigQuery) | `d.f : dynamic?`, and the steps `.(e)`, `.{…}` and `[p]` apply; any operator, aggregate or function on `d` is an annotation error; `d::T : T`, checked at run time. |
| Anything goes (jq, PartiQL, C#) | `d op x : dynamic?`, with a run-time error when the kinds do not fit. |

**Decided: navigate, then cast.** Casting first makes every field name be
written twice. Allowing anything drags run-time typing into every
operator and aggregate, and a wrong query fails only when the data
happens to contain the offending row. The cast is the one place where
the data is checked against the query.

| Query | Cast first | Navigate, then cast | Anything goes |
|---|---|---|---|
| `events.(it.user.name)` | annotation error | `["Ann", "Bob", null, "Cy"]` of type `list(dynamic?)` | same |
| `events.(it.id + 1)` | annotation error | annotation error | `[2, 3, 4, 5]` of type `list(dynamic?)` |
| `sum(events.(it.amount))` | annotation error | annotation error | run-time error: `"12.5"` is text |
| `events[it.user.age > 30]` | annotation error | annotation error | run-time error on row 4 |

A convenience, **Punted** (not to be built yet): a function whose
parameter fixes the target type without the element type casts a dynamic
argument implicitly. `count(doc)` would mean `count(doc::list(dynamic))`
and give `4`, raising when `doc` is not an array; `flatten` may qualify as
`list(list(dynamic))`. `avg(events.id)` stays an annotation error, since
`avg` needs to know whether the elements are `int` or `float`.

### Where a list level comes from (Decided)

Given the previous decision, a JSON array can reach only the steps `.f`,
`.(e)`, `.{…}` and `[p]` before a cast; operators, aggregates and
functions need a cast, and a cast to `list(T)` creates its axis where the
builder sees it. The question is what a step does on a dynamic value that
holds an array.

| Option | Rule |
|---|---|
| Opaque until cast | A step treats `d` as one element whatever it holds; `d.f` on an array gives null (Snowflake). |
| **Steps look inside, result stays one value** | `d.(e)` evaluates `e` per element when `d` holds an array and once otherwise, the rule [types.md](types.md) gives for a step on a list or a single value, applied at run time. `d.f` reads `f` through every array level, as static field access does. The result is one `dynamic` value; a typed result of `e` is converted back to `dynamic`. |
| The data decides the cardinality | An array that a step meets becomes an axis that the static language sees after the step. |

`d::list(T)` is in every option the only way to get an axis; it mints a
fresh alignment.

**Decided: steps look inside, and the result stays one value.**

| Query | Opaque until cast | Steps look inside | Data decides |
|---|---|---|---|
| `doc.user.name` | `null` | `["Ann", "Bob", null, "Cy"]`, one value of type `dynamic?` | `["Ann", "Bob", null, "Cy"]` of type `list(dynamic?)` |
| `(doc::list(dynamic)).(it.user.name)` | `["Ann", "Bob", null, "Cy"]` of type `list(dynamic?)` | same | same |
| `events.(it.tags.(it::text))` | raises on row 1 | `[["new", "vip"], "vip", null, []]` of type `list(dynamic?)` | same values, but no type says "text in some rows, a list of text in others" |
| `events.(it.tags.(it::text) = "vip")` | raises on row 1 | annotation error: the left side is `dynamic?` | `[[false, true], true, null, []]`: `=` is pointwise in some rows only |
| `events.(it.tags.(it::text = "vip"))` | raises on row 1 | `[[false, true], true, null, []]` of type `list(dynamic?)` | same values, no type for them |

Why letting the data decide is inconsistent, not only costly: an
`NqlType` gives one cardinality per node, and these rules read it to
decide what a query means (each checked on `main` at 32d3db5):

| Rule | What data-decided cardinality would need |
|---|---|
| Lift: in `customers.(orders.status = "shipped")` the builder lifts `"shipped"`, giving `[[true, false], [true], [false]]`. | Lifting decided per row; the result is a list in some rows and a single value in others. |
| Aggregates: `count(1)` is an annotation error. | `count` valid in some rows only: a new run-time error, or a rule that a single value counts as 1. |
| Filters: `{a: 1}[a > 0]` is an annotation error. | A filter after a dynamic step valid in some rows only. |
| Two lists: `customers.id + customers.id` is an annotation error. | The check moves to run time. |
| Alignment: values pair only where the scope says so. | A step over data has no alignment to pair by. |

Making it consistent needs either a new kind of cardinality, "a list or
a single value, per row", that every rule in [cardinality.md](cardinality.md)
must handle, or the result of a dynamic step to be dynamic again, which
is the decided option.

The decided option is also more consistent than "opaque until cast": a
typed path and a dynamic path agree once the cast succeeds, so `(d.f)::T`
equals `(d::S).f` for the static type `S` that matches the data.
`customers.orders.status` reads `status` through both list levels; so
does `doc.user.name`. With opaque arrays, `doc.user.name` is null while
`(doc::list(struct{user: struct{name: text}?})).user.name` is
`["Ann", "Bob", null, "Cy"]`.

Cost: the steps run their body per element of an array met at run time;
names from enclosing frames are then lifted at run time over those
elements, inside the executor. The types and
[cardinality.md](cardinality.md) do not change.

### Null and missing fields (Decided)

| Option | Rule |
|---|---|
| **One null** | JSON null and a missing field both give NQL's null. `dynamic` never holds null; null lives in `dynamic?`, so `d.f : dynamic?`, and a chain `it.user.name` skips null under the rule for a step on an optional value. |
| JSON null is a dynamic value (Snowflake, BigQuery) | Distinct from NQL null; a missing field is NQL null. |
| `MISSING` and `NULL` (PartiQL) | Two distinct absent values. |

**Decided: one null.** It reuses `T?`, `??`, `has_value` and `!` from
[types.md](types.md) unchanged. What is lost is the difference between a
missing field and an explicit null; a function such as
`has_field(d, "user")` could recover it.

| Query | One null | JSON null is a value | `MISSING` and `NULL` |
|---|---|---|---|
| `events.(has_value(it.user))` | `[true, true, false, true]` | `[true, true, true, true]` | depends on `has_value`'s treatment of `NULL` |
| `events.(has_value(it.tags))` | `[true, true, false, true]` | same | same, via `MISSING` |

Inside a present dynamic array an element can be null:
`doc.user.name` is the one value `["Ann", "Bob", null, "Cy"]`.

### What `.f` gives on a number, text or bool (Decided)

**Decided: null**, as in Snowflake and BigQuery: "this value has no field
`f`", the same as a missing field. jq raises instead. A bad shape then
surfaces at the cast, where the query chooses between raising and null.

| Query | Null (decided) | Raise |
|---|---|---|
| `events.(it.amount.value)` | `[null, null, null, [null, null]]` | raises on row 1 |
| `events.(it.tags.label)` | `[[null, null], null, null, []]` | raises on row 2 |
| `events.(it.user.name)` | `["Ann", "Bob", null, "Cy"]` | same: row 3's null is skipped |

### What a cast does with null and with a value that does not fit (Assumed)

| Option | `x::T` | `x::T?` |
|---|---|---|
| **A cast asserts** | null raises; a value that does not fit raises | null gives null; does not fit raises |
| The current spec ([query-language.md](query-language.md#casts-and-optional-types)) | annotation error for an optional `x`; write `x!::T` or `x::T?` | as above |
| An optional target absorbs failure | as "asserts" | null gives null; does not fit gives null |

**Assumed: a cast asserts**, together with a separate **cast if**
operator, whose syntax is still open:

```
x::T    -- null → raise;  doesn't fit → raise
x::?T   -- null → null;   doesn't fit → null;  type T?
```

So a cast from an optional value to a type that is not optional is a
run-time check, like `!`, not an annotation error; `x!::T` means `x::T`.
This direction also concerns typed values. It belongs to the type
catalog session, which owns casts between ordinary types and from
optional values; this design covers only what casting a dynamic value
means.

| Query | Result |
|---|---|
| `events.(it.id::int)` | `[1, 2, 3, 4]` of type `list(int)` |
| `events.(it.user.age::int)` | raises on row 2: the age is missing |
| `events.(it.user.age::?int)` | `[34, null, null, 41]` of type `list(int?)` |
| `events.(it.amount::?float)` | `[10.0, 12.5, null, null]` of type `list(float?)` |
| `events[has_value(it.amount::?float)].(it.id::int)` | `[1, 2]` |

Mixing absent and malformed is the cost of `::?`: in
`it.amount::?float ?? 0.0`, row 2's `"12.5"` would convert but row 4's
`[3, 4]` and row 3's null both give `0.0`. A cast to a struct is all or
nothing: one field that does not fit makes the whole value fail.

### Does a cast convert (Decided)

| Option | Rule |
|---|---|
| Check the kind only | A number fits `int` (no fraction) or `float`, a string `text`, a JSON boolean `bool`, an array `list(T)` when every element fits, an object `struct{…}` when every declared field fits (missing fields must be optional; extra fields are ignored). `"12.5"::float` does not fit. |
| **One cast table that converts** | View the dynamic value at its natural type (number, text, bool, list or struct) and apply the static cast from that type. |

**Decided: an explicit cast converts**, and `x::?T` converts wherever
`x::T` would. `"12.5"::float` is `12.5`.

A cast names the type of the whole value (the owner's decision 7 in the
type catalog session, #151): on a list, the target is a list type with the
same list levels and the same `?`s. For `events : list(dynamic)`, write
`events::list(struct{id: int})`; `events::struct{id: int}` is an
annotation error. On one dynamic value, the target states every list level
there is: `doc::list(int)` makes the array a list. To clean a column row by
row, cast inside a projection: `events.(amount::?float)` is
`[10.0, 12.5, null, null]`, while `events.amount::?list(float?)` is null as
a whole, because one row (`[3, 4]`) does not convert. Which conversions exist (for
example `12.5::int`, `10::text`) is **Open**, a question for the static
cast table, decided once for typed and dynamic values.

### Name resolution (Decided, with a detail Punted)

[scope.md](scope.md) derives a projection's input frame from the struct
fields of its input's type. A `dynamic` element declares none.

| Option | Rule |
|---|---|
| No names from the element | The input frame over a dynamic element is empty: write `it.id`. |
| Every name resolves against the element | The input frame accepts any name, `it.<name> : dynamic?`, and, being searched first, hides every enclosing name. |
| **Element as fallback** | A name resolves against the element only when no enclosing frame has it. |

**Decided: element as fallback.** Rejected: every name resolving against
the element. When steps over dynamic values nest, the innermost element
claims the name, as for every other name (**Decided**). `*` on a dynamic
element is an annotation error: its fields are unknown when the plan is
built.

| Query | No names | Every name | Element as fallback |
|---|---|---|---|
| `events.(id::int)` | annotation error | `[1, 2, 3, 4]` | `[1, 2, 3, 4]` |
| `events.(idd::?int)` (a typo) | annotation error | `[null, null, null, null]` | `[null, null, null, null]` |
| `{cutoff: 2, late: events[it.id::int > cutoff]}` | `late` holds rows 3 and 4 | annotation error: `cutoff` is `dynamic?` | as "no names" |
| `{id: 0, rows: events.(id::int)}` | `{id: 0, rows: [0, 0, 0, 0]}` | `{id: 0, rows: [1, 2, 3, 4]}` | `{id: 0, rows: [0, 0, 0, 0]}` |
| `events::list(struct{id: int, user: dynamic?}).{id, name: user.name::?text}` | `[{id: 1, name: "Ann"}, {id: 2, name: "Bob"}, {id: 3, name: null}, {id: 4, name: "Cy"}]` | same | same |

The order of the fallback against other frames is **Punted**. Two
orders are on the table:

- **Catalog names win**: the element is consulted after every frame,
  the catalog included. Adding a catalog entry, or an enclosing field,
  can change what a bare name inside a dynamic step means. Cost: one
  extra pass in `resolve`.
- **Siblings, then the element, then enclosing frames**: the fields
  already built in the innermost struct (the siblings of the field being
  defined) win; then the dynamic element; then the other enclosing frames
  and the catalog as the fallback. Siblings win under both orders; they
  differ for a name from an outer frame, such as `cutoff` in
  `{cutoff: 2, report: {late: events[it.id::int > cutoff]}}`. Read
  statically, this order lets the element claim every name that is not a
  sibling, so `cutoff` is `it.cutoff : dynamic?` and the comparison is an
  annotation error. Read at run time, "the element's field if it has one,
  else the enclosing name" needs a node that chooses per row, whose type
  is `dynamic?` because one branch is dynamic, so the query would need
  `cutoff::int`. Cost: a new choosing node in the LQP and the executor,
  a type rule for it, and enclosing values that lose their static type
  inside every dynamic step.

## Other open questions

- **Cast syntax**: the spelling of "cast if" (`::?T` is a placeholder),
  the type syntax after `::`, and the precedence of `::`.
- **A field that is a scalar in some rows and a list in others**: the
  decided steps handle both shapes, but a cast to `list(T)` still fails
  on a scalar. Options: a `kind(d)` function, wrapping a scalar into a
  one-element list (SQL/JSON's lax mode), or tagged unions (punted in the
  [language evolution spec](2026-11-10%20language%20evolution.md)).
- **Catalog**: how a schemaless entry is declared. `dynamic` may appear
  at any position in a catalog type: `list(dynamic)` for a file of
  records, `list(struct{id: int, payload: dynamic})` for a partly known
  shape. Inferring a schema from sample data could come later, as a tool
  that suggests the cast.
- **Playground**: how dynamic values and the `dynamic` type are shown.
- **Typed to dynamic**: whether `x::dynamic` exists for typed `x`.
- **`has_field`**: whether to offer a test for a missing field.
- **Packages**: the
  [packages notes](https://github.com/skurella/nql/blob/claude/laughing-ramanujan-luv7ni/docs/2026-11-22%20packages.md)
  would make `dynamic` a type of a `json` package rather than a kernel
  type.

## Prototype

Branch
[`semi-structured-prototype`](https://github.com/skurella/nql/tree/semi-structured-prototype),
built on the open optional-values stack (#134–#137, for `??`, `has_value`,
`!` and null-skipping steps). It implements the decisions above and the
`nq` command, which queries a JSON file the way `jq` does:
[`nq/README.md`](https://github.com/skurella/nql/blob/semi-structured-prototype/nq/README.md)
has a tour and recipes over the example files in `nq/examples/`, each
checked by a test.

### Assumptions the prototype made (for confirmation)

1. **Cast syntax.** `x::T` and `x::?T` bind like a step, as `!` does:
   `it.id::int + 1` is `(it.id::int) + 1`, and `x::struct{a: int}.a`
   reads the cast's field. Targets: `int`, `float`, `text`, `bool`,
   `timestamp`, `dynamic`, `list(T)`, `struct{name: T, ...}`, each
   optional with `?`. "Cast if" is called `cast_if` in code and plan.
2. **Conversion table.** A dynamic value converts from its natural type.
   `int` and `float` convert to each other, `float` to `int` only without
   a fraction. Text that is an ASCII number converts to `int` or `float`,
   with surrounding spaces ignored; `"true"` and `"false"` convert to
   `bool`. A number or a bool converts to text, spelled as in JSON. Text
   in ISO 8601 converts to `timestamp`, kept as text. Anything converts
   to `dynamic`. A struct target ignores extra fields, reads a missing
   field as null, and fails as a whole when one field fails. A list
   target needs an array; a single value is not wrapped. A typed struct
   casts by the same rule as an object: fields by name, extra ones
   ignored, missing ones optional. A number too large to convert does
   not convert.
3. **A step after a dynamic field read applies inside it.** `d.f.(e)` is
   built as `d.($l => $l.f.(e))`, where `$l` is each value in `d` that
   is not an array, through every array level, and the result keeps the
   arrays around them. So a dynamic path binds what a typed path binds:
   `doc.amount.(e)` walks each amount, as `customers.orders.(e)` binds
   one order, and `(doc.amount).(e)` walks the array `doc.amount` gives,
   as `(customers.orders).(e)` binds each customer's list. A bare name
   read from a dynamic element is a field read of it: `t.(e)` is
   `it.t.(e)`. A path of field reads alone reads through arrays as
   decided. Without this, `doc.amount.(e)` walked the outer array, and a
   typed and a dynamic path disagreed after the cast. A cast or `!` ends
   the path, as on a typed path: `doc.amount::dynamic.(e)` walks the
   outer array. In the playground's type spans, the parts of such a path
   before its end show the axes of the leaves, which the query does not
   write; how to show them is a question for the display.
4. **How a dynamic step is built.** The step's input gets an axis of its
   own with a fresh alignment (`DynamicElementsNode`): an array's
   elements, or a single value as its one element. The body is then
   built like any step body, names from enclosing frames are lifted over
   that axis as usual, and `DynamicCollectNode` turns the result back
   into one dynamic value. The types and
   [cardinality.md](cardinality.md) are unchanged. A filter that drops a
   single non-array value gives null.
5. **The order of the name fallback.** Catalog names win: the dynamic
   element is consulted after every frame.
6. **`entries(x)`**, a new function: the fields of a dynamic object, per
   element of `x`, as a list of `{key: text, value: dynamic?}`; null for
   anything that is not an object. It is how an object used as a map is
   read. Its type is `list(struct{key: text, value: dynamic?})?`.
7. **A keyless field takes a cast's operand's name**: `{id::int}` is
   `{id: id::int}`.
8. **`nq` declares the document's outermost shape**, as a catalog
   declares an entry: a JSON array, or a `--jsonl` file, is
   `list(dynamic)` (elements optional when one is null), so `count(it)`
   and `it.{id::int}` need no cast; anything else is one dynamic value,
   whose fields are bare names. The document is named `it` and `doc`,
   since inside a struct literal `it` names `{}`. `--arg` and
   `--argjson` bind catalog names to dynamic values, which win over a
   document field of the same name.

### Findings

- **Implementation cost of the decided design is small.** Two nodes for
  steps, one for field reads, one for casts, a second pass in `resolve`;
  no change to lifts, alignment or the cardinality rules.
- **No existing query changed.** Of 6,891 corpus and generated queries
  (`tools/querydiff.py`), the 51 that differ use the new syntax, or are
  parse errors whose message names `?` as a token.
- **A misspelled name is a silent null** under the fallback, at any
  depth inside a dynamic step, and in `nq` everywhere at the top level of
  an object document. It also catches misremembered static names: in
  `group(...).{name: key.name}` over rows without `key`, `key` was read
  from the document. The decision stands; the cost is now concrete.
- **A list in some rows and a single value in others** has no
  workaround: steps handle both, but a cast to `list(T)` fails on the
  single value, and the language has no list literal to wrap it. It
  appears in three of the four example files (`tags`, `labels`,
  `items`).
- **Casting is mostly at the boundary.** The natural style is to project
  the fields needed with casts (`it.{author: user.login::text, ...}`) and
  then use typed NQL, `group` included. `group` cannot take dynamic
  elements.
- **Filters on a cast if need a default.** A predicate must be `bool`, so
  `it[(status::?int ?? 0) >= 500]`; without parentheses, `??` binds
  looser than `>=` and the query is a type error.
- **Assumption 3 has costs on a list of dynamic values.** After the
  distribution, the step's result is one dynamic value per element, so
  `events.user.{n: name::?text}` is `dynamic? @ (A,)`, where without it
  the step walked `events` and gave `{n: text?} @ (A,)`. A null or
  non-array field value is a single value, which a step skips and a
  filter cannot drop from the outer list: `count(events.user[has_value(it)])`
  is 4 (the typed analogue gives 3), and `events.user.(name::?text ?? "-")`
  gives null, not `"-"`, for the event without a user. `(events.user).{…}`
  walks the list as before. Whether a step after a field should apply
  inside the field value (consistent with typed paths, as now) or walk
  the list the path is on (typed results on lists) is a decision for the
  owner.
- **Parentheses around a bare name are lost.** The parser drops them, so
  `(t).(e)` is `t.(e)`, distributed, while `(it.t).(e)` is not. It shows
  only when the dynamic element is itself an array.
- **`??` evaluates its fallback in every row** on the stack the
  prototype is built on, so `name::?text ?? it::text` raises where `it`
  is not text; the fallback needs `::?` too until error propagation for
  `??` lands.

