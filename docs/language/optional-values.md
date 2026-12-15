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
- a [cast](casts.md), whose target type says whether the result is
  optional.

`and` and `or`, `??`, `has_value`, `!` and the pipe do not simply carry
it: [operators](operators.md#optional-operands),
[resolving optional values](resolving-optional-values.md), [pipe](pipe.md).

## Steps on an optional value

For `x: T?`, the steps `x.f`, `x.{…}`, `x.(e)` and `x[p]` skip null. Each is
typed like the step on a present `T`, and inside a body `it` (or the binder)
has the type `T`. If the step gives `U`, the result is `U?`, and a null `x`
gives null. In a chain, `customer.address.city` is `text?` when `customer` or
`address` is optional: the step on an optional value gives a value that is
optional once.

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
list is one element, not a further list level: in `list(list(T)?)`, a step on the
outer list binds `it` to each optional inner list.

The pipe does not skip null: in `x | e`, `it` has the type `T?` of `x`. Use it
to work with an optional value as a whole, null included.

## Not implemented yet

- Steps on an optional value or on a list of optional lists, field
  access included.
- Aggregates, `group` and `flatten` of an optional list.
- `??` on lists.
- `group` over a list with optional elements.
- [Casts](casts.md), and scalar functions ([functions](functions.md)).
