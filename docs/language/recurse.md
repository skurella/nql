---
type: language
title: "Recurse"
summary: "`recurse(start, step)` repeatedly applies a step to the rows it has reached, to walk a tree or a graph."
status: planned
---

# Recurse

Repeatedly evaluate a step for each current row, beginning with the starting node or table. The result is an `ordered_table` that includes the starting rows and follows the specified traversal order.

The structure of each output row depends on what the step yields:

| Step output     | `recurse` output                                            |
|-----------------|----------------------------------------------------------------|
| `struct`        | `ordered_table` of those structs (one node per row)           |
| `table`         | `ordered_table` where each row has `value: table(...)`        |
| `ordered_table` | `ordered_table` where each row has `value: ordered_table(...)`|

Use `flatten(R.value)` on the result `R` of the second and third forms to produce a flat `table` of all nodes.

**Arguments:**

- **step** (positional) — an expression evaluated per row to produce the next level
- **`traversal:`** — `bfs` (default, level-order), `dfs_pre` (pre-order), `dfs_post` (post-order)
- **`distinct:`** — a struct `{...}` used to identify already-visited rows; rows whose projected value matches a previously seen row are skipped. Defaults to `{*}` (all fields), so cycles are always broken. Narrow it when the step adds computed fields that would make every row structurally unique under `{*}` — e.g. `distinct: {name}` when the step computes `depth: depth + 1`.

**Homogeneity:** the step must produce rows of the same schema as the seed. A schema
mismatch is an annotation error.

## Examples

Suppose each category has a `name` and a list of `subcategories`.
Starting at Electronics, each step reads the current category's subcategories:

```
recurse(categories[name = "Electronics"], c => c.subcategories)
```

The step produces a table, so each output row has a `value` field holding
a list of categories. Applying `flatten` to that field collects all visited
categories in one table.

To record depth, give the starting rows a depth of zero and add one at
each step. Using `name` as the key lets the traversal recognize a category
it has already visited even when it reaches it at a different depth.

```
recurse(
    categories[name = "Electronics"].{*, depth: 0},
    c => c.subcategories.{*, depth: c.depth + 1},
    distinct: {name}
)
```

## Direction

[Language evolution](../directions/2026-11-10-language-evolution.md#punted) leaves `recurse` open.
