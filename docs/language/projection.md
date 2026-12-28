---
type: language
title: "Projection"
summary: "`x.(e)` gives the value of `e` per element of `x`; `x.{…}` is the projection of a struct."
status: implemented
---

# Projection

A projection `x.(e)` evaluates `e` once per
[immediate element](enclosing-context.md#immediate-elements) of `x`,
or once when `x` is not a list; a missing value or element gives null
without evaluating `e` ([optional values](optional-values.md#steps-on-an-optional-value)).
`e` sees the bound name, the fields of the element, and the names visible
where the projection is written ([names](names.md#resolution)).

The result is `e`'s value per element of `x`: a value that does not
depend on the element is repeated, and a
list stays nested, so `courses.(lectures)` is a list of lists. The
result has the list levels of `x` down to its immediate elements,
followed by the list levels of `e`'s value.

A [struct projection](struct-projection.md) `x.{…}` is a projection
to a struct, `x.({…})`.

```
nums->(it * 2)                            -- doubles each number
courses->(count(lectures))                -- one count per course
courses->(lectures[week > 1])             -- every lecture after week 1, in one list
sum(T->(price * quantity))                -- an expression per row, then an aggregate
```
