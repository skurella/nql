---
type: language
title: "Sort"
summary: "`sort(x, by: {…})` reorders the immediate elements of a list by a key struct, stably, null last."
status: partial
---

# Sort

`sort(x, by: {k1, k2})` reorders the immediate elements of `x`, once per
row of the [enclosing context](enclosing-context.md) `K`. The examples
query the [example data](example-data.md).

```
sort(product, by: {price})              -- cheapest first
sort(product, by: {price, name})        -- equal prices by name
sort(product, by: {p => net: p.price * 0.8})
```

## The key

`by:` takes a struct, like [`group`](group.md)'s. It is evaluated once per
immediate element of `x`, as the struct of `x.{…}` is: the element's fields
are in scope by name, `it` is the element, and the struct may start with a
binder that names it. A computed field needs a name, as in any struct
literal. `by: price` is an annotation error: `'by:' must be a struct`.

The elements are ordered by the key's first field, then the second, and so
on, each as `<` orders it ([comparisons](operators.md#comparisons)); a field
that is a struct compares field by field. Every field must be ordered: a key
field that is a list, or a value whose type has no order, is an annotation
error.

Without `by:`, the key is the element itself: `sort(product.price)` sorts
the prices, and `sort(product)` sorts the products by their fields in order,
which works only when every field is ordered.

## Order

- **Stable.** Elements with equal keys keep their order in `x`.
- **Null last.** A key that is null comes after every present value, and so
  does a null field of a key, at every level. The elements of a list may be
  optional: without `by:` a null element is a null key, so it sorts last;
  with `by:`, the key is evaluated for it like any element. Sorting a list
  that may itself be null is not supported yet.
- **A fresh alignment.** The sorted list no longer pairs element by element
  with `x`, so it has a fresh [alignment](../implementation/alignments.md):
  `sort(product, by: {price}).price + product.price` is an annotation error,
  two lists.

## Lists of lists

An element of `x` may itself be a list, when `x` has more than one axis past
`K`; it moves whole. A list is not ordered, so such elements need a `by:`
that gives one value per element: in `sort(customer.orders, by: {n:
count(it)})` each element is one customer's list of orders, and `it` is that
list. `by: {created}` there is an annotation error, since each `created` is
a list.

To sort each customer's orders separately, call `sort` inside the
customer's projection, where it runs once per customer:

```
customer.{
    name,
    orders: sort(orders.{number, created}, by: {created})
}
```

## Errors in the key

A key whose value is an error value, at any depth, makes the sorted list in
that row of `K` that error: its order is unknown. The other rows sort as
usual, and the error reaches the result only where the list is needed.

## Not implemented yet

- `desc(xs)` and `asc(xs)`, which mark a list to be sorted descending or
  ascending: `sort(product, by: {p: desc(price)})`.
- Any orderable value as `by:`, not only a struct.
- Collations, such as text compared without case.
