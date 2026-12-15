---
type: language
title: "Structs"
summary: "A struct is an ordered sequence of named fields; a struct literal `{…}` builds one, and each field sees the fields before it."
status: implemented
---

# Structs

A struct type is an ordered sequence of uniquely named fields. A duplicate
field name, as in `{a: 1, a: 2}`, is an annotation error. A field holds a
primitive, a struct, or a list of either, nested to any depth. For example,
`{mark: 8, detail: {passed: true}}` has type
`struct{mark: int, detail: struct{passed: bool}}`. The empty struct `{}` is
also a value.

## Struct literals

A struct literal `{…}` is evaluated once per row of the
[enclosing context](enclosing-context.md) and gives one struct per row.
It is applied to nothing: it adds only its own earlier fields to the
names in scope, so `it` and every other name in it mean what they mean
around it, and it takes no binder. A [struct projection](struct-projection.md) `x.{…}`
applies the struct to each element of `x`, and a function's struct
argument, such as `by:` and `into:` of [`group`](group.md), is applied to
what the function chooses.

## Fields

In any struct:

- `name: expr` — compute a field
- Bare `field` — shorthand for `field: field`. The name resolves like any other name ([names](names.md)), so it normally includes the input's field as-is (any type), and otherwise finds the nearest enclosing name
- A field without `name:` (in any struct) takes the name its expression implies: a name implies itself, and a `.{ ... }` step, a filter `[ ... ]`, `!` or a [type's](primitives.md#types-as-values) `?` keeps the name of what it applies to. So `nested_field.{ ... }` is `nested_field: nested_field.{ ... }` (drill into a field and project sub-fields), `orders[status = "open"]` is `orders: orders[status = "open"]`, and `phone!` is `phone: phone!`. Any other expression (a field path `a.b`, a `.( ... )` step, a pipe, a call, an operator, a literal, `it`) implies no name and needs `name:`
- `*` — every field of the bound value not yet written ([struct projection](struct-projection.md#all-fields))

## A field sees the fields before it

Of its own struct's fields, a field sees only those written before
it. `{a: 1, b: a + 1}` is fine; `{b: a + 1, a: 1}` is an annotation
error: `a` is not yet declared when `b` is checked. An earlier field
is the nearest meaning of its name ([names](names.md#resolution)): in
`students.{name: 1, x: name}`, `x` is `1`.
