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

## Types as values

A type is a value too, of the primitive type `type`. The name of each
primitive except `type` is a name whose value is that type, and a
postfix `?` gives the optional type of a type:

```
int               -- the type int, "int" in JSON
int?              -- the type int?
{t: int, u: text?}
```

A type name resolves after every other name, the catalog's included
([names](names.md#resolution)), so a field or table named `text` hides
the type `text`. `?` applies to a type: `1?` is an annotation error. A
type is optional at most once, so `?` on an optional type, as in
`(int?)?`, is an execution error.
