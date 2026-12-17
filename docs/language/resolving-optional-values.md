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

`??`, `has_value` and `!` resolve the outermost `?` of their operand, going
inward from the enclosing context `K`: the value in each row of `K` when it is
optional, otherwise, for a list that is not optional, the first optional level
inside it, its elements' or an inner list's. Exactly one level is resolved,
and struct fields are not entered. With nothing optional there, they are
annotation errors.

| Expression | Meaning |
| --- | --- |
| `x ?? fallback` | For `x: T?` and `fallback: T`, the result is `T`; with `fallback: T?` it is `T?`. If one side is `int` and the other `float`, the result is `float` (or `float?`) and a present `int` is converted. Each value resolved is kept where present and replaced by the fallback where null. The fallback is one value per row of `K`, used for each value resolved, and must have their type apart from the `?` and the `int`/`float` conversion, so for `mark: int?` and `xs: list(int)`, `mark ?? xs` is an annotation error. |
| `has_value(x)` | For `x: T?`, a `bool` that is not optional: true exactly when `x` is present. |
| `x!` | For `x: T?`, the present `T`, or an execution error on null ([where it propagates](error-propagation.md)). |

For `marks: list(int)`, `avg(marks) ?? 0` has type `float` and is `0.0` for an
empty list. For `marks = [6, null, 8]` of type `list(int?)`, the list is never
null, so its elements are resolved: `marks ?? 0` is `[6, 0, 8]` of type
`list(int)`, `has_value(marks)` is `[true, false, true]`, and `marks!` is a
`list(int)` that raises for the null mark. For `nested = [[1, 2], null, []]`
of type `list(list(int)?)`, `has_value(nested)` is `[true, false, true]`.

On an optional list they resolve the list itself, even when its elements are
optional too. For the `transcript` of [optional values](optional-values.md),
`has_value(transcript.marks)` is false for a null transcript and true for a
present list, including the empty one. A null mark inside a present list does
not make the list null.

`??` and `!` have their place in the [operator precedence](precedence.md).

## Not implemented yet

- `??` on lists, including a list fallback for a list's elements, as in
  `marks ?? xs`.
- `has_value`, `??` and `!` after a step on an optional value, as in
  `has_value(transcript.marks)`
  ([optional values](optional-values.md#not-implemented-yet)).
