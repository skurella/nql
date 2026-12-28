---
type: language
title: "Casts"
summary: "`x::T` converts a value to type `T`, as a whole; `x::?T` gives null where the value does not convert."
status: partial
---

# Casts

`x::T` converts the value of `x` to the type `T`. `x::?T` does the same, but
a value that cannot be converted gives null instead of an error. The
examples use the casts catalog:

```
rows: list(struct(name: text, mark: int, weight: float, bonus: int?, code: text))
rows = [{name: "Ann", mark: 7, weight: 0.5, bonus: 2,    code: "12"},
        {name: "Bob", mark: 8, weight: 1.5, bonus: null, code: "x"}]
big: int            = 9007199254740993
zs:  list(int?)?    = [1, null]
zn:  list(int?)?    = null
ys:  list(int)?     = [1, 2]
xss: list(list(int)) = [[1, 2], [3]]
```

## Syntax

`::` and `::?` are postfix, like `!`: they take everything before them
([precedence](precedence.md)). The target is a name, a call such as
`list(int)` or a parenthesised expression, optionally followed by a `?`.

```
rows->(mark::float + 1)          -- [8.0, 9.0], as (mark::float) + 1
rows->(mark::float::int::text)   -- ["7", "8"]
rows->(mark::float?)             -- [7.0, 8.0], the target is float?
rows->{mark::text}               -- [{mark: "7"}, {mark: "8"}]; the field takes the operand's name
rows[mark::float > 7.5]->name    -- ["Bob"]
```

## The target

The target is an ordinary expression that reads no data and does not
depend on the row. It is evaluated while the plan is built, and gives one
value of type `type` per row of the enclosing context `K`.

```
{t: float, v: 1::t}                 -- {t: float, v: 1.0}
1::single([float])                  -- 1.0
rows->(1::single([float]))           -- [1.0, 1.0]
rows->(mark::mark)                   -- annotation error: the cast's target is not a type
{int: 1}.(2.0::int)                 -- annotation error: the cast's target is not a type
[int, float]->(1::it)                -- annotation error: the cast's target depends on its row
rows->(mark::single(rows->(float)))   -- annotation error: the cast's target reads data
1::list(int? ?)                     -- annotation error: type 'int?' is already optional
```

A name shadows a type, as any name does: in `{int: 1}.(2.0::int)`, `int` is
the field.

## The whole value

The target names the type of the whole value, with the same list levels as
the value has per row of `K`. It is not applied to each element.

```
rows->mark::list(float)          -- [7.0, 8.0]
rows->(mark::float)              -- [7.0, 8.0], one value per row
xss::list(list(float))          -- [[1.0, 2.0], [3.0]]
xss::list(float)                -- annotation error: no conversion from list(list(int)) to list(float)
rows->code::?int                 -- annotation error: no conversion from list(text) to int
rows::list(int)                 -- annotation error: no conversion from list(struct(name: text, mark: int, weight: float, bonus: int?, code: text)) to list(int)
```

## Optional values

The target names the optional levels too: each list and the element is
optional where the target says. A level that may be null in the value and
has no `?` in the target is not an error to write; a null there fails the
value, as a failed conversion does. Under `::` the value is an error; under
`::?` it is null.

```
rows->(bonus::float?)       -- [2.0, null]
rows->(bonus::float)        -- execution error: 'float' is not optional, but found null (Bob's bonus)
rows->(bonus::?float)       -- [2.0, null]
zs::list(float?)?          -- [1.0, null]
zs::list(float?)           -- [1.0, null], of type list(float?)
zs::list(float)?           -- execution error: 'float' is not optional, but found null
zs::?list(float)           -- null: the second element is null, so the whole list fails
zn::list(float?)           -- execution error: 'list(float?)' is not optional, but found null
zn::?list(float?)          -- null
zn::list(float?)?          -- null
```

A cast may also add a `?` where the value has none, at the value or below
it: `rows->mark::list(int)?` is `[7, 8]` of type `list(int)?`, and
`ys::list(float?)` is `[1.0, 2.0]` of type `list(float?)`. `x::?T` makes the
target's outermost level optional, as `x::T?` does, and also gives null
where the value does not convert; `x::?T?` is `x::?T`. `!` before a cast
asserts the value is present, `rows->(bonus!::float)`.

## Failure

A cast fails as a whole: if any element of the value cannot be converted,
the value per row of `K` fails, and no part of it is
converted. Under `::?` the value is null instead.

An error value in the value is not a failure, and `::?` does not turn it into
null. A cast reads an error value only at an element it converts, at a level
that may be null in the value and has no `?` in the target, or at a list on the
way to either. The whole value is then that error value, under `::?` too, also
when another part is null or fails to convert. Elsewhere the error value is
kept unless the value fails ([error propagation](error-propagation.md)), and
`!` follows the same rule. `count(rows->(1 // (mark - 7))::list(int))` is `2`, as
`count(rows->(1 // (mark - 7)))` is, while
`count(rows->(1 // (mark - 7))::list(float))` raises `division by zero`.

```
rows->(weight::int)               -- execution error: cannot cast 0.5 to int
rows->(weight::?int)              -- [null, null]
rows->((weight * 2)::int)         -- [1, 3]
rows->((weight * mark)::?int)     -- [null, 12], 3.5 and 12.0
rows->weight::list(int)           -- execution error: cannot cast 0.5 to int
rows->weight::?list(int)          -- null: one element fails, so the whole list does
(1e308 * 10.0)::?int             -- null: infinity is no int
rows->(bonus!::float)             -- execution error: 'int' is not optional, but found null
rows[false]->(weight::int)        -- []
```

## Conversions

A cast converts by the type catalog's conversions, and keeps a value whose
type is the target's. No conversion, no cast:

| From | To | Result |
| --- | --- | --- |
| `int` | `float` | the nearest float: `big::float` is `9007199254740992.0` |
| `float` | `int` | only a number without a fraction; a fraction, infinity and NaN fail |
| `int` | `text` | decimal digits, `-` for a negative number: `(-7)::text` is `"-7"` |
| `bool` | `text` | `"true"` or `"false"` |

```
2.0::int                -- 2
true::text              -- "true"
rows->(mark::text)       -- ["7", "8"]
true::int               -- annotation error: no conversion from bool to int
"1.0"::float            -- annotation error: no conversion from text to float
int::text               -- annotation error: no conversion from type to text
```

## Not implemented yet

- Conversions from text, and from `float` and `timestamp` to text.
- Struct targets.
- A `type` namespace, so that `type.timestamp` names the type when a field
  shadows `timestamp`. Since `x::type.int` is `(x::type).int`, it is written
  `x::(type.int)`.
