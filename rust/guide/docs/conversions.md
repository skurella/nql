---
title: Conversions and common types
summary: Which types convert to which, the type of a mixed expression, literals and widening.
order: 16
section: The language
---

# Conversions and common types

Each source brings its own types: `postgres.int4`, `sqlite.integer`,
`arrow.utf8`. They work together:

```console
$ nq 'sum(sales.units) * s.products[0].price' sales.parquet s=shop.db
10341.50
```

That is an `arrow.int64` times a `sqlite.numeric`.

## Conversions

Each type has a [domain](types.md#domain-and-storage), the values it holds. From the domains alone:

- every value of `a` is in `b`: the conversion is **implicit**;
- only some are: it is **explicit**, `x::(b)`, and checked for each value;
- none are: there is no conversion.

| From → to | Conversion |
| --- | --- |
| `postgres.int4` → `int`, `postgres.int8` | implicit |
| `postgres.int8` ↔ `rust.i64` | implicit, both ways |
| `postgres.int8` → `rust.u64` | explicit: negative values fail |
| `postgres.numeric` → `rust.u64` | explicit: fractions and negatives fail |
| ``postgres.`numeric(10,2)` `` → `postgres.numeric` | implicit |
| `postgres.numeric` → ``postgres.`numeric(10,2)` `` | explicit |
| `int` → `float` | implicit, though large values round |
| `float` → `int`, a decimal | explicit |
| `text` ↔ `postgres.varchar` | implicit |
| any scalar → `text` | explicit |
| `text` → a number, a date, a uuid | explicit |
| `date`, naive and zoned timestamps | explicit: midnight, UTC |
| anything → `dynamic` | implicit |
| `dynamic` → anything | explicit |
| `int` → `postgres.uuid` | none |

A cast never changes a value, except to a float:

```console
$ nq --no-config '70000::(postgres.int2)'
error: cannot cast 70000 to postgres.int2

1 | 70000::(postgres.int2)
  | ^^^^^^^^^^^^^^^^^^^^^^
$ nq --no-config '1.25::(postgres.numeric)'
1.25
$ nq --no-config '1.5::(postgres.int4)'
error: cannot cast 1.5 to postgres.int4

1 | 1.5::(postgres.int4)
  | ^^^^^^^^^^^^^^^^^^^^
```

A package type is written in parentheses, `x::(postgres.int4)`, and a name that
is no bare word in backticks, as errors and schemas print it:

```console
$ nq --no-config '"12.5"::(postgres.`numeric(10,2)`)'
12.50
```

A type that comes with a source, such as a Postgres enum `mood`, is named the
same way, `x::(postgres.mood)`, in a query that names the source. Where two
sources have different types of one name, naming it is an error.

Over a list, cast each element, `orders.(customer_id::(postgres.int2))`, or name
the list type.

## A common type

`+`, `??`, comparisons and list literals need one type for two. NQL takes the
narrowest of the operands' types, and of the types they widen to, that holds both.
If none does, you cast.

```console
$ nq 'products[0].price * 1.5::float' shop.db
error: sqlite.`numeric(8,2)` and float have no common type; cast one of them

1 | products[0].price * 1.5::float
  | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
```

Two integers or decimals compare by value, whatever their types. Two types with
the same domain convert both ways.

## Literals

A literal is a domain of one value. It takes the type of the other side when that
type holds it, so no cast is needed:

```console
$ nq 'products[price > 10].name' shop.db
["Espresso beans 1kg", "Filter beans 1kg", "Moka pot", "Hand grinder"]
$ nq 'products[0].price * 0.9' shop.db
16.650
```

The same makes a text a date or an enum, and catches a typo:

```console
$ nq 'count(orders[placed_at >= "2025-03-01"])' shop.db
5
$ nq 'entries[kind = "folder"]' fs:project
error: "folder" is not a value of fs.kind

1 | entries[kind = "folder"]
  |                ^^^^^^^^
```

## Widening

Arithmetic and sums are done in a wider type, so that they do not overflow where
the source would:

```console
$ nq --no-config --type '1::(postgres.int2) + 1::(postgres.int2)'
int8
$ nq --no-config '32767::(postgres.int2) + 1::(postgres.int2)'
32768
```

To get back to the narrow type, cast.

The `rust.*` types in the table exist in a program that uses `nql-rust`, not in
`nq`.

## Names of your own

A configuration can give a type a name, parameters and all:
`types: {money: "postgres.numeric(10,2)"}`, then `x::money`. See
[`nq.yaml`](config.md#types).

`nq packages NAME` lists a package's types.
