---
title: Values and types
summary: Primitives, structs and lists, how to write them, and how to ask for a query's type.
order: 10
section: The language
---

# Values and types

A value is a primitive, a struct or a list.

```console
$ nq '{name: "Ann", tags: ["a", "b"], score: {points: 3, passed: true}}'
{"name": "Ann", "tags": ["a", "b"], "score": {"points": 3, "passed": true}}
```

`{…}` is a struct, an ordered set of named fields. `[…]` is a list. They nest to any depth.

## Primitives

| Type | Written as |
| --- | --- |
| `int` | `3` |
| `float` | `3.0`, `1e3`, `.5` |
| `text` | `"three"`, with double quotes only; `\"` and `\n` escape |
| `bool` | `true`, `false` |
| `timestamp` | a cast of a text: `"2026-03-05 14:30:00"::timestamp` |
| `date` | `"2026-03-05"::date` |
| `decimal` | `"1.10"::decimal` |

There is no `null` literal. Null comes from data, see [Optional values](optional.md). A comment
starts with `--` and runs to the end of the line.

```console
$ nq '{half: 7 / 2, down: -7 // 2, rest: -7 % 2}'
{"half": 3.5, "down": -4, "rest": 1}
```

`/` of two ints gives a float; a decimal stays a decimal. `//` rounds down, and `%` takes the sign of the divisor.

A literal with a point is never an integer, whatever it is next to:

```console
$ nq '{a: products[0].id * 1.0}' shop.db
{"a": 1.0}
```

```console
$ nq '{float: 0.1 + 0.2, decimal: "0.1"::decimal + "0.2"::decimal}'
{"float": 0.30000000000000004, "decimal": 0.3}
$ nq '9223372036854775807 + 1'
error: integer overflow

1 | 9223372036854775807 + 1
  | ^^^^^^^^^^^^^^^^^^^^^^^
```

A float is binary, a decimal is exact, and an integer that overflows is an error, not a
wrong number.

```console
$ nq '1 + "a"'
error: function '+' not supported for these types
the argument types are int and text

1 | 1 + "a"
  | ^^^^^^^
```

Nothing turns a number into text, or text into a number, unasked. An `int` becomes a `float`
where a float is needed. For the rest there are [casts](casts.md).

## Lists

```console
$ nq '[1, 2, 3].(it * 10)'
[10, 20, 30]
$ nq '[1, 2.5]'
[1.0, 2.5]
```

The elements of a list have one type: here both are floats. `[]` has no element type, so it
cannot be written.

A list of one element is still a list. `count([7])` is 1, and `[7]` never stands for `7`.
To take the element out, index it: `xs[0]` (see [Filters and indexing](filters.md)).

## A table is a list of structs

A file of rows, a database table and `commits` are all lists of structs.

```console
$ nq 'products[:2]' shop.db
[
  {"id": 1, "name": "Espresso beans 1kg", "category": "coffee", "price": 18.50},
  {"id": 2, "name": "Filter beans 1kg", "category": "coffee", "price": 16.00}
]
```

`--type` prints the type of a query and runs nothing.

```console
$ nq 'customers.{name, email, orders: orders.id}' shop.db --type
list({name: text, email: text?, orders: list(integer)})
```

Read it from outside in: a list of structs, each with a `name` that is text, an `email`
that may be null (`text?`), and a list of integers. A trailing `?` always means
[optional](optional.md).

## Types from a source

A source keeps its own types. `nq schema` shows them.

```console
$ nq schema shop.db
...
products
  id             integer
  name           text
  category       text
  price          numeric(8,2)
  order_items  → list(order_items)
$ nq schema sales.csv
it, sales: list(sales)

sales
  date       text
  region     text
  product    text
  units      int
  revenue    decimal
```

`integer` and `numeric` here are SQLite's types; Postgres has `int4` and `numeric(8,2)`.
They work with `+`, `=` and the rest, and keep their own limits. The `→` marks a link to
other rows.

A CSV file has no types of its own, so `nq` infers them from the whole file. `date` is text
here. Cast it to compare it as a date or to take its month.

## A type is a value

```console
$ nq '[int, list(float?)]'
["int", "list(float?)"]
```

You rarely need this. It is what stands to the right of a [cast](casts.md).
