---
type: direction
title: "Semi-structured data"
summary: "Query data without a declared schema, such as JSON: steps navigate a `dynamic` value, `->` flattens the lists it meets when the query runs, and casts give typed values."
date: "2026-11-28"
updates:
  - ../language/data-model.md
  - ../language/primitives.md
  - ../language/field-access.md
  - ../language/steps.md
  - ../language/names.md
  - ../language/casts.md
---

# Semi-structured data

How NQL should query data without a schema, such as a JSON file whose
shape is not declared.

**Decided** marks a decision the owner took; each can be revisited.
**Leaning** marks a direction the owner prefers but has not decided.
**Open** marks a question to settle.

## The problem

Every example uses one JSON file. The catalog entry `events` holds it as a
list of dynamic values, `list(dynamic)`; the entry `doc` holds the same
file as one dynamic value, `dynamic`. The name `dynamic` stands for
whichever type is chosen [below](#the-type-of-a-json-value-leaning).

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
[cardinality](../implementation/cardinality.md) and resolves every name
([scope](../implementation/scope.md)) before execution. This file gives
none of the three. Cardinality is the hard part: whether `tags` holds one
value or many differs per row.

## Navigate, then cast (Decided)

Steps apply to a dynamic value `d` directly, and `d.f` is `dynamic?`.
Operators, and aggregates that compute on the elements, do not: a query
casts first, and the cast is the one place where the data is checked
against the query.

| Query | Result |
|---|---|
| `events->(it.user.name)` | `["Ann", "Bob", null, "Cy"]` of type `list(dynamic?)` |
| `events->(it.id + 1)` | annotation error: `it.id` is `dynamic?` |
| `events->(it.id::int + 1)` | `[2, 3, 4, 5]` of type `list(int)` |

Snowflake and BigQuery work this way. Rejected: casting before every step
(TypeScript's `unknown`), which writes every field name twice; and
operators on uncast values (jq, PartiQL), where a wrong query fails only
when the data happens to hold the offending row.

## What `.f` gives

- **One null (Decided).** JSON null and a missing field are both NQL's
  null, so [optional values](../language/optional-values.md) apply
  unchanged. What is lost is the difference between the two; a test for a
  key can recover it.
- **On a number, a text or a bool, `.f` gives null (Decided)**, as for a
  missing field: `events->(it.id.value)` is `[null, null, null, null]`.
- **On a list, `.f` is an execution error (Decided)**, since `.` applies to
  one value; on a typed list it is an annotation error. So a `.` written
  for a `->` is not silent: `doc.id` is an error, and `doc->id` is
  `[1, 2, 3, 4]`. A field that holds an object in some rows and a list of
  objects in others is read with `->`, as in `events->user->name`.

## `->` flattens the lists it meets (Decided)

`xs->step` applies the step to each element: a list adds its elements to
the result, and any other value is added itself
([steps](../language/steps.md#--puts-the-results-into-one-list)). On typed
data the planner knows which it is from the step's type. The type
`dynamic` does not say, so the planner always adds a flatten, which checks
each value when the query runs and leaves a value that is not a list as
it is.

| Query | Result |
|---|---|
| `events->id` | `[1, 2, 3, 4]` |
| `events->tags` | `["new", "vip", "vip", null]` |
| `events->amount` | `[10, "12.5", null, 3, 4]` |
| `events->user->name` | `["Ann", "Bob", null, "Cy"]` |
| `events->[it.amount]` | `[10, "12.5", null, [3, 4]]` |

Each has the type `list(dynamic?)` whatever the data holds, so the types
and cardinality stay known before execution; only the number of elements
is not. This is why a field that holds one value in some rows and a list
in others needs no special handling.

Rejected: flattening by the step's type alone. `dynamic` is not a list
type, so nothing would be flattened, and casting a value to the list it
already is would change the shape of the result.

Consequences to document in the language pages:

- **A list meant as one value is flattened too**, such as a pair of
  coordinates. `->[…]` or a struct field keeps it whole, as on typed data.
- **A missing list adds a null**, since nothing says that it is a list. A
  step cast to a list type adds nothing for a null, as on typed data.

**`->` and `[p]` on a dynamic value need it to hold a list (Decided).** On
any other value they are an execution error, as they are an annotation
error on a typed value that is not a list. A null is skipped, as for an
optional list. So `doc->id` works because `doc` holds a list, while
`events->(it.tags->(it::text))` is an error at row 2, whose `tags` is one
text. `events->tags->(it::text)` reads both shapes, since its first `->`
flattens by value: `["new", "vip", "vip", null]`.

## Names (Decided)

A field of a dynamic element is read from `it`; its name alone does not
resolve to it. The plan is built without knowing the fields, so any
misspelled name would otherwise be a silent null, and a name could mean a
field or something from an enclosing scope depending on the schema.

| Query | Result |
|---|---|
| `events->id` | `[1, 2, 3, 4]` |
| `events->(it.id)` | `[1, 2, 3, 4]` |
| `events->(id)` | annotation error |
| `events->{id: it.id::int}` | `[{id: 1}, {id: 2}, {id: 3}, {id: 4}]` |
| `{cutoff: 2, late: events[it.id::int > cutoff]}` | `late` holds rows 3 and 4 |

`*` on a dynamic element is an annotation error for the same reason.

## Casts

[Casts](../language/casts.md) apply as they do to typed values. What is
specific to a dynamic value:

- **An explicit cast converts (Decided).** A JSON number counts as `int`
  when it has no fraction and as `float` otherwise, a string as `text`, a
  JSON boolean as `bool`, and the type catalog's conversion from that type
  applies. With the conversions from text that the
  [type catalog](2026-12-05-type-catalog-and-casts.md) plans,
  `"12.5"::float` is `12.5`.
- **A list converts to `list(T)`** when every element converts to `T`. A
  single value is not wrapped into a list.
- **An object converts to `struct(…)` by field name**: extra fields are
  ignored, a missing field is null, so it must be optional, and the whole
  value fails when one field fails.
- **Conversions from `dynamic` are explicit only; every type converts to
  `dynamic` implicitly (Decided).** So `events->amount ?? 0` is
  `[10, "12.5", 0, 3, 4]` of type `list(dynamic)`.

| Query | Result |
|---|---|
| `events->(it.id::int)` | `[1, 2, 3, 4]` of type `list(int)` |
| `events->(it.user.age::int)` | execution error at row 2: the age is missing |
| `events->(it.user.age::?int)` | `[34, null, null, 41]` of type `list(int?)` |
| `events->(it.amount::?float)` | `[10.0, 12.5, null, null]` of type `list(float?)` |
| `events[has_value(it.amount::?float)]->(it.id::int)` | `[1, 2]` |
| `events::list(struct(id: int))->id` | `[1, 2, 3, 4]` of type `list(int)` |

In a step, a cast to a list type decides what a value that is not a list
does:

| Query | Result |
|---|---|
| `events->(it.tags::?list(text))` | `["new", "vip"]`: row 2's text does not convert, and a null list adds nothing |
| `events->(it.tags::list(text)?)` | execution error at row 2; a missing `tags` is allowed |
| `events->[it.tags::?list(text)]` | `[["new", "vip"], null, null, []]` |

## The type of a JSON value (Leaning)

Instead of a `dynamic` type in the core that holds any value, a JSON
package declares its own type from general features:

```
json.value  = union(bool, json.number, text, list(json.value?), json.object)
json.object = map(text, json.value?)
```

JSON null is not a member: it is NQL's null, so the positions inside are
`json.value?`. `json.number` is a type of its own because JSON does not
distinguish `int` from `float`. The package also converts between
`json.value` and `text`. The decisions above hold for either type: a step
on a union applies to the member that the value holds.

- **Gained:** the type says what JSON can hold, and another format declares
  its own union; `union` and `map` are useful on their own; a map's own
  functions list its keys and tell a missing key from a null.
- **Cost:** the core needs unions, maps, and recursive types in a package.
  Only a type with a JSON form converts to `json.value`, and a column that
  mixes, say, dates and JSON needs a wider union.

**Open:**

- **When a union arises.** Recommended: only where a type names one, never
  inferred.
- **The name `union`** is also the planned function that
  [concatenates tables](../language/union.md).
- **Whether `union` and `map` come before JSON**, or `json.value` first
  lands as an opaque type with the same behaviour.

## Other open questions

- **Catalog**: how an entry without a schema is declared. `dynamic` may
  appear at any position in a catalog type: `list(dynamic)` for a file of
  records, `list(struct(id: int, payload: dynamic))` for a partly known
  shape. Inferring a schema from sample data could come later, as a tool
  that suggests the cast.
- **Playground**: how dynamic values and their type are shown.

## Prototype

The branch
[`semi-structured-prototype`](https://github.com/skurella/nql/tree/semi-structured-prototype)
has `nq`, a command that queries a JSON file the way `jq` does, with a tour
and example files in
[`nq/README.md`](https://github.com/skurella/nql/blob/semi-structured-prototype/nq/README.md).
It predates `->` and the decisions on names and flattening above, and is
to be rebuilt on `main`. What it found that still guides the work:

- **Fields that hold one value or a list are common**: they appear in three
  of its four example files.
- **Casts sit at the boundary.** The natural style is to project the needed
  fields with casts, then use typed NQL, `group` included.
- **A filter on `::?` needs a default**, since a predicate must be `bool`:
  `events[(it.amount::?float ?? 0.0) > 5.0]`.
