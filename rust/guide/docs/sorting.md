---
title: Sorting
summary: sort by one key or several, ascending or descending, and set operations.
order: 14
section: The language
---

# Sorting

```console
$ nq 'sort([3, 1, 2])'
[1, 2, 3]
$ nq 'sort(desc([3, 1, 2]))'
[3, 2, 1]
```

`sort(x)` orders the elements by themselves. `by:` gives a key, one value per element:

```console
$ nq 'sort(products, by: desc(price))[:3].{name, price}' shop.db
[
  {"name": "Hand grinder", "price": 79.00},
  {"name": "Moka pot", "price": 32.00},
  {"name": "Espresso beans 1kg", "price": 18.50}
]
```

For more than one key, write a struct:

```console
$ nq 'sort(products, by: {category, price: desc(price)}).{category, name, price}' shop.db -t table
category   name                price
─────────  ──────────────────  ─────
coffee     Espresso beans 1kg  18.50
coffee     Filter beans 1kg    16.00
coffee     Decaf beans 500g     9.75
equipment  Hand grinder        79.00
equipment  Moka pot            32.00
equipment  Paper filters        4.25
tea        Green tea 100g       6.40
tea        Earl Grey 100g       5.90
```

Keys count in the order written: by category, then by price within it, highest first.
`desc` and `asc` wrap a key.

## Where a sort goes

`sort` takes a list and gives a list, so put it around what you want ordered. Inside `.{…}`
it orders each element's own list:

```console
$ nq 'customers[:3].{name, latest: sort(orders, by: desc(placed_at))[:1].{id, placed_at}}' shop.db
[
  {"name": "Ada Byron", "latest": [{"id": 108, "placed_at": "2025-03-04T19:22:00"}]},
  {"name": "Bruno Keller", "latest": [{"id": 106, "placed_at": "2025-03-01T13:37:00"}]},
  {"name": "Chiara Rossi", "latest": [{"id": 110, "placed_at": "2025-03-08T15:10:00"}]}
]
```

A key can be any expression per element:

```console
$ nq 'sort(customers, by: {n: desc(count(orders)), name}).name' shop.db
["Ada Byron", "Bruno Keller", "Chiara Rossi", "Élise Martin", "Dmitri Volkov", "Farid Haddad"]
```

The sort is stable, so ties keep their order. Null sorts last:

```console
$ nq 'sort(customers, by: max(orders.placed_at)).name' shop.db
["Bruno Keller", "Dmitri Volkov", "Ada Byron", "Élise Martin", "Chiara Rossi", "Farid Haddad"]
```

`desc` reverses the whole order, so there null comes first:

```console
$ nq 'sort(customers, by: desc(max(orders.placed_at))).name' shop.db
["Farid Haddad", "Chiara Rossi", "Élise Martin", "Ada Byron", "Dmitri Volkov", "Bruno Keller"]
```

Numbers sort by value, text by code point (so `Z` comes before `a`, and accented letters
last), timestamps by time.

```console
$ nq 'sort(["b", "A", "a", "É"])'
["A", "a", "b", "É"]
```

There are no locale collations yet.

## Order elsewhere

Without `sort`, a list from a source comes in the order the source gives it. A database
table comes in primary key order.

## Distinct and union

```console
$ nq 'distinct(orders.status)' shop.db
["shipped", "cancelled", "paid", "new"]
$ nq 'union([1, 2, 2], [2, 3])'
[1, 2, 3]
$ nq 'union_all([1, 2], [2, 3])'
[1, 2, 2, 3]
```

`distinct` keeps the first of each. `union` joins two lists and drops repeats, `union_all`
keeps them. The two lists need the same type.
