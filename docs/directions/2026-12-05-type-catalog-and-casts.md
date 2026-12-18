---
type: direction
title: "Type catalog and casts"
summary: "Explicit casts between primitives, `x::T` and `x::?T`, through the cast node that implicit casts use, and the conversions they need; a list literal's common element type; a list's order as a property of `list`."
date: "2026-12-05"
updates:
  - ../language/primitives.md
  - ../language/operators.md
  - ../language/resolving-optional-values.md
  - ../language/casts.md
  - ../language/lists.md
---

# Type catalog and casts

The direction for explicit casts, which a query writes, between primitives.
It records the decisions taken, the questions left open and the pull
requests still to come, so that the work can resume from this document
alone. It is a direction, not the spec: each pull request that implements a
part of it changes the language pages, and its tests check their examples.

**Decided** marks a decision the owner took; each can be revisited.
**Open** marks a question still being discussed. Each decision also says
whether it is **language** semantics, which the spec states; a property of
the **default type catalog**, which another type catalog may declare
differently; or an **implementation** choice, which the spec does not
state.

## Goal

1. A query can write an **explicit cast**, `x::T` or `x::?T`, between
   primitives, through the conversions the type catalog declares.
2. Explicit casts use `CastNode`, the LQP node of implicit casts. The
   semi-structured design (`docs/directions/2026-11-28-semi-structured.md`
   on branch `semi-structured-design`, #138) adds a type `dynamic`, for
   values whose shape is known only when the query runs, such as parsed
   JSON. Its casts of dynamic values extend this node instead of building a
   second mechanism.

This is a first step towards the packages direction (branch
`claude/laughing-ramanujan-luv7ni`, `docs/2026-11-22 packages.md`), where
types other than `bool` come from packages. Here there is one type catalog,
without package names.

## Sample data

Every example uses these values. They are the casts catalog of
`python/tests/catalogs.py`.

```
rows   : list(struct{name: text, mark: int, weight: float, bonus: int?, code: text})
rows   = [ {name: "Ann", mark: 7, weight: 0.5, bonus: 2,    code: "12"},
           {name: "Bob", mark: 8, weight: 1.5, bonus: null, code: "x"} ]

zs     : list(int?)?              zs  = [1, null]            -- an optional list of optional ints
xss    : list(list(int))          xss = [[1, 2], [3]]
ys     : list(int)?               ys  = [1, 2]               -- an optional list of ints
```

Examples that name a dynamic value, `d` or `events`, refer to the JSON data
of the semi-structured notes.

## Cast node (implementation)

`CastNode` holds `operand`, `conversion`, the type catalog's conversion
from the operand's element type to the output's, and `cast_if`, whether a
value that does not convert gives null instead of an error value. Implicit
casts always have `cast_if` false. Explicit casts add:

- `cast_if` true, for `::?`;
- the check that the cast's type has the operand's list levels and their
  `?` (decision 4), choosing the conversion for the element types;
- the level at which `::?` gives null: on a list, `::?` gives null for the
  whole list, not per element.

The cast node on branch `semi-structured-prototype` holds a `target` type
instead of a conversion, and its `target` may have list levels of its own,
below one element, for a dynamic value cast to a list. The `dynamic` work
fits its casts into this node.

## Decisions

1. **The conversions of the default type catalog (Decided, default type
   catalog).** Only `int -> float` is declared today. Rows are the source,
   columns the target; "-" means no conversion, so `x::T` and `x::?T` are
   annotation errors. A conversion keeps the value, up to the target's
   precision, or fails.

   | From \ to | `int` | `float` | `text` | `bool` | `timestamp` |
   | --- | --- | --- | --- | --- | --- |
   | `int` | itself | declared implicit | decimal digits | - | - |
   | `float` | only without a fraction; infinity and NaN fail | itself | always with a fraction or an exponent; infinity and NaN fail | - | - |
   | `text` | an ASCII integer, spaces around it ignored | an ASCII number, spaces around it ignored | itself | `"true"` or `"false"` | ISO 8601 |
   | `bool` | - | - | `"true"` or `"false"` | itself | - |
   | `timestamp` | - | - | its text | - | itself |

   `float -> int` fails on a fraction rather than rounding; rounding belongs
   to functions such as `floor` and `round`, which do not exist yet.
   `1.0::text` is `"1.0"`, and `"-3"::int` is `-3`: text may carry a sign.

2. **Cast syntax (Decided, language).**
   - `x::T` raises where a value does not convert.
   - `x::?T` gives null where a value does not convert, and for a null
     value. Its type is `T?`; `x::?T?` means the same.
   - `::` and `::?` are postfix operators with the precedence of a step
     and, like `!`, take everything before them: `mark::float + 1` is
     `(mark::float) + 1`, and `rows.bonus::float?` is
     `(rows.bonus)::float?`, an annotation error by decision 4.
   - A shorthand field takes the cast operand's name: `{mark::text}` is
     `{mark: mark::text}`, as `{bonus!}` is `{bonus: bonus!}`.

3. **Casts from an optional value (Decided, language).** A cast to a type
   that is not optional needs a value that is not optional; write `!`
   first. `x::T?` and `x::?T` accept an optional value. [Casts](../language/casts.md)
   already specifies this; `::?` and the `code::int?` row are new.

   | Query | Result |
   | --- | --- |
   | `rows.(bonus::float)` | annotation error: `bonus` is optional; write `bonus!::float` or `bonus::float?` |
   | `rows.(bonus!::float)` | raises on Bob's row |
   | `rows.(bonus::float?)` | `[2.0, null]` |
   | `rows.(bonus::?float)` | `[2.0, null]` |
   | `rows.(code::int?)` | raises on Bob's row: `?` admits null, not text that does not convert |
   | `rows.(code::?int)` | `[12, null]` |

   This answers the semi-structured notes' assumption that a cast asserts
   (`x::T` raising on null) the other way: there, every field read of a
   dynamic value is optional, so the notes' `events.(it.id::int)` becomes
   `events.(it.id!::int)`.

4. **A cast names the type of the whole value (Decided, language).** A cast
   never converts the elements of a list on its own: on a list, the target
   is a list type with the same list levels, each `?` included. Elements
   are converted through a projection, `zs.(it::float?)`. A cast states
   the shape of the data, not only a conversion for an operation. As in
   Postgres, DuckDB and Spark SQL (`::bigint[]`, `CAST(x AS ARRAY<DOUBLE>)`).

   | Query | Result |
   | --- | --- |
   | `zs::list(float?)?` | `[1.0, null]` |
   | `zs::float?` | annotation error: `zs` is a list |
   | `zs::list(float?)` | annotation error: `zs` is optional; write `zs!::list(float?)` |
   | `zs.(it::float?)` | `[1.0, null]` |
   | `rows.code::?int` | annotation error: `rows.code` is a list; `rows.(code::?int)` is `[12, null]` |
   | `rows.code::?list(int)` | null: `"x"` does not convert, so the whole list fails |
   | `xss::list(list(float))` | `[[1.0, 2.0], [3.0]]` |
   | `xss::list(float)` | annotation error: two list levels, not one |

   Rejected alternatives: the target names the element type and the cast
   is pointwise, as numpy's `astype` and NQL's unary operators (`-xss`);
   and the target names the type of each immediate element. This reverses
   [casts](../language/casts.md), where a cast to `T?` works "per element over a list",
   and the semi-structured notes' "A cast applies to each element of its
   operand": there `events::struct{id: int}` becomes
   `events::list(struct{id: int})`.

5. **A list literal's element type is the common type by implicit
   conversions (Decided, language; not in this roadmap).** `[1, 2.5]` is `[1.0, 2.5]`, of type
   `list(float)`; `[1, "a"]` stays an annotation error. `[]` has no element
   type of its own and needs a cast, `[]::list(int)`, once explicit casts
   land. A type from context,
   as in `ys ?? []`, can come later without changing a query that works.

6. **A list's order is a property of `list` (Decided, language; not in
   this roadmap).** Whether a list's order must be preserved, as for a SQL
   table, is described by a property of `list` of the same kind as the
   order of a `desc` or `collate` key, rather than by a second collection
   type such as `table` beside `ordered_table` ([ordering](../language/ordering.md)).
   `list(T)` can take that property as a further argument if it belongs in
   the type.

