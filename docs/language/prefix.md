---
type: language
title: "Prefix"
summary: "`prefix(x, of: v, into: {…})` gives each row of an ordered list fields computed from the rows up to it, such as a running total."
status: planned
---

# Prefix

The planned function `prefix(x, of: v, into: {…})` takes an ordered list.
For each row, it collects the values of `v` from the first row through
the current row. Inside `into`, `it` is that list of values. The fields
computed by `into` are added to the current row. By default, `of` selects
the row itself and `into` is `{value: it}`.

A suffix extends from the current row through the last row.

| Input           | Output          |
|-----------------|-----------------|
| `ordered_table` | `ordered_table` |

## Running totals

```
sort(transactions, by: {ts}) | prefix(
    it,
    of: amount,
    into: {running_total: sum(it)}
)
```

Each transaction keeps its `ts` and `amount` fields and gains a
`running_total`. For amounts `[10, 4, 7]` in timestamp order, the last
transaction's prefix contains all three amounts, so its running total is `21`.

## Direction

[Language evolution](../directions/2026-11-10-language-evolution.md) discusses window functions.
