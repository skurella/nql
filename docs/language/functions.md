---
type: language
title: "Functions"
summary: "A function is called by name; aggregates and list functions take a list as it is, and a struct argument is applied to what the function chooses."
status: partial
---

# Functions

A call is a function's name and its arguments: `count(orders)`,
`group(orders, by: {status})`. Some arguments are named, as `by:` and
`into:` of `group`.

| Kind | Functions | What it takes |
| --- | --- | --- |
| [Aggregate](aggregates.md) | `count`, `single`, `sum`, `avg`, `min`, `max`, `any`, `all` | A list; gives one value from its immediate elements. |
| List function | [`group`](group.md), [`flatten`](flatten.md) | The list as it is: `group` groups its immediate elements. |
| Null check | [`has_value`](resolving-optional-values.md) | A value; it is not applied per element of a list. |

A function introduces no names for its arguments: an argument
resolves where the call is written ([names](names.md)). The exception
is a struct argument `{…}`, such as `by:` and `into:` of `group`: the
function applies it to what it chooses, as a
[struct projection](struct-projection.md) applies its struct to each element, and it
may start with a [binder](it-and-binders.md).

A scalar function, one that takes single values such as `list(int)`,
`struct(name: text)` or a future `round(x)`, follows the rules for
[scalar operators](operators.md): it applies pointwise, and for
`price: float?`, `round(price)` is `float?`. `struct` takes any number of
named arguments, each naming a field.

## Not implemented yet

- Scalar functions other than `list` and `struct`.
- [`sort`](sort.md), [`prefix`](prefix.md) and [`recurse`](recurse.md).
