---
type: language
title: "Primitives"
summary: "The primitive types `int`, `float`, `text`, `bool` and `timestamp`, and their literals."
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

Values also come from catalog fields, and operators yield `int`, `float` and
`bool`. There is no `null` literal. Any type can be
[optional](optional-values.md).
