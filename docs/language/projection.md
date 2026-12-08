---
type: language
title: "Projection"
summary: "`x.{…}` gives one struct per element of `x`: it selects, renames and computes fields of the current element."
status: implemented
---

# Projection

`.{}` is the projection operator. Selects, renames, computes, or drills into fields of the *current* entity.

It gives one struct per
[immediate element](enclosing-context.md#immediate-elements) of `x`, or
one struct if `x` is not a list. The result has the list levels of `x`
down to its immediate elements.

```
T.{ field, name: expr, nested_field.{ subfield } }
```

[Structs](structs.md#fields) lists the forms a field takes. A field
sees, nearest first, the fields written before it, the bound name, the
fields of the current element, and what a name means where the
projection is written ([names](names.md#resolution)).

## All fields

`*` includes every field of the bound value, the current element,
that the struct has not already written: it expands each such field
`f` as `f: it.f`. `T.{*}` is equivalent to `T` if `T` is a struct or a
list of structs. `*` works in a struct literal too:
`courses.{x: {*}}` gives each course's fields to `x`, and
`results | {*}` gives a struct with one list per field of `results`.
`*` over a value that is not a struct, or with nothing bound, is an
annotation error.

## Examples

The simplest query — return all rows and all fields:

```
customer        -- bare identifier: valid, returns all fields
customer.{*}     -- explicit wildcard: equivalent
```

A bare identifier inside `.{}` is shorthand for `name: name`; when it names a field of the input it returns that field as-is — it may be a scalar, a struct, or a table. `.{}` can be applied to a field to drill in and project specific sub-fields.

```
customer.{name}                        -- scalar field: returned as-is
customer.{address.{street}}             -- stored nested struct: drill in and project
customer.{orders.{number}}              -- project the number from each nested order
```

Computed fields use `name: expr` syntax:

```
product.{name, discounted_price: price * 0.9}
```
