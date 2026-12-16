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
postfix `?` gives the optional type of a type. `list(T)` gives the type
of a list with elements of type `T`. `struct(name: T, …)` gives the type of
a struct with those fields in the written order, and `struct()` the type of
`{}`. Both are scalar functions ([functions](functions.md)), so they apply
pointwise to a list of types:

```
int                           -- the type int, "int" in JSON
int?                          -- the type int?
(int?)?                       -- execution error: a type is optional at most once
list(int)                     -- the type list(int)
list(int?)?                   -- the type list(int?)?
list([int, text])             -- [list(int), list(text)]
struct(name: text, mark: int) -- the type struct(name: text, mark: int)
struct()                      -- the type of {}
struct(a: [int, text])        -- [struct(a: int), struct(a: text)]
```
