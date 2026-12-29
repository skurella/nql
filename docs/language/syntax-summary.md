---
type: language
title: "Syntax summary"
summary: "One row per construct, with its form and the page that specifies it."
status: partial
---

# Syntax summary

| Construct | Form | Notes |
|-----------|------|-------|
| [Scan](names.md) | `Table` | bare name |
| [Struct projection](struct-projection.md) | `x.{ fields }`, `T->{ fields }` | `.{*}` for all |
| [Computed field](structs.md#fields) | `name: expr` inside `.{}` | |
| [Path](steps.md) | `x.step`, `T->step` | `.` applies a step to one value; `->` to each element of a list, joining the results into one list |
| [Field access](field-access.md) | `a.b.c`, `T->f` | navigate nested structs; read a field of each element |
| [Projection](projection.md) | `x.(expr)`, `T->(expr)` | the value of `expr` for `x`, or per element |
| [List per element](steps.md#--puts-the-results-into-one-list) | `T->[expr]` | the value of `expr` per element, a list kept whole |
| [Filter](filter.md) | `T[condition]` | filters the whole path on its left; chainable |
| [List literal](lists.md#list-literals) | `[e1, e2, …]` | in the written order; a `[` after an expression is a filter, and after `->` a step |
| [Pipe](pipe.md) | `x \| expr` | `it` is the whole of `x` |
| [Binder](it-and-binders.md) | `T->{t => fields}`, `T->(t => expr)`, `T->[t => expr]`, `T[t => cond]`, `x \| xs => expr`, `group(T, by: {t => …}, into: {g => …})`; a struct literal takes none | names the element (the pipe's left side, or what a function applies its argument to) instead of `it`; a nested step reaches it as `t` |
| [Type](primitives.md#types-as-values) | `int`, `expr?` | a type name's value is the type; `?` gives the optional type |
| [Cast](casts.md) | `expr::T`, `expr::?T` | converts the whole value to `T`; `::?` gives null for a failure; a null where `T` has no `?` fails the value |
| [Null assert](resolving-optional-values.md) | `expr!` | `T?` → `T`; execution error if null |
| [Null coalesce](resolving-optional-values.md) | `expr ?? default` | `T?` → `T` (`T?` if the default is optional); substitute default if null |
| [Null check](resolving-optional-values.md) | `has_value(expr)` | `T?` → `bool`; true if present |
| [Aggregate](aggregates.md) | `count(T)`, `sum(T->f)`, `single(T)` etc. | one value from the immediate elements of the input list |
| [Group](group.md) | `group(T, by: {key}, into: {…})` | output has key fields + `into:`'s fields (default `value: table(...)`)|
| [Flatten](flatten.md) | `flatten(T->[field])` | concatenates every list level beneath the context |
| Comment | `-- text` | runs to the end of the line; `1--1` is `1` followed by a comment, so write `1 - -1` |

[Operators](operators.md) and their [precedence](precedence.md) have
their own pages.

## Not implemented yet

| Construct | Form | Notes |
|-----------|------|-------|
| [Field path](optional-values.md#steps-on-an-optional-value) on an optional value | `a.b.c` | skips a null value |
| [Order](sort.md) | `sort(T, by: desc(f))` | produces `ordered_table` |
| [Slice](slices.md) | `T[:n]`, `T[n]`, `T[n:m]` | `[n]` → `struct`; non-deterministic on `table` |
| [Prefix](prefix.md) | `prefix(x, of: v, into: {…})` | adds fields computed from the prefix to each row |
| [Union](union.md) | `T union S`, `T union all S` | same schema required; produces `table` |
| [Recurse](recurse.md) | `recurse(start, step)` | always `ordered_table`; row structure follows step output type |
