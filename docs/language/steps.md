---
type: language
title: "Steps and paths"
summary: "A step follows an expression: `.name`, `.{…}`, `.(…)` or `[p]`. Steps group from the right, and each is applied to the immediate elements of what it follows."
status: implemented
---

# Steps and paths

A **step** is what follows an expression: a field access `.name`, a
struct projection `.{…}`, a value projection `.(…)` or a bracket `[p]`.

| Step | Page |
| --- | --- |
| `x.f` | [Field access](field-access.md) |
| `x.{…}` | [Projection](projection.md) |
| `x.(e)` | [Value projection](value-projection.md) |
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
which a [value projection](value-projection.md) gives.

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
| `customers.(orders.{id, who: name})` | Each order gets its customer's name because the orders struct projection is inside the customer value projection. |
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
