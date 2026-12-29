---
type: language
title: "Filter"
summary: "`xs[p]` keeps the elements of a list for which the predicate `p` is true."
status: implemented
---

# Filter

`xs[p]` retains only the elements of `xs` matching a boolean
predicate. `xs` must be a list in each row of the
[enclosing context](enclosing-context.md). `p` is evaluated once per
[immediate element](enclosing-context.md#immediate-elements). It sees
the bound name, the fields of the element, and the names visible where
the filter is written ([names](names.md#resolution)). It must be one
`bool` per element, or one per row of the enclosing context, which
then decides for every element of that row's list; an optional `bool?`
is an annotation error ([below](#optional-values-in-a-predicate)). The
result has the type of `xs`. A filter introduces no names for what
follows it.

```
T[condition]
customers[age >= 30]
```

A bracket filters what is immediately on its left, and a `[` that
starts an expression is a list literal: [steps](steps.md#a-bracket-filters-what-is-on-its-left),
[lists](lists.md#list-literals).

## Optional values in a predicate

Filter conditions must be `bool`, not `bool?`. Using an optional value directly in a condition is an annotation error — null must be resolved first:

```
product[price > 10]                             -- annotation error if price: float?
product[(price ?? 0) > 10]                     -- null treated as 0
product[has_value(price)][price! > 10]         -- filter nulls first; price is still float?, so assert; it never raises
```

A filter does not change field types: after `product[has_value(price)]`,
`price` is still `float?`
([resolving optional values](resolving-optional-values.md)).

## Examples

The examples query the [example data](example-data.md).

Filter with `[condition]` before the struct projection:

```
customer[name = "Seb"]->{name}
product[price < 10]->{name, price}
```

**Multiple conditions:**

```
product[price < 10 and name = "eraser"]->{name}
product[price < 10][name = "eraser"]->{name}    -- chained: consecutive filter operations
```

**Filter without projection** — returns all fields:

```
product[price < 10]
```

**Filtering on a computed value:**

```
product[price * 0.9 < 10]->{name, price}
```

A filter after a step applies to what that step gives for each element, so to filter a projection's rows, put the projection in parentheses. The filter then sees the projected fields:

```
(product.{discounted: price * 0.9})[discounted < 10]
```
