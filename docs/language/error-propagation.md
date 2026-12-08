---
type: language
title: "Error propagation"
summary: "An annotation error is found before the query runs; an execution error is raised only if the query's result needs the failed value."
status: partial
---

# Error propagation

A query that parses can fail in two ways:

- An **annotation error** is found before the query runs, whatever
  the data: a name that is not in scope, or operands of the wrong
  type.
- An **execution error** comes from a computation that fails on the
  data, such as a division by zero or `!` on null.

The rest of this page is about execution errors.

A body's errors propagate only from the rows it applies to: each element of
the list the step receives, after any earlier filter, and an optional value
only where it is present. This covers the whole body, not only the parts that
depend on the element. `and` and `or` propagate errors from one side only
where the other side does not decide the result, and `??` from its fallback
only where the value is null. An error propagates only if the query's result
needs the value: a struct field the query does not read, or a row a later
filter drops, raises nothing. An operator with a null operand and a failing
one fails, but a value lifted onto a null or empty list is dropped. A
step on a list that fails as a whole fails, and so does a value lifted onto
it, since its rows are unknown. The plan may compute anything
early, as long as an error from elsewhere does not propagate.

In the table, `mark: int?`, `ys: list(int)?`, `r: struct{f: int}?`,
`xs` is a list of ints, and `rows` is a list of structs with a field
`mark: int?`.

| Query | Result |
| --- | --- |
| `xs[false].(1 / 0)` | `[]` |
| `r.(1 / 0)` for a null `r` | null |
| `rows[has_value(mark)].(mark!)` | never raises |
| `rows[has_value(mark) and mark! > 0]` | never raises |
| `mark ?? 1 // 0` for a present `mark` | `mark` |
| `1 // 0 = 1 and false` | `false` |
| `{a: 1 // 0, b: 2}.b` | `2` |
| `(xs.(1 // (it - 2)))[false]` for `xs = [1, 2, 3]` | `[]` |
| `mark + 1 // 0` for a null `mark` | raises |
| `ys + 1 // 0` for a null `ys` | null |
| `has_value(ys) and ys!.(it > 0)` for a null `ys` | raises |
| `people.(address.(age!))`, for `people: list(struct{age: int?, address: struct{city: text}?})` | raises only for a person with an address and a null age |

When several errors reach the result, which one is raised is the
implementation's choice.

## Not implemented yet

- The rows of the table with a step on an optional value (`r.(1 / 0)`,
  `people.(address.(age!))`): [optional values](optional-values.md#not-implemented-yet).
