---
type: language
title: "Operator precedence"
summary: "Which operators and constructs bind tighter, and how each level groups."
status: implemented
---

# Operator precedence

| Precedence (tightest first) | Operators and constructs |
|---|---|
| 1 | Path steps, function calls, postfix brackets `[ ]`, `!`, `?`, `::` and `::?` |
| 2 | Unary `-` |
| 3 | `*`, `/`, `//`, `%` |
| 4 | `+`, `-` |
| 5 | `??` |
| 6 | `=`, `!=`, `<`, `<=`, `>`, `>=` |
| 7 | `not` |
| 8 | `and` |
| 9 | `or` |
| 10 | Pipe `\|` |

A comparison takes two operands. Write `low < x and x < high` to test both bounds.
Path steps group from the right: in `x.a.b` the step `a.b` is applied to
each element of `x`, though a later step does not see an earlier step's
names. A bracket groups the same way: `x.a[p]` filters what `a` gives for
each element of `x` ([steps](steps.md)).
Other binary operators at the same precedence, `??` included, group from the left, so
`a - b - c` means `(a - b) - c`. The pipe binds last, so
`orders | count(it) + 1` means `orders | (count(it) + 1)`.

`??` sits between arithmetic and comparison, as in Swift and Kotlin,
so `mark > avg(marks) ?? 0` is `mark > (avg(marks) ?? 0)`. `!` is a
postfix operator with the precedence of a step; `mark!=0` is
`mark != 0`. The postfix `?` of a
[type](primitives.md#types-as-values) binds the same way. The lexer takes
the longest match, so `int??` is `int ??`, a parse error.
`::` and `::?` are postfix like `!`: they take everything before them, so
`-x::int` is `-(x::int)` and `mark::float + 1` is `(mark::float) + 1`. A
`?` after the target belongs to the target, so `x::int?` is `x::(int?)`, and
`x::int??0` is `(x::int) ?? 0`. A step after the target belongs to the
cast's result: `x::y.z` is `(x::y).z` ([casts](casts.md)).
