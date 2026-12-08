---
type: language
title: "Aggregates"
summary: "`count`, `single`, `sum`, `avg`, `min`, `max`, `any` and `all` give one value from the immediate elements of a list."
status: partial
---

# Aggregates

An aggregate gives one value from the
[immediate elements](enclosing-context.md#immediate-elements) of its
input list, once per row of the
[enclosing context](enclosing-context.md) `K`. That value may itself be a list:
`single` of a list of lists gives a list. Suppose two courses have
two lectures and one lecture respectively:

| Query | Result |
|---|---|
| `count(courses.lectures)` | `2` (one list of lectures per course) |
| `count(flatten(courses.lectures))` | `3` (one element per lecture) |
| `courses.(count(lectures))` | `[2, 1]` (one count per course) |

The argument must be a list in each row of `K`. Both `count(5)` and
`sum(sum(items.price))` are errors: in the latter, the inner sum of one
order's prices is a single value. Only `count` and
[`single`](#single) accept elements that are lists. To total across several lists, [flatten](flatten.md) them
first; inside an order, `items.price` is already a list of numbers.

```
sum(flatten(customers.orders.items.price))      -- grand total over every item
customers.{ t: sum(flatten(orders.items.price)) } -- one total per customer
customers.orders.{ t: sum(items.price) }        -- one total per order
customers[sum(flatten(orders.items.price)) > 100]
courses.{ n: count(students) }                  -- the same total student count for every course
```

An aggregate introduces no names: its argument resolves like any
expression where the aggregate is written ([names](names.md)). So
`count(lectures)` is valid inside `courses.{…}`, which gives each
course's `lectures`, and an annotation error at the top level. To
aggregate an expression over the rows of `T`, write it inside a
projection (`sum(T.(price * quantity))`) or name it in a struct projection
first (`sum(T.{v: price * quantity}.v)`).

Because the rule is relative to `K`, an aggregate over a path that
starts at the row (`count(lectures)` inside `courses.{...}`) means the
same thing whatever outer prefix the query adds. In the same way,
inside `courses.{...}`, `count(courses.lectures)` counts all courses in
every row, and `students[cohort = max(students.cohort)!]` keeps the
students of the latest cohort.

The order in which elements reach an aggregate does not matter.

## `single`

`single(x)` is the one element of `x`, whatever it is: a struct, a list,
or null. Any other number of elements, zero included, is an execution
error ([where it propagates](error-propagation.md)). Unlike taking the
first element, it fails when a match is not unique.

```
courses.{title, staff_title: single(staff[name = staff_name]).title}
single(degrees[name = "MEng Electronic Engineering"].years.year)  -- [1, 2]
```

## Result types

| Aggregate | Elements | Result | On an empty list |
| --- | --- | --- | --- |
| `count` | anything, lists and null included | `int` | `0` |
| `single` | anything, lists and null included | the element | an execution error |
| `sum` | numeric `T` | `T` | zero of the element type |
| `avg` | numeric | `float?` | null |
| `min`, `max` | `T` | `T?` | null |
| `any` | `bool` | `bool` | `false` |
| `all` | `bool` | `bool` | `true` |

`count`, `sum`, `any` and `all` have a natural value for an empty
input, so their result is not optional; `min`, `max` and `avg` have
none.
This is the static result type even for data that is never empty: if
two rows have marks `[6, 8]` and `[]`, `rows.(avg(marks))` is
`[7.0, null]` and `rows.(sum(marks))` is `[14, 0]`. So `avg`, `min` and
`max` results almost always require
[null handling](resolving-optional-values.md) before use where an
optional value is not allowed:

```
customer.{
    avg_order_value: avg(orders.total) ?? 0.0,    -- float, 0 for new customers
    last_order:      max(orders.created)           -- timestamp?, caller decides
}
```

## Null and failed elements

- `count` counts every element of a present list, including null
  elements: for `marks = [null, 8]`, `count(marks)` is `2`. `single`
  gives its one element as it is, so its result is optional exactly
  when the element is: `single(marks[not has_value(it)])` is null. The
  other aggregates do not accept optional elements: `sum(marks)` is an
  annotation error, and `sum(marks.(it ?? 0))` is `8`.
- An aggregate carries the outermost `?` of the list it takes: a null
  list gives null. For `zs: list(int)?`, `count(zs)` is `int?`, and for
  `transcript: struct{marks: list(int)}?`, `count(transcript.marks)` and
  `transcript.(count(marks))` are both `int?`, null for a null
  transcript. For `min`, `max` and `avg`, null then means a null or an
  empty list. What an aggregate does with optional elements is
  unchanged.
- An element whose computation failed
  ([error propagation](error-propagation.md)) makes `sum`, `min`, `max`
  and `avg` fail. `count` does not read its elements, so it counts a
  failed one like any other. `single` gives its one element as it is,
  a failed one included. `any` and `all` join their elements with
  `or` and `and`: for `xs = [1, 2, 3]`, `any(xs.(1 // (it - 2) > -5))` is
  `true`, since a true element decides, and
  `any(xs.(1 // (it - 2) > 5))` fails.

## More examples

The examples query the [example data](example-data.md).

**Aggregate on a filtered list:**

```
order[number = 123].{
    cheap_item_count: count(items[price < 10])
}
```

**Aggregate across several levels of nesting** — flatten a customer's item lists to compute one total for that customer:

```
customer.{
    name,
    items_total: sum(flatten(orders.items).(price * quantity))   -- per customer
}
customer.orders.{
    number,
    items_total: sum(items.(price * quantity))         -- per order
}
```

## Not implemented yet

- `min` and `max` of `text` and `timestamp` elements: they accept only
  numeric elements, so `max(orders.created)` above is an annotation
  error.
- An aggregate of an optional list, and `count(transcript.marks)` and
  `transcript.(count(marks))`, which need a step on an optional value
  ([optional values](optional-values.md#not-implemented-yet)).
- `sum` of an empty list of floats gives the int `0`, not `0.0`.
