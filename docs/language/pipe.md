---
type: language
title: "Pipe"
summary: "`x | e` evaluates `e` once with the whole of `x` bound to `it`."
status: partial
---

# Pipe

A pipe `x | e` evaluates `e` once with the entire value of `x` bound to
`it`. Pass that value explicitly wherever the expression needs it.
Bare field names still resolve in the enclosing scope. For example,
in `customers.(orders | count(it))`, `it` is the customer's list of orders.

The pipe evaluates `e` once per row of the
[enclosing context](enclosing-context.md) it is written in, with `it`,
or `xs` in `x | xs => e`, bound to `x` as a whole: all its list
levels, not an element. A pipe binder's body ends at the next `|`. The
pipe introduces no other name and no rows, so every other name means
what it would without the pipe and an aggregate folds the same list:
`courses.{n: lectures | count(it)}` is `courses.{n: count(lectures)}`.
The pipe's result, and its type, are `e`'s.

The pipe does not skip null: `it` has the type of `x`, optional or
not ([optional values](optional-values.md#steps-on-an-optional-value)).

Prefer a direct call for one operation and a pipe for a chain:

```
count(orders)
orders | group(it, by: {status}) | sort(it, by: status)
```

In `nums | sort(it, by: desc(it))`, the first `it` is the list and the
second is the number whose sort key is being computed. Writing
`sort(nums, by: desc(it))` makes that distinction explicit.

## Not implemented yet

- `sort`, which the two examples above use ([sort](sort.md)).
