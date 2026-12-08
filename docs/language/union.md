---
type: language
title: "Union"
summary: "`T union S` combines two tables of the same schema, without duplicates; `union all` keeps them."
status: planned
---

# Union

Combine two tables of identical schema into one. `union` deduplicates rows; `union all` retains all rows including duplicates. Both operands must have the same field schema — a mismatch is an annotation error. Always produces a plain `table` (ordering is discarded).

| Input           | Output  |
|-----------------|---------|
| `table`         | `table` |
| `ordered_table` | `table` |

```
T union S
T union all S
```

## Direction

[Language evolution](../directions/2026-11-10-language-evolution.md#punted) leaves `union` open.
