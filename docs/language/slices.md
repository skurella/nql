---
type: language
title: "Slices and indexing"
summary: "`xs[n]` selects one element by index, and `xs[:n]`, `xs[n:]`, `xs[n:m]` a range."
status: planned
---

# Slices and indexing

Select a row by index or a range of rows. Uses Python-style slice syntax inside `[]`, distinguished from a filter by the presence of integers and `:` rather than a boolean expression.

| Form    | Input           | Output          | Notes                         |
|---------|-----------------|-----------------|-------------------------------|
| `[n]`   | `table`         | `struct`        | arbitrary row                 |
| `[n]`   | `ordered_table` | `struct`        | single row by index           |
| `[:n]`  | `table`         | `table`         | N arbitrary rows              |
| `[:n]`  | `ordered_table` | `ordered_table` | first n rows, order preserved |
| `[n:]`  | `table`         | `table`         | skip N arbitrary rows         |
| `[n:]`  | `ordered_table` | `ordered_table` | skip first n rows             |
| `[n:m]` | `table`         | `table`         | M-N arbitrary rows            |
| `[n:m]` | `ordered_table` | `ordered_table` | rows n to m                   |

On an unordered `table`, row indices are non-deterministic. Slicing is valid but results may vary across executions.

```
sort(product, by: {p: desc(price)})[:10]  -- top 10 most expensive
sort(product, by: {p: desc(price)})[0]    -- single most expensive, returns struct
sort(product, by: {price})[10:20]         -- rows 11–20 (0-indexed)
product[:10]                            -- 10 arbitrary rows (no ordering)
```

The pages also call `[n]` a single-row slice, an index and row
access. It is the planned route from a list to one of its elements
([lists](lists.md)).

## Direction

[Language evolution](../directions/2026-11-10-language-evolution.md) has the agreed design of integer
indexing: which list `[0]` indexes after a step, and that the index
may depend on an enclosing row.
