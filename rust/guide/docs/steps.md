---
title: Steps
summary: Fields, .{ } and .( ), it, names, struct literals and pipes, and how a step works per element.
order: 11
section: The language
---

# Steps

A step is what follows an expression: `.field`, `.{…}`, `.(…)` or `[…]`. This page has the
first three. `[…]` is in [Filters and indexing](filters.md).

## Fields

```console
$ nq 'customers.name' shop.db
["Ada Byron", "Bruno Keller", "Chiara Rossi", "Dmitri Volkov", "Élise Martin", "Farid Haddad"]
```

`x.name` reads a field of a struct. On a list it reads the field of each element, so this is
a list of names. A path goes as deep as the data does:

```console
$ nq 'commits[:2].author.name' project
["Maya Chen", "Tom Okafor"]
$ nq 'customers[:3].orders.id' shop.db
[[101, 103, 108], [102, 106], [104, 110]]
```

The second is a list of lists: one list of order ids per customer. A step never merges list
levels. [`flatten`](aggregates.md#flatten) does that when you ask.

## Choose fields with .{}

```console
$ nq 'products[:2].{name, gross: price * 1.2}' shop.db
[{"name": "Espresso beans 1kg", "gross": 22.200}, {"name": "Filter beans 1kg", "gross": 19.200}]
```

`.{…}` makes one struct per element. `name` is short for `name: name`, and a path such as
`customer.name` takes its last step's name. A computed field needs a name of its own. `*` means every field not written yet:

```console
$ nq 'products[:2].{*, gross: price * 1.2}' shop.db
[
  {"id": 1, "name": "Espresso beans 1kg", "category": "coffee", "price": 18.50, "gross": 22.200},
  {"id": 2, "name": "Filter beans 1kg", "category": "coffee", "price": 16.00, "gross": 19.200}
]
```

A field can use the ones written before it, not the ones after.

```console
$ nq '{a: 1, b: a + 1}'
{"a": 1, "b": 2}
```

This has a catch. A field hides anything of the same name, links included:

```console
$ nq 'customers.{name, orders: count(orders), last: max(orders.placed_at)}' shop.db
error: 'orders' is int here, the field written before it; it has no field 'placed_at'

1 | customers.{name, orders: count(orders), last: max(orders.placed_at)}
  |                                                   ^^^^^^^^^^^^^^^^
```

Inside this `.{…}`, `orders` after the first field is the count, an integer. Name the count
`n` and the query works.

```console
$ nq 'customers[:2].{name, n: count(orders), last: max(orders.placed_at)}' shop.db
[
  {"name": "Ada Byron", "n": 3, "last": "2025-03-04T19:22:00"},
  {"name": "Bruno Keller", "n": 2, "last": "2025-03-01T13:37:00"}
]
```

## Any name, in backticks

A name is a word such as `unit_price`. A column called `order id`, `2x` or `and`, or a JSON
key `+1`, is written in backticks, which work wherever a name does. A doubled backtick
stands for one.

```console
$ nq 'products[:1].{`unit price`: price}.{`unit price`, `and`: `unit price` * 2}' shop.db
[{"unit price": 18.50, "and": 37.00}]
```

## One value per element with .()

```console
$ nq 'products[:3].(price * 2)' shop.db
[37.00, 32.00, 19.50]
$ nq 'customers.(count(orders))' shop.db
[3, 2, 2, 1, 2, 0]
```

`x.(e)` evaluates `e` once per element of `x`. `x.{…}` is the same with a struct for `e`.

## it and binders

`it` is the current element.

```console
$ nq '[1, 2, 3].{n: it, square: it * it}'
[{"n": 1, "square": 1}, {"n": 2, "square": 4}, {"n": 3, "square": 9}]
```

A bare name in a step means a field of the current element, so `price` is `it.price`. To
reach an outer element from an inner step, give it a name with `c =>`:

```console
$ nq 'customers[:2].(c => c.orders.{id, who: c.name})' shop.db
[
  [
    {"id": 101, "who": "Ada Byron"},
    {"id": 103, "who": "Ada Byron"},
    {"id": 108, "who": "Ada Byron"}
  ],
  [{"id": 102, "who": "Bruno Keller"}, {"id": 106, "who": "Bruno Keller"}]
]
```

A field name is looked up outwards too, so `customers[:2].(orders.{id, who: name})` gives the
same here. Use a binder when the inner element has a field of that name.

## A step sees its own element

A step in a path does not see the fields of the steps before it.

```console
$ nq 'customers[:2].orders.{id, who: name}' shop.db
error: name 'name' not in scope
names here: id, it, customer_id, status, placed_at, shipped_at, customer, order_items, customers, employees, orders, products, …

1 | customers[:2].orders.{id, who: name}
  |                                ^^^^
```

`name` belongs to the customer, and `.{…}` here applies to orders. Write the inner step
inside parentheses, as above, and it can see `name`.

## Lists inside lists

A step visits one list level. On a list of lists, `.(…)` sees each inner list.

```console
$ nq '[[1, 2], [3]].(count(it))'
[2, 1]
$ nq '[[1, 2], [3]].(it * 10)'
[[10, 20], [30]]
```

An operator goes all the way down: `it * 10` applies to every number.

## Struct literals

A `{…}` that follows nothing builds one struct. It does not loop.

```console
$ nq '{customers: count(customers), products: count(products)}' shop.db
{"customers": 6, "products": 8}
```

`{…}` after a `.` is applied to each element. On its own it is one value.

## Pipes

`x | e` evaluates `e` with all of `x` as `it`.

```console
$ nq 'orders[status = "new"] | count(it)' shop.db
2
$ nq 'customers.name | sort(it) | it[:3]' shop.db
["Ada Byron", "Bruno Keller", "Chiara Rossi"]
```

A step looks at each element. A pipe looks at the whole value. A pipe binds last, so
`a | count(it) + 1` is `a | (count(it) + 1)`.

In a pipe, field names are not in scope: write `it.placed_at`.

```console
$ nq 'orders[0] | it.placed_at' shop.db
"2025-01-05T09:12:00"
```

Coming from `jq`: a path is like `.a[].b`, but you never write `[]`, and a path on a list
keeps the list structure instead of producing a stream.
