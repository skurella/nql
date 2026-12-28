---
type: language
title: "Optional values"
summary: "`T?` admits null; steps, operators and functions carry null, and the type always says where null can appear."
status: partial
---

# Optional values

No type is optional by default. A trailing `?` marks a type as optional.

```
int       -- cannot be null
int?      -- may be null
struct(name: text, address: struct(street: text)?)   -- address is optional, name is not
```

`T?` admits every value of `T` and one more value, `null`. A value is present
when it is not null. There is no `null` literal. Any type can be optional: a primitive, a struct or a
list, and a type is optional at most once. An optional field still belongs to its struct when its
value is null; looking up an undeclared field remains an annotation error.

The position of `?` matters. Suppose `transcript` has type
`struct{marks: list(int?)}?`. Then `transcript.marks` has type
`list(int?)?`.

| Value of `transcript` | Value of `transcript.marks` |
| --- | --- |
| `null` | `null` |
| `{marks: []}` | `[]` |
| `{marks: [null, 8]}` | `[null, 8]` |

## Propagation

Null propagates through steps, operators and functions. A step or a scalar operator on an optional value gives an optional result; `!` and `??` resolve it:

```
price * 0.9           -- float? if price: float?, float if price: float
address.city          -- text?  if address: struct?
```

The type system tracks at every step whether a type is optional, so the output type always reflects whether null can appear.

An optional value comes from a field declared optional, from a step on an
optional value, from an operator with an optional operand, from `??` with an optional fallback, from a
[cast](casts.md) to `T?`, from `min`, `max` and `avg`, from `single` of optional elements, or from a function given an optional argument.

Each page says how its construct carries null:

- a step: [below](#steps-on-an-optional-value);
- a scalar operator or function: [operators](operators.md#optional-operands);
- an aggregate, `group` and `flatten` carry the outermost `?` of the
  list they take: [aggregates](aggregates.md#null-and-failed-elements),
  [group](group.md), [flatten](flatten.md);
- a [cast](casts.md), whose result is optional where its target type is,
  and under `::?`.

`and` and `or`, `??`, `has_value`, `!` and the pipe do not simply carry
it: [operators](operators.md#optional-operands),
[resolving optional values](resolving-optional-values.md), [pipe](pipe.md).

## Steps on an optional value

For `x: T?`, the steps `x.f`, `x.{…}`, `x.(e)` and, on a list `x`, `x->step`
and `x[p]` skip null. Each is
typed like the step on a present `T`, and inside a body `it` (or the binder)
has the type `T`. If the step gives `U`, the result is `U?`, and a null `x`
gives null. In a chain, `customer.address.city` is `text?` when `customer` or
`address` is optional: the step on an optional value gives a value that is
optional once.

A projection skips a list's missing elements the same way: on a list that
is not optional, `.{…}` and `.(e)` apply to each present element, inside
them `it` (or the binder) is present, and a missing element gives null. A
filter `[p]` sees every element as it is, null included, so in a predicate
`it` may be optional; a bare field name `f` there stands for `it.f`, which
is null for a missing element, and so is field access `xs.f` per element.
For `rows = [{f: 5}, null, {f: -1}]`:

| Query | Result |
| --- | --- |
| `rows.f` | `[5, null, -1]` of type `list(int?)` |
| `rows.(f * 2)` | `[10, null, -2]` of type `list(int?)` |
| `rows.(f ?? 0)` | annotation error: inside the projection `f` is `int` |
| `rows.f ?? 0` | `[5, 0, -1]` of type `list(int)` |
| `rows[f > 0]` | annotation error: the predicate is `bool?` |
| `rows[(f ?? 0) > 0]` | `[{f: 5}]` |
| `rows[has_value(it)]` | `[{f: 5}, {f: -1}]`, with the type of `rows` |

A body therefore types the same on one optional value and on a list of
them: for `r: struct{f: int}?`, `r.(f ?? 0)` is an annotation error too.
Resolve the value before the step or after it, as in `r.f ?? 0` or
`marks ?? 0` for `marks = [6, null, 8]`
([resolving optional values](resolving-optional-values.md)). For a list
`transcripts` of the transcripts above, `transcripts.marks` is
`[null, [], [null, 8]]` of type `list(list(int?)?)`.

After `->`, a missing element gives null when the step gives one value, as
after a dot. When the step gives a list, a missing element adds nothing to
the result, and neither does a null list: `transcripts->marks` is `[null, 8]`
of type `list(int?)`, and `transcripts->[marks]` is `[[], [null, 8]]`.

An optional list skips null first and then applies the step to the present
list: for `ys: list(int)?`, `ys.(it + 1)` has type `list(int)?`. An optional
list is one element, not a further list level: in `list(list(T)?)`, a
projection on the outer list skips the missing inner lists and binds `it`
to each present one.

The pipe does not skip null: in `x | e`, `it` has the type `T?` of `x`. Use it
to work with an optional value as a whole, null included.

## Not implemented yet

- `??` on lists.
- `group` over a list with optional elements.
