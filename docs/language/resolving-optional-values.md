---
type: language
title: "Resolving optional values"
summary: "`x ?? fallback` supplies a value for null, `x!` asserts a value is present, and `has_value(x)` tests for one."
status: partial
---

# Resolving optional values

Two ways to resolve a `T?` to `T`, and a test:

**`??`** — provide a fallback value:

```
price ?? 0.0               -- float? → float
address.city ?? "unknown"  -- text?  → text
```

**`!`** — assert present; execution error if null:

```
price!                     -- float? → float, error if null
```

**`has_value(x)`** — test for a value; a filter on it does not change the field's type:
```
product[has_value(price)].{name, price}    -- price is still float?
```

## Types

| Expression | Meaning |
| --- | --- |
| `x ?? fallback` | For `x: T?` and `fallback: T`, the result is `T`; with `fallback: T?` it is `T?`. If one side is `int` and the other `float`, the result is `float` (or `float?`) and a present `int` is converted. Gives the value of `x` when present, otherwise the fallback. The fallback must have the type of `x` apart from the outermost `?` and the `int`/`float` conversion, so for `mark: int?` and `xs: list(int)`, `mark ?? xs` is an annotation error. |
| `has_value(x)` | For `x: T?`, a `bool` that is not optional: true exactly when `x` is present. |
| `x!` | For `x: T?`, the present `T`, or an execution error on null ([where it propagates](error-propagation.md)). |

For `marks: list(int)`, `avg(marks) ?? 0` has type `float` and is `0.0` for an
empty list.
On an operand that is not optional, `??`, `has_value` and `!` are annotation
errors. This includes a list that is not optional but has optional elements:
for `rows.mark : list(int?)`, write `rows.(mark ?? 0)`, not `rows.mark ?? 0`.
`has_value` tests the outermost `?` of its operand and, unlike a scalar
function, is not applied pointwise to a list. For the `transcript` of [optional values](optional-values.md),
`has_value(transcript.marks)` is false for a null transcript and true for a
present list, including the empty one. A null mark inside a present list does
not make the list null.

`??` and `!` have their place in the [operator precedence](precedence.md).

## Not implemented yet

- `??` on lists.
- `has_value`, `??` and `!` after a step on an optional value, as in
  `has_value(transcript.marks)`
  ([optional values](optional-values.md#not-implemented-yet)).
