---
type: language
title: "Projection"
summary: "`x.(e)` gives the value of `e` for `x`, and `xs->(e)` that for each element of a list; `{…}` in place of `(e)` projects to a struct."
status: implemented
---

# Projection

A projection `x.(e)` evaluates `e` once, for the value `x`, and
`xs->(e)` once per
[immediate element](enclosing-context.md#immediate-elements) of the list
`xs`; a missing value or element gives null,
or adds nothing when `e` is a list after `->`, without evaluating `e` ([optional values](optional-values.md#steps-on-an-optional-value)).
`e` sees the bound name, the fields of the element, and the names visible
where the projection is written ([names](names.md#resolution)).

`x.(e)` is `e`'s value, and `xs->(e)` one list of `e`'s values: the values
themselves, or their elements when `e` is a list
([steps](steps.md#--puts-the-results-into-one-list)). A value that does not depend on the
element is repeated.

A [struct projection](struct-projection.md) `x.{…}` is a projection
to a struct, `x.({…})`.

```
nums->(it * 2)                            -- doubles each number
courses->(count(lectures))                -- one count per course
courses->(lectures[week > 1])             -- every lecture after week 1, in one list
sum(T->(price * quantity))                -- an expression per row, then an aggregate
```