## Open questions

### Exact text forms (Open, decided with explicit casts)

Which spellings the conversions from text accept: whether `"inf"`, `"nan"`
and `"1e3"` convert to `float` (the reverse fails on infinity and NaN);
whether `"+5"`, `"007"` and `"1_000"` convert to `int`; whether `"True"`
converts to `bool`; and whether `timestamp -> text` writes ISO 8601, so that
it converts back.

### `!` on a dynamic path (Open, recorded for #138, not asked here)

A dynamic path such as `d.items.v` reads through JSON arrays and gives one
dynamic value, so `d.items.v!` tests only that value, not each `v` inside
it.

## Roadmap

1. **Explicit casts between primitives.** `x::T` and `x::?T`, decisions 1
   to 4, the plan text of `::?` for the owner to confirm,
   [casts](../language/casts.md), and the language tour, the Language page's
   planned features and the landing roadmap on the site.
   `querydiff compare origin/main` on the corpus and generated queries shows
   no existing query changing, and its generator gains casts on optional and
   list operands.

The semi-structured work then adds `dynamic` and its conversions to the
type catalog and `CastNode`.

## Not in scope

- **Literals resolved by context**, agreed in the packages notes. With
  `int -> float` implicit it changes no result; it becomes necessary with a
  second type for a literal form, such as `decimal`.
- **Package names, traits, laws and coherence.** There is one type catalog.
- **The number type `count` gives.** It stays the default type catalog's
  `int`; the packages notes leave the language's own number type open.
- **Casts to `struct{…}`, and conversions to and from `dynamic`.** The
  semi-structured work adds them to the same type catalog and `CastNode`.
- **An implicit cast of a dynamic argument**, such as the semi-structured
  notes' deferred `count(doc)` meaning `count(doc::list(dynamic))`. No
  conversion from `dynamic` is declared implicit.
- **New types** such as `date` or `decimal`.
- **Ints beyond the range of a float**, an edge case left for later.
