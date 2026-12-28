---
type: language
title: "Steps and paths"
summary: "`x.step` applies a step to one value and `xs->step` to each element of a list, whose results go into one list; steps and filters apply from left to right."
status: implemented
---

# Steps and paths

A **step** follows an expression: a field name, a struct projection
`{…}`, a projection `(…)` or, after `->`, a list literal `[…]`. A **path**
is an expression followed by steps and filters.

| Form | Meaning |
| --- | --- |
| `x.f`, `x.(e)`, `x.{…}` | The step applied to `x`, which is one value. |
| `xs->f`, `xs->(e)`, `xs->{…}`, `xs->[…]` | The step applied to each element of the list `xs`, the results in one list. |
| `xs[p]` | The elements of the list `xs` for which `p` is true ([filter](filter.md)). |

[Field access](field-access.md), [projection](projection.md) and
[struct projection](struct-projection.md) say what each step gives.
`.` on a list is an annotation error, and so is `->` on a value that is not a
list. A value is a list when it is one in each row of the
[enclosing context](enclosing-context.md).

## `->` puts the results into one list

`xs->step` applies the step to each
[immediate element](enclosing-context.md#immediate-elements) of `xs`. When
the step gives a list, the elements of that list are added to the result;
otherwise the value itself is. The type of the step's value decides which.
So `xs->f` has as many elements as `xs` when `f` is one value, and not when
`f` is a list: an element whose list is empty adds nothing.

Suppose customer Ann has the orders 1 and 2, and customer Bo has the
order 3.

| Query | Result |
| --- | --- |
| `customers->name` | `["Ann", "Bo"]` |
| `customers->orders->id` | `[1, 2, 3]` |
| `count(customers->orders)` | `3` |
| `customers->(count(orders))` | `[2, 1]` |
| `customers->[orders->id]` | `[[1, 2], [3]]` |

Each `->` joins one level: `[[[1], [2]], [[3]]]->(it)` is `[[1], [2], [3]]`.

`xs->[e]` is `xs->([e])`: the step gives a [list literal](lists.md#list-literals)
per element. When `e` is a list, the literal's one element is that list, which
stays whole. So `xs->[e]` keeps one list per element; only a null element,
which a step skips ([optional values](optional-values.md#steps-on-an-optional-value)),
has none.

## Steps apply from left to right

Each step, and each filter, applies to the whole path on its left:
`customers->orders[id > 1]->id` filters the list of all orders, then reads
each one's `id`. Where every `->` follows a list, grouping does not matter:
`customers->orders->id` is `customers->(orders->id)`.

A step sees the fields of the element it is applied to and every name visible
where the path is written, but not the fields of the elements of earlier
steps. Written inside a projection, a path sees the fields of the
projection's element:

| Query | Result |
| --- | --- |
| `customers->orders->{id, who: name}` | An annotation error: only a customer has a `name`. |
| `customers->(orders->{id, who: name})` | One struct per order, with its customer's name. |

`{x: 1}.{a: x + 1}.{b: x}` is an annotation error: `x` is not in scope
inside the last step. In `{x: 1}.({a: x + 1}.{b: x})`, `x` is in scope.

## Lists of lists

On a list of lists the elements are lists, so for `arr = [[1, 2], [3]]`:

| Query | Result |
| --- | --- |
| `arr->(count(it))` | `[2, 1]` |
| `arr[count(it) > 1]` | `[[1, 2]]` |
| `arr[it > 1]` | an annotation error: the predicate is a list |
| `arr->(it)` | `[1, 2, 3]` |
| `arr->(it[it > 1])` | `[2, 3]` |
| `arr->[it[it > 1]]` | `[[2], [3]]` |

When the elements are lists of structs, a field name in the step stands
for the list of that field's values, one per struct: for
`arr = [[{a: 1}, {a: 2}], [{a: 3}]]`, `arr->{a}` is `[{a: [1, 2]}, {a: [3]}]`.
`arr->a` is an annotation error, since a list has no fields.
