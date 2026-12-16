---
type: language
title: "Primitives"
summary: "The primitive types `int`, `float`, `text`, `bool`, `timestamp` and `type`, their literals, and types as values."
status: implemented
---

# Primitives

| Primitive | Literal |
| --- | --- |
| `int` | `3` |
| `float` | `3.0`, `1e3`, `.5` |
| `text` | `"three"` (double quotes only) |
| `bool` | `true`, `false` |
| `timestamp` | None. |
| `type` | None: a type name, such as `int` ([below](#types-as-values)). |

Values also come from catalog fields, and operators yield `int`, `float` and
`bool`. There is no `null` literal. Any type can be
[optional](optional-values.md).

## Equality and order

How values compare is in [Operators](operators.md#comparisons). The
default type catalog orders each of its primitives:

| Primitive | Order |
| --- | --- |
| `int` | By value. |
| `float` | By value; NaN after every other float, infinity included, and NaN equals itself. `0.0 = -0.0`. |
| `text` | By code point: `"Z" < "a"`. |
| `timestamp` | In time order, whatever the offset and precision; one without an offset is in UTC. |

## Types as values

A type is a value too, of the primitive type `type`. The name of each
primitive except `type` is a name whose value is that type, and a
postfix `?` gives the optional type of a type:

```
int               -- the type int, "int" in JSON
int?              -- the type int?
(int?)?           -- execution error: a type is optional at most once
```
