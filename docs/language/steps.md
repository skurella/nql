---
type: language
title: "Steps and paths"
summary: "A step follows an expression: `.name`, `.{…}`, `.(…)` or `[p]`. Steps group from the right, and each is applied to the immediate elements of what it follows. `xs->step` applies a step to each element of a list and puts the results into one list."
status: implemented
---

# Steps and paths

A **step** is what follows an expression: a field access `.name`, a
struct projection `.{…}`, a projection `.(…)` or a bracket `[p]`. After a
list, `->` in place of the dot [puts the results into one list](#--puts-the-results-into-one-list).

| Step | Page |
| --- | --- |
| `x.f` | [Field access](field-access.md) |
| `x.(e)` | [Projection](projection.md) |
| `x.{…}` | [Struct projection](struct-projection.md) |
| `xs[p]` | [Filter](filter.md) |

## Steps group from the right

`.` associates to the right: `x.s.t` is `x.(s.t)`. A dot `x.body`
evaluates `body` once per immediate element of `x`. The element is
bound to `it` and no other name is added: the step the
body starts with is applied to `it` (`.f` is `it.f`), and the body sees
no field of the element by name. So a step sees the fields of the
element it is applied to and every name visible where the path is
written, but not the fields of the elements of earlier steps.
Written as `x.(s.t)`, the body `(s.t)` sees the names of `x`'s element,
which a [projection](projection.md) gives.

`{x: 1}.{a: x + 1}.{b: x}` is an annotation error: `x` is not in scope
inside the last step. In `{x: 1}.({a: x + 1}.{b: x})`, `x` is in scope.

## A step visits one list level

A step is applied to each
[immediate element](enclosing-context.md#immediate-elements) of what it
follows. When what it follows is a list in each row of the enclosing
context `K`, those are the elements of that list; when it is one value
per row, the step is applied to that value. On a list of lists the elements are lists: `(courses.lectures)` is
a parenthesized expression, which behaves like a name holding its
value, each course's list of lectures, so
`(courses.lectures).(count(it))` counts each course's lectures. A bare
field name `f` of the element in a step means `it.f`, so on a list of
structs it is a list: `(courses.lectures).{week}` is
`(courses.lectures).{week: it.week}` and gives each course its weeks.
After a step that gives a list per element, the next step is applied
to each element of that list: in `courses.lectures.{week}` it is applied to each lecture.

Suppose each customer has a `name` and a list of orders with an `id`.

| Query | Result |
|---|---|
| `customers.orders.{x: it}` | One list per customer. Each list contains one struct per order, with that order in `x`. |
| `(customers.orders).{x: it}`, `customers.orders \| it.{x: it}` | One struct per customer, with that customer's list of orders in `x`. |
| `customers.orders.{id, who: name}` | Error when only the customer has a `name`. |
| `customers.(orders.{id, who: name})` | Each order gets its customer's name because the orders struct projection is inside the customer projection. |
| `arr.(count(it))`, with `arr = [[1, 2], [3]]` | `[2, 1]`. The projection counts `[1, 2]` and `[3]` separately. |

On a nested list, `.{…}`, `.(e)`
and `[p]` act on the immediate elements, themselves lists: for
`arr = [[1, 2], [3]]`, `arr.(count(it))` is `[2, 1]`, `arr[count(it) > 1]`
is `[[1, 2]]`, `arr.(it + 1)` is `[[2, 3], [4]]` and `arr[it > 1]` is an
annotation error; `arr.(it[it > 1])` is `[[2], [3]]`.

## A bracket filters what is on its left

A bracket associates to the right like any other step: it filters
what is immediately on its left, which must be a list: what the step on
its left gives for each element (`courses.lectures[week > 1]` filters
each course's lectures), or a whole expression (`courses[…]`,
`(students.cohort)[…]`). After a step that gives one value per element there is
nothing to filter: `students.cohort[it > 2023]` is
`students.(cohort[it > 2023])`, an error. To filter such values, put
the list they come from and the steps after it in parentheses:
`(students.cohort)[it > 2023]` keeps the cohorts after 2023, and
`courses.(lectures.week)[it > 1]` each course's weeks after week 1.

## `->` puts the results into one list

`xs->f`, `xs->{…}` and `xs->(e)` apply the step to each immediate element of
the list `xs`. When the step gives a list, the elements of that list are
added to the result; otherwise the value itself is. The type of the step's
value decides which. `->` on a value that is not a list is an annotation error.

Suppose customer Ann has the orders 1 and 2, and customer Bo has the
order 3.

| Query | Result |
| --- | --- |
| `customers->name` | `["Ann", "Bo"]` |
| `customers->orders->id` | `[1, 2, 3]` |
| `customers.orders.id` | `[[1, 2], [3]]` |
| `customers->[orders->id]` | `[[1, 2], [3]]` |
| `customers->(count(orders))` | `[2, 1]` |

Each `->` joins one level: `[[[1], [2]], [[3]]]->(it)` is `[[1], [2], [3]]`.

`->` may also be followed by a [list literal](lists.md#list-literals):
`xs->[e]` is `xs->([e])`. When `e` is a list, the literal's one element is that
list, which stays whole. So `xs->[e]` keeps one list per element; only a null
element, which a step skips
([optional values](optional-values.md#steps-on-an-optional-value)), has none.

Unlike a dot, `->` applies to the whole path on its left, and so does a
bracket or a dot after it: `customers->orders[id > 1]->id` filters the list of
all orders, then reads each one's `id`. A step sees the same names as after a
dot: `customers->orders->{id, who: name}` is an error when only a customer has
a `name`, and `customers->(orders->{id, who: name})` gives each order its
customer's name.

On a list of lists the elements are lists, so for `arr = [[1, 2], [3]]`,
`arr->(count(it))` is `[2, 1]` and `arr->(it)` is `[1, 2, 3]`. A list has no
field of its own, so `arr->f` is an annotation error, also when `arr` holds
lists of structs.
