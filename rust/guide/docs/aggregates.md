---
title: Aggregates and group
summary: Count, sum and friends, flatten, group, and why nesting keeps counts right.
order: 13
section: The language
---

# Aggregates and group

An aggregate makes one value of a list.

```console
$ nq '{n: count(products), total: sum(products.price), mean: avg(products.price)}' shop.db
{"n": 8, "total": 171.80, "mean": 21.475}
```

The aggregates are `count`, `sum`, `avg`, `min`, `max`, `any`, `all` and `single`. They work
on the list that is there, so inside `.{…}` they work per element:

```console
$ nq 'customers.{name, n: count(orders), first: min(orders.placed_at)}' shop.db -t table
name           n  first
─────────────  ─  ───────────────────
Ada Byron      3  2025-01-05T09:12:00
Bruno Keller   2  2025-01-09T17:45:00
Chiara Rossi   2  2025-02-11T20:30:00
Dmitri Volkov  1  2025-03-03T10:05:00
Élise Martin   2  2025-02-20T08:00:00
Farid Haddad   0  -
```

`count` counts every element. The others [skip nulls](optional.md#null-is-skipped). For a
customer without orders, `count` is 0 and `min` is null. So the type of `min`, `max`
and `avg` is optional, and `count` and `sum` are not.

`single` wants exactly one element, and fails otherwise. Use it where `[0]` would hide a
mistake:

```console
$ nq 'single(customers[country = "DE"])' shop.db
error: single needs exactly one element, got 2 elements

1 | single(customers[country = "DE"])
  | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
```

## flatten

`sum` adds numbers, not lists. Over a list of lists, `count` counts the inner lists.

```console
$ nq 'count(customers.orders)' shop.db
6
$ nq 'count(flatten(customers.orders))' shop.db
10
```

`flatten` joins the list levels into one. Nothing else does: there is no surprise where a
step or an aggregate mixes levels.

```console
$ nq 'customers.{name, spent: sum(flatten(orders.order_items.(quantity * product.price)))}' shop.db
[
  {"name": "Ada Byron", "spent": 130.85},
  {"name": "Bruno Keller", "spent": 67.50},
  {"name": "Chiara Rossi", "spent": 106.45},
  {"name": "Dmitri Volkov", "spent": 159.00},
  {"name": "Élise Martin", "spent": 104.95},
  {"name": "Farid Haddad", "spent": 0}
]
```

`orders.order_items.(…)` has two list levels per customer, so `flatten` it before `sum`.
`quantity * product.price` sits inside `.(…)` because an operator cannot take two lists:

```console
$ nq 'order_items.quantity * order_items.product.price' shop.db
error: function '*' cannot be applied between two lists; write it inside a value projection, e.g. items.(count * price)

1 | order_items.quantity * order_items.product.price
  | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
```

## distinct and union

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

## Why counts stay right

An order with three items and two shipments. First make the data:

```console
$ sqlite3 ship.db "
CREATE TABLE orders (id INTEGER PRIMARY KEY);
CREATE TABLE items (order_id INTEGER NOT NULL REFERENCES orders, price INTEGER NOT NULL);
CREATE TABLE shipments (order_id INTEGER NOT NULL REFERENCES orders, cost INTEGER NOT NULL);
INSERT INTO orders VALUES (1);
INSERT INTO items VALUES (1, 10), (1, 20), (1, 30);
INSERT INTO shipments VALUES (1, 4), (1, 6);"
```

The obvious SQL joins both and adds up:

```console
$ sqlite3 -header -column ship.db "
SELECT o.id, sum(i.price) AS items_total, sum(s.cost) AS shipping
FROM orders o
JOIN items i ON i.order_id = o.id
JOIN shipments s ON s.order_id = o.id
GROUP BY o.id"
id  items_total  shipping
--  -----------  --------
1   120          30
```

Both numbers are wrong. The items are 60 and the shipping 10. The join made six rows, three
items times two shipments, and each value was added more than once. The fix in SQL is to
aggregate each side in its own subquery and join the results.

In NQL the two lists stay two lists, so there is nothing to multiply:

```console
$ nq 'orders.{id, items_total: sum(items.price), shipping: sum(shipments.cost)}' ship.db
[{"id": 1, "items_total": 60, "shipping": 10}]
```

## group

```console
$ nq 'group(sales, by: {region}, into: {units: sum(units), rows: count(it)})' sales.csv
[{"region": "north", "units": 286, "rows": 31}, {"region": "south", "units": 273, "rows": 26}]
```

`by:` is the key, a struct, so it can have several fields and computed ones. `into:` is
evaluated once per group. In it, `it` is the group's rows and each field name is the list of
that field over the group.

```console
$ nq 'group(orders, by: {month: truncate(placed_at, "month")}, into: {n: count(it)})' shop.db
[
  {"month": "2025-01-01T00:00:00", "n": 2},
  {"month": "2025-02-01T00:00:00", "n": 3},
  {"month": "2025-03-01T00:00:00", "n": 5}
]
```

Without `into:`, each group has the key and a `value` list with the rest:

```console
$ nq 'group(customers, by: {country}).{country, names: value.name}' shop.db
[
  {"country": "GB", "names": ["Ada Byron"]},
  {"country": "DE", "names": ["Bruno Keller", "Dmitri Volkov"]},
  {"country": "IT", "names": ["Chiara Rossi"]},
  {"country": "FR", "names": ["Élise Martin", "Farid Haddad"]}
]
```

To compute on each row inside `into:`, loop over `it`:

```console
$ nq 'group(order_items, by: {product.category}, into: {sales: sum(it.(quantity * product.price))})' shop.db
[
  {"category": "coffee", "sales": 236.25},
  {"category": "equipment", "sales": 271.00},
  {"category": "tea", "sales": 61.50}
]
```

`sum(quantity * product.price)` would fail here: both are lists.

The groups come out in the order their first row was seen. [Sort](sorting.md) the
result for another order.

Coming from SQL: there is no `HAVING`, filter the result of `group`. There is no `GROUP BY`
on the side either, `group` is a function on a list, so you can use it inside `.{…}` to group
each customer's orders.

```console
$ nq '(group(sales, by: {product}, into: {units: sum(units)}))[units > 100]' sales.csv
[
  {"product": "Green tea 100g", "units": 115},
  {"product": "Espresso beans 1kg", "units": 133},
  {"product": "Hand grinder", "units": 146}
]
```
