---
type: language
title: "Ordering"
summary: "`ordered_table`: which operations introduce, preserve or drop a defined row order."
status: planned
---

# Ordering

Nothing on `main` models order yet: a list keeps the order its
elements were given or computed in, and no type records it. This page
holds what the language spec has said about order so far.

A `table` is an unordered multiset of structs sharing the same field
schema.

## `ordered_table`

A `table` with a defined and stable row order. For example, a prefix needs a defined order to determine which values precede each position.

Operations fall into three categories with respect to ordering:

- **Introduces ordering**: `sort()`, `recurse()` — always produce `ordered_table`
- **Preserves ordering**: filter `[]`, project `.{}`, slice `[:]`, prefixes and suffixes — `ordered_table` in, `ordered_table` out
- **Does not produce ordering**: scan (storage has no guaranteed order), `group()` (output sequence is undefined) — always produce plain `table`

An `ordered_table` is accepted anywhere a `table` is expected (it is a subtype).

## What each operation does to order

| Operation | Order |
| --- | --- |
| [Projection](projection.md) `.{ }` | `table` → `table` (preserves unordered); `ordered_table` → `ordered_table` (preserves order) |
| [Filter](filter.md) `[ ]` | `table` → `table`; `ordered_table` → `ordered_table` (preserves order) |
| [`group`](group.md) | Destroys ordering — output is always a plain `table`. |
| [`flatten`](flatten.md) | Always produces an unordered `table` — both outer and inner orderings are discarded. |
| [`sort`](sort.md) | `table` → `ordered_table`; `ordered_table` → `ordered_table` (replaces existing order) |
| [Slices](slices.md) | Preserve order; on an unordered `table`, row indices are non-deterministic. |
| [`union`](union.md) | Always produces a plain `table` (ordering is discarded). |
| [`recurse`](recurse.md) | Always produces an `ordered_table`. |

`flatten(group(T, by: {k}).(value.{k, *}))` groups rows and immediately ungroups them, returning the original rows as a plain unordered `table`. This can be useful deliberately — for example, to strip ordering from an `ordered_table`.

## Direction

Whether order stays a separate type is not settled. The direction
[type catalog and casts](../directions/2026-12-05-type-catalog-and-casts.md) writes a list type as `list(T)` and
plans to describe whether a list's order must be preserved by a
property of `list` (its decision 8), and a list literal already gives
its elements in the written order ([lists](lists.md)).
