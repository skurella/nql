---
type: language
title: "Struct projection"
summary: "`x.{…}` gives one struct for `x`, and `xs->{…}` one per element of a list, which selects, renames and computes fields of the current element."
status: implemented
---

# Struct projection

`.{}` is the struct projection operator. Selects, renames, computes, or drills into fields of the current element.

A struct projection `x.{…}` is a [projection](projection.md) whose
body is a struct: it means `x.({…})`, and `x.{c => …}` means
`x.(c => {…})`. So it gives one struct, and `xs->{…}` one struct per
[immediate element](enclosing-context.md#immediate-elements) of the list
`xs`.

```
T->{ field, name: expr, nested_field.{ subfield } }
```

[Structs](structs.md#fields) lists the forms a field takes, and
[names](names.md#resolution) what a name in a field resolves to.

## All fields

`*` includes every field of the bound value (in a struct projection, the
current element)
that the struct has not already written: it expands each such field
`f` as `f: it.f`, or, over a list of structs, as the list of their `f`s.
`x.{*}` is equivalent to a struct `x`, and `T->{*}` to a list of structs
`T`. `*` works in a struct literal too:
`courses->{x: {*}}` gives each course's fields to `x`, and
`results | {*}` gives a struct with one list per field of `results`.
`*` over a value that is not a struct, or with nothing bound, is an
annotation error.

## Examples

The examples query the [example data](example-data.md).

The simplest query — return all rows and all fields:

```
customer        -- bare identifier: valid, returns all fields
customer->{*}     -- explicit wildcard: equivalent
```

A bare identifier inside `.{}` is shorthand for `name: name`; when it names a field of the input it returns that field as-is — it may be a scalar, a struct, or a table. `.{}` can be applied to a field to drill in and project specific sub-fields.

```
customer->{name}                        -- scalar field: returned as-is
customer->{address.{street}}             -- stored nested struct: drill in and project
customer->{orders->{number}}             -- project the number from each nested order
```

Computed fields use `name: expr` syntax:

```
product->{name, discounted_price: price * 0.9}
```
