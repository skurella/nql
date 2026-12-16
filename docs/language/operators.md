---
type: language
title: "Operators"
summary: "The built-in operators and their types; an operator applies pointwise and takes at most one operand that is a list in each row."
status: implemented
---

# Operators

The table gives the built-in operators' element signatures. Here `numeric`
means `int` or `float`. Other operand types are annotation errors: text and
timestamps have only the comparisons, bool has those and `not`, `and`, `or`,
a [type](primitives.md#types-as-values) has only the postfix `?`, and
structs have only the comparisons.

| Operator | Operand types | Result type |
| --- | --- | --- |
| Unary `-` | numeric | Operand type |
| `+`, `-`, `*`, `%` | numeric, numeric | `int` for two integers, otherwise `float` |
| `/` | numeric, numeric | `float` |
| `//` | `int`, `int` | `int` |
| `<`, `<=`, `>`, `>=` | two values of one ordered primitive, after an implicit cast (`1 < 1.5`), or two structs of one type | `bool` |
| `=`, `!=` | two values of one primitive with equality, after an implicit cast (`1 = 1.0`), or two structs of one type | `bool` |
| `not` | `bool` | `bool` |
| `and`, `or` | `bool`, `bool` | `bool` |
| Postfix `?` | `type` | `type` |

Each operator and aggregate is declared by signatures, each for one type per
operand. A call uses the signature needing the fewest implicit conversions,
at most one per operand; several needing the fewest are an annotation error.
The default type catalog declares one implicit conversion, `int` to `float`:
`1 + 1.5` converts `1` and is `2.5`, and `avg` of ints converts each int.

## Comparisons

Equality and order are separate. The type catalog says, for each of its
primitives, whether its values have equality and whether they are
ordered, and how they compare; a primitive that is ordered also has
equality, and the two agree. `bool` is the language's: ordered, `false`
before `true`. A `type` has neither. `=` and `!=` take two values of one
primitive with equality, and `<`, `<=`, `>` and `>=` two values of one
ordered primitive, after an implicit cast: `1 < 1.5` compares two floats.
Values of different primitives do not compare: `1 = "a"` is an annotation
error.

The default type catalog orders each of its primitives (see
[Primitives](primitives.md#equality-and-order)): `"Z" < "a"` and
`false < true` are `true`.

Two structs compare when they are the same type, apart from `?`: the same
field names, in the same order, with the same types. A struct has equality
when every field has, and an order when every field has; a field that is a
list has neither. There is no implicit cast inside a struct:
`{a: 1} = {a: 1.0}` is an annotation error, and so is
`{a: 1, b: 2} = {b: 2, a: 1}`. Structs compare field by field:

- `<`, `<=`, `>` and `>=` go through the fields in order: the first field
  whose two sides are not equal decides, and when all are equal the
  structs are. A field that is null, or an error value, on either side,
  reached before the result is decided, makes the result null or that
  error: with `mark: int?` null, `{a: 1, b: mark} < {a: 2, b: 0}` is
  `true`, and `{a: mark, b: 1} < {a: 2, b: 0}` is null.
- `=` and `!=` combine the fields as `and` does: a field that differs
  decides, wherever it is, so `{a: mark, b: 1} = {a: 6, b: 2}` is `false`,
  as `mark = 6 and 1 = 2` is. Otherwise a field that is an error value
  gives that error, and else a field that is null gives null.

The result is optional where a field of either struct, at any level, is:
`people.{age} = {age: 36}`, with `age: int?`, has type `bool?`.

## Arithmetic

`/` always gives a `float`: `7 / 2` is `3.5`. `//` divides two `int`s and rounds down, toward negative infinity: `7 // 2` is `3` and `-7 // 2` is `-4`; a `float` operand is an annotation error. `%` is floored the same way, so the result takes the divisor's sign and `a = (a // b) * b + a % b`. Dividing by zero, with `/`, `//` or `%`, is an execution error ([where it propagates](error-propagation.md)).

## At most one list operand

An operator applies **pointwise**: to each element of an operand that
is a list, through every list level, and the result has the same list
levels. For a binary operator, at least one operand must be one value
per row of the [enclosing context](enclosing-context.md) `K`; it is
**lifted** to the other: the same value is used with each of the other
operand's elements. Two operands that are both lists in each row are an
annotation error: `students.cohort + 1` is valid and
`students.cohort + students.cohort` is not. Write the operator inside a
projection instead: `items.(count * price)`, not
`items.count * items.price`, and `students.(cohort + cohort)`.

The error cases are deliberate. NQL's table model is nesting-shaped, not
Cartesian-shaped. Combining unrelated tables requires an explicit
operation that introduces nesting, join-like
filtering, flattening, or aggregation. A plain `+` does not invent a
Cartesian product.

The direction [language evolution](../directions/2026-11-10-language-evolution.md#pointwise-operations-between-two-lists-agreed)
plans to allow two lists where the type checker can establish which
elements pair.

[Lifts](../implementation/lifts.md#exact-inputs) has the plan's side
of this rule.

## Optional operands

This section covers the operators in the table above; `??` and `!`
[resolve null](resolving-optional-values.md) instead. Check an
operator's signature against its operand types with `?` removed. The result
is optional where an operand is: an optional element gives an optional
element, and an optional list an optional list. A null operand gives null. This holds for unary and binary operators, including `=`, `!=` and `not`,
except `and` and `or` (below). For `mark: int?`, `mark + 0.5` has type
`float?` and `mark > 0` has type `bool?`. If `flag: bool?` is null, `not flag`
and `flag = flag` are null too, so equality cannot test for null; use `has_value`.

`and` and `or` are the exception: they follow SQL's three-valued logic, so a
side that decides the result gives it whatever the other side is. With
`flag` null:

| Expression | Value |
| --- | --- |
| `false and flag`, `flag and false` | `false` |
| `true or flag`, `flag or true` | `true` |
| `true and flag`, `false or flag` | null |

The result is still `bool?` when an operand is.

Operands are lifted as when they are not optional: the check that at least
one operand is one value per row of `K` is made with `?` removed, so for `xs: list(int?)` and
`ys: list(int)?`, `xs + ys` is an annotation error. Optionality is per
element: for `xs: list(int?)`, `xs + 1` has type `list(int?)`. A null operand
that is one value per row, lifted to a list, gives null in every element: for a null `mark`,
`mark + xs` is a list of nulls. A null list operand gives null: for
`ys: list(int)?`, `ys + 1` has type `list(int)?`, and `mark + ys` has type
`list(int?)?`.
