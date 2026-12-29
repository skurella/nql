---
type: language
title: "Flatten"
summary: "`flatten(x)` concatenates every list level of `x` beneath the enclosing context into one list."
status: implemented
---

# Flatten

Concatenates every list level of its argument beneath the enclosing context into one flat list. A null inner list adds no elements. An argument with only one list level there has nothing to flatten and is an error.

```
flatten(T->[field])
```

A `->` step joins the lists of the elements it is applied to
([steps](steps.md#--puts-the-results-into-one-list)): `courses->lectures` is already every
lecture, and so is `flatten(courses->[lectures])`. `flatten` is for a value
that is a list of lists, such as the list literal
`flatten([[1, 2], [3]])`, and for joining every level at once. For
`xss = [[1], null, [2, 3]]` of type `list(list(int)?)`, `flatten(xss)`
is `[1, 2, 3]` of type `list(int)`. `flatten` carries the outermost `?`
of the list it takes: a null list gives null.

## Annotating rows with a group's value

The example queries the [example data](example-data.md).

Annotate each row with a group-level aggregate: the inner path reads the group's fields, and `->` joins the groups back into one flat table:

```
order->{
    products: group(items->{name, price, cheap: price < 10}, by: {cheap})
        ->(value->{cheap, group_count: count(value), *})
}
-- table(cheap: bool, group_count: int, name: text, price: float)
-- every product row carries its group's count
```

This is the `group` equivalent of a SQL window function — annotate rows with group-level values without collapsing them.
