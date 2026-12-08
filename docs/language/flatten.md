---
type: language
title: "Flatten"
summary: "`flatten(x)` concatenates every list level of `x` beneath the enclosing context into one list."
status: partial
---

# Flatten

Concatenates every list level of its argument beneath the enclosing context into one flat list. A null inner list adds no elements. An argument with only one list level there has nothing to flatten and is an error.

```
flatten(T.field)
```

`flatten` is the only construct that concatenates list levels
([invariants](invariants.md)): `flatten(courses.lectures)` is every
lecture, and `flatten(degrees.years.modules)` is every module. For
`xss = [[1], null, [2, 3]]` of type `list(list(int)?)`, `flatten(xss)`
is `[1, 2, 3]` of type `list(int)`. `flatten` carries the outermost `?`
of the list it takes: a null list gives null.

## Annotating rows with a group's value

The example queries the [example data](example-data.md).

Carrying the outer row's fields into each inner row first gives lateral join semantics.

Annotate each row with a group-level aggregate, then flatten back to a flat table:

```
order.{
    products: flatten(
        group(items.{name, price, cheap: price < 10}, by: {cheap})
            .(value.{cheap, group_count: count(value), *})
    )
}
-- table(cheap: bool, group_count: int, name: text, price: float)
-- every product row carries its group's count
```

This is the `group` equivalent of a SQL window function — annotate rows with group-level values without collapsing them.

## Not implemented yet

- `flatten` of an optional list.
