---
type: language
title: "Data model"
summary: "A value is a primitive, a struct or a list, and values nest: a struct field can hold a list, and a list can hold structs or lists."
status: implemented
---

# Data model

A value is a primitive, a struct or a list, and values nest: a struct
field can hold a list, and the elements of a list can be structs or
lists, to any depth. Every expression of a query has one of these
types.

## `scalar`

A single primitive value. Produced by arithmetic, comparison, cast, or aggregate expressions.

The primitive types are in [primitives](primitives.md).

## `struct`

A single record with named fields. Each field may itself be a `scalar`, `struct` or `table`. Produced by projecting a single entity or constructing a record in a query expression.

```
struct(name: text, address: struct(street: text, zip_code: text))
```

[Structs](structs.md) has the rules, and [field access](field-access.md)
the `.` path syntax.

## `table`

A list of structs sharing the same field schema. The workhorse type — most queries produce and consume tables. Fields may themselves be tables or structs (the schema is not assumed to be flat).

```
table(name: text, orders: table(number: int, created: timestamp))
```

A table is a list of structs: `table(name: text)` and
`list(struct{name: text})` are the same type, and the pages use both
spellings. A [list](lists.md) can also hold primitives or lists. What
order a list has is [planned](ordering.md).

## Reading a type

A trailing `?` marks a type whose value may be null
([optional values](optional-values.md)). The playground and the query
plan print a list type with one letter per list level;
[cardinality](../implementation/cardinality.md) explains that notation, `T @ (A,)`.

[Nesting versus joins](nesting-versus-joins.md) shows what nested
values buy over the joins of flat tables.
