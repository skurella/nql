---
title: Casts
summary: x::T converts a value or fails, x::?T gives null instead.
order: 16
section: The language
---

# Casts

```console
$ nq '{a: "12"::int, b: 2.0::int, c: 12::text, d: "true"::bool}'
{"a": 12, "b": 2, "c": "12", "d": true}
$ nq '2.5::int'
error: cannot cast 2.5 to int

1 | 2.5::int
  | ^^^^^^^^
$ nq '{a: 2.5::?int, b: "x"::?int}'
{"a": null, "b": null}
```

`x::T` converts `x` to the type `T`. A cast does not change a value to make it fit, so `2.5`
is no `int`. `x::?T` gives null where `x::T` would fail. Use `round` if you want rounding.

## Dates and times

```console
$ nq '{t: "2026-03-05 14:30:00"::timestamp, d: "2026-03-05"::date}'
{"t": "2026-03-05T14:30:00Z", "d": "2026-03-05"}
$ nq 'group(sales, by: {month: month(date::timestamp)}, into: {units: sum(units)})' sales.csv
[{"month": 1, "units": 166}, {"month": 2, "units": 202}, {"month": 3, "units": 191}]
```

A CSV date is text. `month` takes a timestamp, so cast.

Dates, timestamps without a zone and timestamps with one are different types, and compare only
after a cast. A text literal takes the type of what it is next to, so it needs no cast:

```console
$ nq 'customers[joined < "2024-03-01"].{name, joined}' shop.db
[{"name": "Ada Byron", "joined": "2024-01-15"}, {"name": "Bruno Keller", "joined": "2024-02-03"}]
```

## The whole value

The target names the type of the whole value, list levels included.

```console
$ nq '["1", "2"]::list(int)'
[1, 2]
$ nq 'products.price::list(float)' shop.db
[18.5, 16.0, 9.75, 6.4, 5.9, 32.0, 79.0, 4.25]
$ nq 'products.price::float' shop.db
error: the cast's target has 0 list levels, but the value has 1

1 | products.price::float
  |                 ^^^^^
```

The last has one list level and the target none. Either write the list type, or cast each
element with `.(it::float)`.

If any element of a list fails, the whole value fails, and `::?` gives null for all of it.
To keep the good ones, cast per element:

```console
$ nq '["1", "x", "3"]::?list(int)'
null
$ nq '["1", "x", "3"].(it::?int)'
[1, null, 3]
```

## Optional values

The target also says what may be null. Casting to a type without `?` fails on a null:

```console
$ nq 'customers.email::list(text)' shop.db
error: 'text' is not optional, but found null

1 | customers.email::list(text)
  | ^^^^^^^^^^^^^^^^^^^^^^^^^^^
$ nq 'customers.email::list(text?)' shop.db
[
  "ada@example.com",
  "bruno@example.com",
  "chiara@example.com",
  null,
  "elise@example.com",
  "farid@example.com"
]
```

## Precedence

`::` binds like `!`, tighter than `-`. Write `(-1)::text`, since `-1::text` is `-(1::text)`.

## Types of a source

A type of a package is written in parentheses:

```console
$ nq '{a: 300::(postgres.int2), b: 1::(sqlite.integer)}'
{"a": 300, "b": 1}
$ nq '40000::(postgres.int2)'
error: cannot cast 40000 to postgres.int2

1 | 40000::(postgres.int2)
  | ^^^^^^^^^^^^^^^^^^^^^^
```

Which types convert to which, and what two types have in common, is in
[Conversions and common types](conversions.md).

Numbers convert without losing anything, except to a float. A numeric type with a precision,
such as `numeric(10,2)`, cannot be written in a query; give it a name under `types:` in
[`nq.yaml`](config.md).

A cast is also how a value without a type gets one, see
[Data without a schema](dynamic.md).

Not there yet: casting one struct type to another.
