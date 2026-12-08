---
type: language
title: "Value projection"
summary: "`x.(e)` gives the value of `e` per element of `x`."
status: implemented
---

# Value projection

A value projection `x.(e)` evaluates `e` once per
[immediate element](enclosing-context.md#immediate-elements) of `x`,
or once when `x` is not a list. `e` sees the bound name, the fields
of the element, and the names visible where the value projection is
written ([names](names.md#resolution)).

The result is `e`'s value per element of `x`, like a projection
field: a value that does not depend on the element is repeated, and a
list stays nested, so `courses.(lectures)` is a list of lists. The
result has the list levels of `x` down to its immediate elements,
followed by the list levels of `e`'s value.

```
nums.(it * 2)                            -- doubles each number
courses.(count(lectures))                -- one count per course
sum(T.(price * quantity))                -- an expression per row, then an aggregate
```
