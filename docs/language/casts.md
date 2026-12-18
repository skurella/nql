---
type: language
title: "Casts"
summary: "`x::T` converts a value to type `T`, as a whole; `x::?T` gives null where `x::T` would fail."
status: partial
---

# Casts

`x::T` converts the value of `x` to the type `T`. `x::?T` does the same, but
a value that cannot be converted gives null instead of an error. The
examples use the casts catalog:

```
rows: list(struct{name: text, mark: int, weight: float, bonus: int?, code: text})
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
`list(int)` or a parenthesised expression, followed by any number of `?`.

```
rows.(mark::float + 1)          -- [8.0, 9.0], as (mark::float) + 1
rows.(mark::float::int::text)   -- ["7", "8"]
rows.(mark::float?)             -- [7.0, 8.0], the target is float?
rows.{mark::text}               -- [{mark: "7"}, {mark: "8"}]; the field takes the operand's name
rows[mark::float > 7.5].name    -- ["Bob"]
```

## The target

The target is an ordinary expression that reads no data and does not
depend on the row. It is evaluated while the plan is built, and gives one
value of type `type` per row of the enclosing context `K`.

```
{t: float, v: 1::t}                 -- {t: float, v: 1.0}
1::single([float])                  -- 1.0
rows.(1::single([float]))           -- [1.0, 1.0]
rows.(mark::mark)                   -- annotation error: the cast's target is not a type
{int: 1}.(2.0::int)                 -- annotation error: the cast's target is not a type
[int, float].(1::it)                -- annotation error: the cast's target depends on its row
rows.(mark::single(rows.(float)))   -- annotation error: the cast's target reads data
1::list(int? ?)                     -- annotation error: type 'int?' is already optional
```

A name shadows a type, as any name does: in `{int: 1}.(2.0::int)`, `int` is
the field.

## The whole value

The target names the type of the whole value, with the same list levels as
the value has per row of `K`. It is not applied to each element.

```
rows.mark::list(float)          -- [7.0, 8.0]
rows.(mark::float)              -- [7.0, 8.0], one value per row
xss::list(list(float))          -- [[1.0, 2.0], [3.0]]
xss::list(float)                -- annotation error: the cast's target has 1 list level, but the value has 2
rows.code::?int                 -- annotation error: the cast's target has 0 list levels, but the value has 1
rows::list(int)                 -- annotation error: cannot cast a struct to int
```

## Optional values

Every level of the value, each list and the element, that may be null must
be optional in the target. A cast cannot drop a `?`.

```
rows.(bonus::float?)       -- [2.0, null]
rows.(bonus::float)        -- annotation error: 'float' is not optional, but the value may be null there
zs::list(float?)?          -- [1.0, null]
zs::list(float?)           -- annotation error: 'list(float?)' is not optional, but the value may be null there
zn::list(float?)?          -- null
```

A target may add a `?` where the value has none: `rows.mark::list(int)?`
is `[7, 8]` of type `list(int)?`. `x::?T` makes the target's outermost
level optional, as `x::T?` does, and also gives null where the value does
not convert; `x::?T?` is `x::?T`:

```
rows.(bonus::?float)       -- [2.0, null]
zs::?list(float?)          -- [1.0, null]
zs::?list(float)           -- annotation error: 'float' is not optional, but the value may be null there
```

## Failure

A cast fails as a whole: if any element of the value cannot be converted,
the value per row of `K` is an error value, and no part of it is
converted. Under `::?` the value is null instead. An error value anywhere
inside the value makes the whole value that error value, under `::?` too,
even where nothing converts ([error propagation](error-propagation.md)):
`count(rows.(1 // (mark - 7))::list(int))` raises `division by zero`, while
`count(rows.(1 // (mark - 7)))` is `2`.

```
rows.(weight::int)               -- execution error: cannot cast 0.5 to int
rows.(weight::?int)              -- [null, null]
rows.((weight * 2)::int)         -- [1, 3]
rows.((weight * mark)::?int)     -- [null, 12], 3.5 and 12.0
rows.weight::list(int)           -- execution error: cannot cast 0.5 to int
rows.weight::?list(int)          -- null: one element fails, so the whole list does
(1e308 * 10.0)::?int             -- null: infinity is no int
rows.(bonus!::float)             -- execution error: '!' found null
rows[false].(weight::int)        -- []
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
rows.(mark::text)       -- ["7", "8"]
true::int               -- annotation error: no conversion from bool to int
"1.0"::float            -- annotation error: no conversion from text to float
int::text               -- annotation error: no conversion from type to text
```

## Not implemented yet

- A cast that drops a `?`. What it does with a null is open.
- Conversions from text, and from `float` and `timestamp` to text.
- Struct targets.
- A `type` namespace, so that `type.timestamp` names the type when a field
  shadows `timestamp`. Since `x::type.int` is `(x::type).int`, it is written
  `x::(type.int)`.
