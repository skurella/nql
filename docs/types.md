# Types

## Current type rules

Every expression in the [logical query plan](lqp.md) has an `NqlType` consisting
of an element type and a cardinality. The element is a primitive or a struct.
[Cardinality](cardinality.md) specifies list nesting, alignment, and lifting.
The type rules below use “per row” for the enclosing context of the expression.

### Primitives and structs

| Primitive | Source of a value |
| --- | --- |
| `int` | Integer literal, e.g. `3` |
| `float` | Floating-point literal, e.g. `3.0` |
| `text` | Double-quoted string literal, e.g. `"three"` |
| `bool` | `true` or `false` |
| `timestamp` | A typed catalog field. There is no timestamp literal. |

A struct type is an ordered sequence of uniquely named fields. Each field has
its own type relative to one struct and can hold a primitive, a struct, or a
list of either. A table has a struct element type. For example,
`{mark: 8, detail: {passed: true}}` has element type
`struct{mark: int, detail: struct{passed: bool}}`. The empty struct `{}` is
also a value. All current types are required.

### Operators

The table gives the built-in operators' **element** signatures. Here
`numeric` means either `int` or `float`. Unsupported operand types are
annotation errors.

| Operator | Operand types | Result type |
| --- | --- | --- |
| Unary `-` | numeric | Operand type |
| `+`, `-`, `*`, `/`, `%` | numeric, numeric | `int` for two integers, otherwise `float` |
| `<`, `<=`, `>`, `>=` | numeric, numeric | `bool` |
| `=`, `!=` | numeric, numeric (including mixed types), or two `text`, or two `bool` | `bool` |
| `not` | `bool` | `bool` |
| `and`, `or` | `bool`, `bool` | `bool` |

Integer division rounds down, so `-3 / 2` has type `int` and value `-2`.
Unary operators apply pointwise. A binary scalar operator accepts at most
one list operand per row. Thus `students.cohort + 1` is valid and
`students.cohort + students.cohort` is an annotation error.

| Construct | Typing rule |
| --- | --- |
| `x.f` | The element must be a struct declaring `f`. The result has the field's type at each enclosing position. An undeclared field is an annotation error. |
| `x.{…}` | Produces a struct per input element. Its fields take their types from the field expressions. |
| `x.(e)` | Produces the value of `e` per input element, with the type inferred for the body in that scope. |
| `xs[p]` | Requires a list per enclosing row and one `bool` predicate per element tested. The filtered list keeps the input element type. |
| `x \| e` | The body receives the whole type of `x` through `it` or the binder. The expression takes the type of `e`. |

[Scope](scope.md) defines the input visible to each body. Aggregates require
a list input beneath the enclosing row and yield one value per row.

| Aggregate | Input element | Result element |
| --- | --- | --- |
| `count` | Any | `int` |
| `sum`, `min`, `max` | numeric | Input element type |
| `avg` | numeric | `float` |
| `any`, `all` | `bool` | `bool` |

All these result types are required. On empty input, `min`, `max`, and
`avg` raise an execution error.

### Operator precedence

Tightest first. Parentheses group an expression explicitly.

1. Function calls and postfix steps (`.f`, `.{…}`, `.(…)`, `[…]`)
2. Prefix `-` and `not`
3. `*`, `/`, `%`
4. `+`, `-`
5. `=`, `!=`, `<`, `<=`, `>`, `>=`
6. `and`
7. `or`
8. `|`

Binary operators at the same precedence associate to the left, except that a
comparison takes exactly two operands. `a < b < c` is a parse error. Prefix
operators nest from the right. In particular, `not a = b` parses as
`(not a) = b`.

## Aspirational type rules for nullability

These rules describe the proposed language contract. The
[language evolution spec](2026-11-10%20language%20evolution.md) specifies
the precedence of `??`.

### Where a value can be absent

`T?` admits every value of `T` and one more value, `null`. Adjacent optional
types collapse, so making `T?` optional again gives `T?`. A declared optional
field still belongs to its struct when its value is null. Looking up an
undeclared field remains an annotation error.

Write `list(T)` here for a list with elements of type `T`. The position of
`?` matters. Suppose `transcript` has type `struct{marks: list(int?)}?`.
Then `transcript.marks` has type `list(int?)?`.

| Value of `transcript` | Value of `transcript.marks` |
| --- | --- |
| `null` | `null` |
| `{marks: []}` | `[]` |
| `{marks: [null, 8]}` | `[null, 8]` |

### Dot and scalar operators

For a receiver of type `T?`, type the dot step on a present `T`. If the step
would produce `U`, the result is `U?`. On successful evaluation, an absent
receiver contributes `null`. This applies to field access, struct projection,
and value projection. For a list of receivers, the result preserves their
positions.

Evaluation order is unspecified. An implementation may evaluate a body even
if its value is discarded because the receiver is absent or the input list is
empty. For example, `a[false].(1 / 0)` may yield `[]` or raise a
division-by-zero error.

For an ordinary scalar operator, check the signature against the present
operand types. If any operand at that position is optional, the result
at that position is optional. A null operand produces null. Thus for
`mark: int?`, `mark + 0.5` has type `float?` and `mark > 0` has type
`bool?`. The same rule applies to booleans. If `flag: bool?` is null,
both `false and flag` and `true or flag` yield null. This rule concerns
operand values. Evaluation order is unspecified for `and` and `or`.

### Resolving an optional value

| Expression | Typing and evaluation at the optional value |
| --- | --- |
| `x ?? fallback` | For `x: T?` and `fallback: T`, the result is `T`. With `fallback: T?` the result is `T?`. Use the present value of `x` when available, otherwise the fallback. The fallback may be evaluated in either case. |
| `has_value(x)` | For `x: T?`, returns a required `bool`. It is true exactly when `x` is present. |
| `x!` | For `x: T?`, returns the present `T` or raises an execution error on null. |

For the transcript above, `has_value(transcript.marks)` is false for an
absent transcript and true for each present list in the table, including
the empty one. A null mark inside a present list does not make the list absent.

For mixed numeric operands, `??` promotes the selected value to `float`
and takes its result nullability from the fallback. Thus `avg(marks) ?? 0`
has type `float` and yields `0.0` for an empty list of marks. `??` binds
below `or` and above the pipe, and associates to the left. The comparison
`mark > (avg(marks) ?? 0)` needs the parentheses to default the average.

A filter predicate must have type `bool`. For a row field `mark: int?`,
`rows[mark > 0]` is an annotation error and `rows[(mark ?? 0) > 0]` is valid.
`rows[has_value(mark)]` keeps the field type `int?` in the filtered rows.
Use the explicit assertion in `rows[has_value(mark)][mark! > 0]` to use the
original mark as an `int`.

For a supported cast from `S` to `T`, the explicit cast target controls
nullability. Both `S` and `S?` can be cast to `T?`, with null preserved.
Casting `S?` directly to required `T` is an annotation error.

### Aggregate result types

`min` and `max` return the optional form of their input element type, and
`avg` returns `float?`. All three return null when there is nothing to
aggregate. This is a static result type even for data known at execution
to be nonempty. If two rows have required integer marks `[6, 8]` and
`[]`, then `rows.(avg(marks))` has one `float?` per row and returns
`[7.0, null]`. On those inputs `rows.(sum(marks))` returns `[14, 0]`.
`count`, `sum`, `any`, and `all` retain their required result types and
return `0`, `0`, `false`, and `true`, respectively, for a present empty input.

`count` counts each element of a present collection, including null
elements. For `marks = [null, 8]`, `count(marks)` returns `2`.
The treatment of absent collections remains open, as does the treatment
of null elements by other list functions.
