---
type: language
title: "Lists"
summary: "A list `list(T)` holds elements of one type; a list literal `[e1, e2, …]` builds one, and a list of lists stays nested."
status: partial
---

# Lists

Write `list(T)` for a list with elements of type `T`. A list of lists
stays nested: only [`flatten`](flatten.md) concatenates list levels.

`int` and `list(int)` are different types, even when the list happens
to hold one element: how many elements a list holds is data and never
enters a type. There is no implicit conversion between them. The
planned route from a list to one of its elements is the index `[0]`
([slices](slices.md)).

## List literals

A list of its elements, in the written order. A `[` that starts an
expression starts a list literal; after an expression it is a filter. Each
element is evaluated per row of the enclosing context, and the literal gives
one list per row. A list of lists stays nested: `flatten` concatenates.

```
[1, 2, 3][it > 1]                         -- [2, 3]
rows.([mark, bonus ?? 0])                 -- [[7, 2], [8, 0]], for rows = [{mark: 7, bonus: 2}, {mark: 8, bonus: null}]
customers[any(["NL", "DE"] = country)]    -- customers in either country
flatten([[1, 2], [3]])                    -- [1, 2, 3]
```

The elements of a list literal do not see each other, unlike the
fields of a struct.

## Element types

The elements of a list literal have the
same type apart from `?`: as many list levels, the same primitive, or structs
with the same field names in the same order. The list's element is optional
wherever an element's is: for `mark: int` and `bonus: int?`, `[mark, bonus]`
has type `list(int?)`. `[1, "a"]` is an annotation error.

## Not implemented yet

- `[1, 2.5]`: an annotation error until implicit conversions land
  ([type catalog and casts](../directions/2026-12-05-type-catalog-and-casts.md)).
- `[]`: an annotation error, since it has no element type.
