# Types

## Current type rules

Every node in the [logical query plan](lqp.md) has an `NqlType`: an element
type and a [cardinality](cardinality.md). The element is a primitive or a
struct. The cardinality is the stack of axes, one per level of list
nesting: `int @ ()` is one integer and `int @ (A,)` is a list of integers. The
rules below are stated per row of the enclosing context `K`.

### Primitives and structs

| Primitive | Literal |
| --- | --- |
| `int` | `3` |
| `float` | `3.0`, `1e3`, `.5` |
| `text` | `"three"` (double quotes only) |
| `bool` | `true`, `false` |
| `timestamp` | None. |

Values also come from catalog fields, and operators yield `int`, `float` and
`bool`. There is no `null` literal. Any type can be
[optional](#optional-values).

A struct type is an ordered sequence of uniquely named fields. A duplicate
field name, as in `{a: 1, a: 2}`, is an annotation error. A field holds a
primitive, a struct, or a list of either, nested to any depth; its
cardinality is relative to the struct. For example,
`{mark: 8, detail: {passed: true}}` has type
`struct{mark: int, detail: struct{passed: bool}}`. The empty struct `{}` is
also a value.

### List literals

`[e1, e2, …]` is a list of its elements in the written order. A `[` that
starts an expression starts a list literal, and a `[` after an expression
starts a filter: `[1, 2, 3][it > 1]` is `[2, 3]`. Each element is evaluated
per row of the enclosing context `K`, and the literal gives one list per row,
with a fresh alignment: for `rows = [{mark: 7, bonus: 2}, {mark: 8, bonus: null}]`,
`rows.([mark, bonus ?? 0])` is `[[7, 2], [8, 0]]`.

The elements have the same type apart from `?`: as many list levels, the
same primitive, or structs with the same field names in the same order. The
list's element is optional wherever an element's is, so `rows.([mark, bonus])`
is `[[7, 2], [8, null]]` of type `list(list(int?))`. Elements that are lists
stay lists: `[[1, 2], [3]]` has two elements, and `flatten` concatenates them.
`[1, "a"]` is an annotation error, and so are `[1, 2.5]`, until implicit
conversions land, and `[]`, which has no element type
([type catalog and casts](2026-12-05%20type%20catalog%20and%20casts.md),
decision 9).

### Operators

The table gives the built-in operators' element signatures. Here `numeric`
means `int` or `float`. Other operand types are annotation errors: text has only `=` and `!=`, bool has
those and `not`, `and`, `or`, and timestamps and structs have no operators.

| Operator | Operand types | Result type |
| --- | --- | --- |
| Unary `-` | numeric | Operand type |
| `+`, `-`, `*`, `%` | numeric, numeric | `int` for two integers, otherwise `float` |
| `/` | numeric, numeric | `float` |
| `//` | `int`, `int` | `int` |
| `<`, `<=`, `>`, `>=` | numeric, numeric | `bool` |
| `=`, `!=` | numeric, numeric (including mixed types), or two `text`, or two `bool` | `bool` |
| `not` | `bool` | `bool` |
| `and`, `or` | `bool`, `bool` | `bool` |

`//` and `%` round down, as described under
[arithmetic](query-language.md#arithmetic). `and` and `or` evaluate
both operands, so `false and (1 / 0 = 1)` raises.

Unary operators apply pointwise. For a binary operator, at least one operand
must be at `K`; it is lifted to the other. Two operands longer than `K` are an
annotation error: `students.cohort + 1` is valid and
`students.cohort + students.cohort` is not.

### Postfix steps and the pipe

| Construct | Typing rule |
| --- | --- |
| `x.f` | The element of `x` must be a struct declaring `f`; otherwise annotation error. Field access composes cardinality: `struct{f: T @ R} @ C` gives `T @ (C ++ R)`. |
| `x.{…}` | One struct per immediate element of `x`, or one struct if `x` is not a list. The result has the cardinality of `x` up to its immediate elements. |
| `x.(e)` | The value of `e` per immediate element of `x`, or once if `x` is not a list. The result's cardinality is that of `x` up to its immediate elements, followed by the axes of `e`. |
| `xs[p]` | `xs` must be a list. `p` must be `bool`, one per immediate element or one at `K` (lifted). A predicate longer than that is an annotation error. The result keeps the element type; the axis of the immediate elements gets a fresh alignment, and the axes inside them are kept. |
| `x \| e` | The body receives the whole type of `x` through `it` or the binder. The expression takes the type of `e`. |

[Scope](scope.md) defines the input visible to each body and which
elements of a path are its immediate ones. On a nested list, `.{…}`, `.(e)`
and `[p]` act on the immediate elements, themselves lists: for
`arr = [[1, 2], [3]]`, `arr.(count(it))` is `[2, 1]`, `arr[count(it) > 1]`
is `[[1, 2]]`, `arr.(it + 1)` is `[[2, 3], [4]]` and `arr[it > 1]` is an
annotation error; `arr.(it[it > 1])` is `[[2], [3]]`.

### Aggregates

[Aggregates](query-language.md#aggregate-count-sum-avg-min-max-any-all) are
specified in the language spec. The current implementation differs from it:
`min` and `max` accept only numeric elements. The
cardinality of `group`, `flatten` and the other operators is in
[cardinality.md](cardinality.md#operator-survey).

## Optional values

The [language evolution spec](2026-11-10%20language%20evolution.md) agrees
on `.` and the pipe on optional values, on the precedence of `??`, and on error propagation.
Not implemented yet: steps on an optional value or on a list of optional
lists, field access included; aggregates, `group` and `flatten` of an optional
list; `??` on lists; and `group` over a list with
optional elements.

### Optional types

`T?` admits every value of `T` and one more value, `null`. A value is present
when it is not null. There is no `null` literal. Any type can be optional: a primitive, a struct or a
list. `T??` is `T?`. An optional field still belongs to its struct when its
value is null; looking up an undeclared field remains an annotation error.

Write `list(T)` here for a list with elements of type `T`. The position of `?`
matters. Suppose `transcript` has type `struct{marks: list(int?)}?`. Then
`transcript.marks` has type `list(int?)?`.

| Value of `transcript` | Value of `transcript.marks` |
| --- | --- |
| `null` | `null` |
| `{marks: []}` | `[]` |
| `{marks: [null, 8]}` | `[null, 8]` |

Each axis of a cardinality records whether a list along it may be null, and
`NqlType` whether its element may be null. The plan text writes an optional
element as `int?` and marks the alignment of a list that may be null:
`int @ (A?,)` is an optional list, and `int @ (A, B?)` a list of optional
lists.

### Steps on an optional value

For `x: T?`, the steps `x.f`, `x.{…}`, `x.(e)` and `x[p]` skip null. Each is
typed like the step on a present `T`, and inside a body `it` (or the binder)
has the type `T`. If the step gives `U`, the result is `U?`, and a null `x`
gives null. In a chain, `customer.address.city` is `text?` when `customer` or
`address` is optional, because `T??` is `T?`.

On a list that is not optional, `.{…}`, `.(e)` and `[p]` bind `it` to each
element as it is, null included, so `it` may be optional. A bare field name
`f` stands for `it.f` (or for the field of the enclosing element it resolves
to), so on an element of type `struct{f: int}?` it skips a null element and
has type `int?`; field access `xs.f` does the same per element, and `*`
expands to every field read this way, each optional. For `rows = [{f: 5}, null, {f: -1}]`:

| Query | Result |
| --- | --- |
| `rows.f` | `[5, null, -1]` of type `list(int?)` |
| `rows.(f ?? 0)` | `[5, 0, -1]` of type `list(int)` |
| `rows[f > 0]` | annotation error: the predicate is `bool?` |
| `rows[(f ?? 0) > 0]` | `[{f: 5}]` |
| `rows[has_value(it)]` | `[{f: 5}, {f: -1}]`, with the type of `rows` |

For `marks = [6, null, 8]`, `marks.(it ?? 0)` is `[6, 0, 8]` of type
`list(int)`. For a list `transcripts` of the transcripts above,
`transcripts.marks` is `[null, [], [null, 8]]` of type `list(list(int?)?)`.

The same body can therefore type differently on one optional value and on a
list of them. For `r: struct{f: int}?`, `r.(f ?? 0)` is an annotation error:
the body applies only to a present `r`, so `f` is `int`. Write `r.f ?? 0`.

An optional list skips null first and then applies the step to the present
list: for `ys: list(int)?`, `ys.(it + 1)` has type `list(int)?`. An optional
list is one element, not a further axis: in `list(list(T)?)`, a step on the
outer list binds `it` to each optional inner list.

The pipe does not skip null: in `x | e`, `it` has the type `T?` of `x`. Use it
to work with an optional value as a whole, null included.

### Scalar operators

This section covers the operators in the table under
[Operators](#operators); `??` and `!` resolve null instead (see below). Check an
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
one operand is at `K` is made with `?` removed, so for `xs: list(int?)` and
`ys: list(int)?`, `xs + ys` is an annotation error. Optionality is per
element: for `xs: list(int?)`, `xs + 1` has type `list(int?)`. A null operand
at `K` lifted to a list gives null in every element: for a null `mark`,
`mark + xs` is a list of nulls. A null list operand gives null: for
`ys: list(int)?`, `ys + 1` has type `list(int)?`, and `mark + ys` has type
`list(int?)?`.

### Error propagation

A body's errors propagate only from the rows it applies to: each element of
the list the step receives, after any earlier filter, and an optional value
only where it is present. This covers the whole body, not only the parts that
depend on the element. `and` and `or` propagate errors from one side only
where the other side does not decide the result, and `??` from its fallback
only where the value is null. An error propagates only if the query's result
needs the value: a struct field the query does not read, or a row a later
filter drops, raises nothing. An operator with a null operand and a failing
one fails, but a value lifted onto a null or empty list is dropped. A
step on a list that fails as a whole fails, and so does a value lifted onto
it, since its rows are unknown. The plan may compute anything
early, as long as an error from elsewhere does not propagate.

| Query | Result |
| --- | --- |
| `xs[false].(1 / 0)` | `[]` |
| `r.(1 / 0)` for a null `r` | null |
| `rows[has_value(mark)].(mark!)` | never raises |
| `rows[has_value(mark) and mark! > 0]` | never raises |
| `mark ?? 1 // 0` for a present `mark` | `mark` |
| `1 // 0 = 1 and false` | `false` |
| `{a: 1 // 0, b: 2}.b` | `2` |
| `(xs.(1 // (it - 2)))[false]` for `xs = [1, 2, 3]` | `[]` |
| `mark + 1 // 0` for a null `mark` | raises |
| `ys + 1 // 0` for a null `ys` | null |
| `has_value(ys) and ys!.(it > 0)` for a null `ys` | raises |
| `people.(address.(age!))`, for `people: list(struct{age: int?, address: struct{city: text}?})` | raises only for a person with an address and a null age |

### Resolving an optional value

| Expression | Meaning |
| --- | --- |
| `x ?? fallback` | For `x: T?` and `fallback: T`, the result is `T`; with `fallback: T?` it is `T?`. If one side is `int` and the other `float`, the result is `float` (or `float?`) and a present `int` is converted. Gives the value of `x` when present, otherwise the fallback. The fallback must have the type of `x` apart from the outermost `?` and the `int`/`float` conversion, so for `mark: int?` and `xs: list(int)`, `mark ?? xs` is an annotation error. |
| `has_value(x)` | For `x: T?`, a `bool` that is not optional: true exactly when `x` is present. |
| `x!` | For `x: T?`, the present `T`, or an execution error on null ([where it propagates](#error-propagation)). |

For `marks: list(int)`, `avg(marks) ?? 0` has type `float` and is `0.0` for an
empty list.
On an operand that is not optional, `??`, `has_value` and `!` are annotation
errors. This includes a list that is not optional but has optional elements:
for `rows.mark : list(int?)`, write `rows.(mark ?? 0)`, not `rows.mark ?? 0`.
`has_value` tests the outermost `?` of its operand and, unlike a scalar
function, does not lift over a list. For the transcript above,
`has_value(transcript.marks)` is false for a null transcript and true for a
present list, including the empty one. A null mark inside a present list does
not make the list null.

[Operator precedence](query-language.md#operator-precedence) places `??`
between arithmetic and comparison, so `mark > avg(marks) ?? 0` is
`mark > (avg(marks) ?? 0)`. `!` is a postfix operator with the precedence of a step;
`mark!=0` is `mark != 0`.

An optional value comes from a field declared optional, from a step on an
optional value, from an operator with an optional operand, from `??` with an optional fallback, from a
[cast](query-language.md#casts-and-optional-types) to `T?`, from `min`, `max` and `avg`, or from a function given an optional argument.

A filter predicate must have type `bool`. For a row field `mark: int?`,
`rows[mark > 0]` is an annotation error and `rows[(mark ?? 0) > 0]` is valid.
A filter does not change field types: `rows[has_value(mark)]` keeps
`mark: int?`, and `rows[has_value(mark)][mark! > 0]` asserts it, which never
raises (see [Error propagation](#error-propagation)).

How aggregates treat optional results and optional elements is specified in
the [language spec](query-language.md#aggregates).

A field of a `group`'s `by:` struct may be optional, and so may a part of
one. For each `by:` field, the rows where it is null form their own key. `flatten` skips a null inner list: it adds no elements.
For `xss = [[1], null, [2, 3]]` of type `list(list(int)?)`, `flatten(xss)` is
`[1, 2, 3]` of type `list(int)`.

Steps, scalar operators, casts, scalar functions, aggregates, `group` and
`flatten` carry null. A scalar
function, one that takes single values such as a future `round(x)`, follows
the rules for scalar operators: for `price: float?`, `round(price)` is
`float?`. A cast to `T?` gives null for a null value, per element over a list,
and a null list gives null: for `ys: list(timestamp)?`, `ys::date?` has type
`list(date?)?`. An aggregate, `group` and `flatten` carry the outermost `?` of
the list they take: a null list gives null. For
`transcript: struct{marks: list(int)}?`, `count(transcript.marks)` and
`transcript.(count(marks))` are both `int?`, null for a null transcript. For
`min`, `max` and `avg`, null then means a null or an empty list. What a
function does with optional elements is unchanged.
