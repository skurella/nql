---
type: direction
title: "Type catalog and casts"
summary: "Conversions from `text`, and from `float` and `timestamp` to `text`; a list literal's common element type and a typed empty list; a list's order as a property of `list`; what the semi-structured work adds to casts."
date: "2026-12-05"
updates:
  - ../language/primitives.md
  - ../language/casts.md
  - ../language/lists.md
---

# Type catalog and casts

What is still to come for [casts](../language/casts.md) and the type
catalog, which declares the conversions between primitives. It is a
direction, not the spec: each pull request that implements a part of it
changes the language pages, and its tests check their examples.

**Decided** marks a decision the owner took; each can be revisited.
**Open** marks a question still being discussed. Each decision also says
whether it is **language** semantics, which the spec states, or a property
of the **default type catalog**, which another type catalog may declare
differently.

It is a step towards the packages direction (branch
`claude/laughing-ramanujan-luv7ni`, `docs/2026-11-22 packages.md`), where
types other than `bool` come from packages. Here there is one type catalog,
without package names.

## Conversions to and from `text`

**The conversions (Decided, default type catalog).** None is implicit. A
conversion keeps the value, up to the target's precision, or fails.

| From | To | Result |
| --- | --- | --- |
| `float` | `text` | always with a fraction or an exponent, so `1.0::text` is `"1.0"`; infinity and NaN fail |
| `timestamp` | `text` | its text |
| `text` | `int` | an ASCII integer, spaces around it ignored; it may carry a sign: `"-3"::int` is `-3` |
| `text` | `float` | an ASCII number, spaces around it ignored |
| `text` | `bool` | `"true"` or `"false"` |
| `text` | `timestamp` | ISO 8601 |

**Exact text forms (Open).** Which spellings the conversions from text
accept: whether `"inf"`, `"nan"` and `"1e3"` convert to `float` (the reverse
fails on infinity and NaN); whether `"+5"`, `"007"` and `"1_000"` convert to
`int`; whether `"True"` converts to `bool`; and whether `timestamp -> text`
writes ISO 8601, so that it converts back.

## The element type of a list literal

**Decided, language.** It is the common type by implicit conversions:
`[1, 2.5]` is `[1.0, 2.5]`, of type `list(float)`, and `[1, "a"]` stays an
annotation error. `[]` has no element type of its own and needs a cast,
`[]::list(int)`. A type from context, as in `ys ?? []`, can come later
without changing a query that works.

## A list's order

**Decided, language.** Whether a list's order must be preserved, as for a SQL
table, is described by a property of `list` of the same kind as the
order of a `desc` or `collate` key, rather than by a second collection
type such as `table` beside `ordered_table` ([ordering](../language/ordering.md)).
`list(T)` can take that property as a further argument if it belongs in
the type.

## Casts of semi-structured data

The semi-structured design (`docs/directions/2026-11-28-semi-structured.md`
on branch `semi-structured-design`, #138) adds a type `dynamic`, for values
whose shape is known only when the query runs, such as parsed JSON.

- Casts to structs, and conversions to and from `dynamic`, extend the type
  catalog and `CastNode` instead of building a second mechanism.
- The type that a dynamic value is cast to may have list levels of its own,
  below one element.

**`!` on a dynamic path (Open, recorded for #138).** A dynamic path such as
`d.items.v` reads through JSON arrays and gives one dynamic value, so
`d.items.v!` tests only that value, not each `v` inside it.

## Not in scope

- **Literals resolved by context**, agreed in the packages notes. With
  `int -> float` implicit it changes no result; it becomes necessary with a
  second type for a literal form, such as `decimal`.
- **Package names, traits, laws and coherence.** There is one type catalog.
- **The number type `count` gives.** It stays the default type catalog's
  `int`; the packages notes leave the language's own number type open.
- **An implicit cast of a dynamic argument**, such as the semi-structured
  notes' deferred `count(doc)` meaning `count(doc::list(dynamic))`. No
  conversion from `dynamic` is declared implicit.
- **New types** such as `date` or `decimal`.
- **Ints beyond the range of a float**, an edge case left for later.
