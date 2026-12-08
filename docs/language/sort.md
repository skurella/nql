---
type: language
title: "Sort"
summary: "`sort(x, by: key)` orders the elements of a list by a key; `desc` and `collate` wrap a key to change how it compares."
status: planned
---

# Sort

The planned `sort(x, by: key)` evaluates the key once per element of `x` and orders the rows by the key’s natural order.

| Input | Output |
|-------|--------|
| `table` | `ordered_table` |
| `ordered_table` | `ordered_table` (replaces existing order) |

```
sort(sales, by: desc(date))
```

`desc(date)` returns a key whose order is reversed, so the latest date comes first.
`collate(name, "de")` returns a text key ordered using German collation.
Other functions use that same ordering. For example, `max(collate(customers.name, "de"))` finds the last name in German collation order.

The examples query the [example data](example-data.md).

```
sort(product.{name, price}, by: price)
sort(product.{name, price}, by: desc(price))
```

Each customer's orders can be sorted separately. In `sort(customer.orders, by: created)`,
each element is a list of orders, so `created` cannot serve as the key there.
Calling `sort` inside the customer projection gives it one customer's orders:

```
customer.{
    name,
    orders: sort(orders.{number, created}, by: desc(created))
}
```

## Direction

[Language evolution](../directions/2026-11-10-language-evolution.md) has the design of ordering by key
wrappers.

The [sort and prefix spike](../directions/2026-12-05-sort-and-prefix.md)
records the design being decided now, in which a direction belongs to a
list rather than to a key.
