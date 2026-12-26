---
title: Filters and indexing
summary: Keep the elements that match, take one by position, or take a range.
order: 12
section: The language
---

# Filters and indexing

Square brackets do three jobs: filter, index and slice.

## Filter

```console
$ nq 'products[price > 30].name' shop.db
["Moka pot", "Hand grinder"]
$ nq 'customers[country = "DE" and count(orders) > 1].name' shop.db
["Bruno Keller"]
```

`xs[p]` keeps the elements for which `p` is true. Inside, field names mean fields of the
element, and `it` is the element:

```console
$ nq '[5, 1, 4, 2][it > 2]'
[5, 4]
```

A filter after a filter narrows further. `customers[country = "DE"][count(orders) > 1]` is
the same as the `and` above.

The condition can use any expression, including a list of the element's own:

```console
$ nq 'customers[any(orders.status = "paid")].name' shop.db
["Bruno Keller", "Dmitri Volkov"]
```

`orders.status = "paid"` is a list of bools, so `any` or `all` has to pick. A bare list is
not a condition:

```console
$ nq 'customers[orders.status = "paid"].name' shop.db
error: a filter's condition is one bool per element, but this is a list of them

1 | customers[orders.status = "paid"].name
  |           ^^^^^^^^^^^^^^^^^^^^^^
```

## A missing value does not match

A condition may be optional (`bool?`). Where it is null, the element is dropped, as in SQL:

```console
$ nq 'customers[email != "ada@example.com"].name' shop.db
["Bruno Keller", "Chiara Rossi", "Élise Martin", "Farid Haddad"]
```

Dmitri Volkov has no email, so is not in the result, although `!=` might suggest it. To keep
the missing ones, say so with `??`, see [Optional values](optional.md).

## Filter what is on the left

A bracket filters what is immediately before it. Here it filters each customer's orders:

```console
$ nq 'customers[:3].orders[status = "shipped"].id' shop.db
[[101, 103], [102], []]
```

To filter the result of a whole path, use parentheses. This keeps the customers' lists with
more than two orders:

```console
$ nq '(customers.orders)[count(it) > 2].id' shop.db
[[101, 103, 108]]
```

After `.{…}` there is one value per element, so wrap it before filtering:

```console
$ nq '(products.{name, gross: price * 1.2})[gross > 30]' shop.db
[{"name": "Moka pot", "gross": 38.400}, {"name": "Hand grinder", "gross": 94.800}]
```

## Index

```console
$ nq 'customers[0].name' shop.db
"Ada Byron"
$ nq 'customers[-1].name' shop.db
"Farid Haddad"
$ nq 'customers[10].name' shop.db
null
```

`[0]` is the first element and `[-1]` the last. Out of range is null, not an error, so the
type of `xs[0]` is optional. An integer that does not read the element is an index; a `bool`
is a filter. An index and a slice also work on an array in
[data without a schema](dynamic.md).

A bracket applies to what is before it, so `customers.name[0]` would index each name, which
is not a list. Write `customers[0].name` or `(customers.name)[0]`.

```console
$ nq '(customers.name)[0]' shop.db
"Ada Byron"
```

## Slice

```console
$ nq '[1, 2, 3, 4, 5][1:3]'
[2, 3]
$ nq '[1, 2, 3, 4, 5][:2]'
[1, 2]
$ nq '[1, 2, 3, 4, 5][-2:]'
[4, 5]
```

As in Python: from the first number up to, not including, the second. There is no step
(`[::2]`). A slice takes the list in the order the source gives it. [Sort](sorting.md) first
when another order matters.

On a nested path a slice works per list:

```console
$ nq 'customers[:3].orders[:1].id' shop.db
[[101], [102], [104]]
```

To slice a text, use the function `slice`.
