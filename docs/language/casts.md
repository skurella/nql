---
type: language
title: "Casts"
summary: "`x::T` converts a value to type `T`; an optional source needs an optional target."
status: planned
---

# Casts

`::type` is a postfix cast operator (Postgres-inspired). An optional source needs an optional target type — a mismatch that way is an annotation error, forcing explicit intent:

```
created::date               -- timestamp  → date        ✓
created::date?              -- timestamp  → date?       ✓ always date?, regardless of source
maybe_created::date?        -- timestamp? → date?       ✓
maybe_created::date         -- annotation error: source is optional, target is not
maybe_created!::date        -- timestamp? → date, execution error if null
```

Whether the output is optional is determined by the target type, not
inferred from the source.

`!` asserts that an optional value is present at runtime, producing a type that is not optional. It errors if the value is null:

```
order.{number, shipped!::date}      -- timestamp? → date, execution error if null
price!::int                         -- T? → int, assert then cast
```

`order` is the table of the [example data](example-data.md); here it
also has optional timestamps `shipped` and `maybe_created`. A cast to `T?` gives null for a null value, per element over a list,
and a null list gives null: for `ys: list(timestamp)?`, `ys::date?` has
type `list(date?)?`.

As a field of a struct:

```
order.{number, created::date}       -- timestamp  → date        ✓
order.{number, maybe_created::date?}     -- timestamp? → date?  ✓ explicit: null accepted
order.{number, maybe_created::date}      -- annotation error: source is optional, target is not
```

## Direction

The direction [type catalog and casts](../directions/2026-12-05-type-catalog-and-casts.md) decides how casts will
work, and changes this page when they land: a cast names the type of
the whole value (its decision 7, which reverses the per-element rule
above), the cast syntax and the name a cast field implies (decision 4),
and casts from an optional value (decision 5).
