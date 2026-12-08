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

## Primitives

A `scalar` is a single primitive value. Produced by arithmetic, comparison or aggregate expressions.

The primitive types are in [primitives](primitives.md).

## Structs

A `struct` is a single record with named fields. Produced by projecting a single element or constructing a record in a query expression.

```
struct(name: text, address: struct(street: text, zip_code: text))
```

[Structs](structs.md) says what a field can hold and has the rules,
and [field access](field-access.md) the `.` path syntax.

## Lists and tables

A `table` is an unordered multiset of structs sharing the same field schema. The workhorse type — most queries produce and consume tables. Fields may themselves be tables or structs (the schema is not assumed to be flat).

```
table(name: text, orders: table(number: int, created: timestamp))
```

A table is a list of structs: `table(name: text)` and
`list(struct{name: text})` are the same type. The pages use both
spellings, and write a struct type as `struct(name: text)` or
`struct{name: text}`. A [list](lists.md) can also hold primitives or
lists. Nothing gives a table's rows a defined order yet
([ordering](ordering.md)); a [list literal](lists.md#list-literals)
gives its elements in the written order.

## Reading a type

A trailing `?` marks a type whose value may be null
([optional values](optional-values.md)). The playground and the query
plan print a list type with one letter per list level;
[the implementation's notation](../implementation/cardinality.md#axes-and-notation)
explains it.

The pages' examples query the tables described in
[example data](example-data.md).

[Nesting versus joins](nesting-versus-joins.md) shows what nested
values buy over the joins of flat tables.
