---
type: language
title: "Group"
summary: "`group(x, by: {…}, into: {…})` partitions the immediate elements of a list by a key and gives one row per group."
status: partial
---

# Group

`group` groups the immediate elements of its input list. If each customer has a list of orders, the placement of `group` determines which orders can belong to the same group.

| Query | Result |
|---|---|
| `group(flatten(customers.orders), by: {status})` | One group per status across all customers. |
| `customers.(group(orders, by: {status}))` | One list of status groups per customer. |

Partition a table by zero or more key fields. Produces a `table` of structs where each row contains the group key fields plus a `value` field — a nested `table` of the rows belonging to that group, without the fields the key already carries. A row field is left out of `value` when the `by:` struct has a field of the same name; such a key field must be that row field (`k`, `k: k`, `k: it.k`, or a sibling key that is it, as in `{g: k, k: g}`), otherwise give the key another name.

```
group(T, by: {key})
-- produces: table(key: ..., value: table(non_key_fields...))
```

The `by:` struct is evaluated for each row like the struct of a projection over `T`, so a key can be any expression, including a struct or a list: `group(orders, by: {month: month(created)})`. Rows go in the same group when their keys are equal: structs field by field, lists element by element in order. For each `by:` field, the rows where it is null form their own key. Without `by:` the key is the whole row, as with `by: {*}`: `group(T)` finds the distinct rows of `T`, and `count(value)` gives how often each occurs.

A projection can be applied on the result to perform aggregation. Inside the block, `value` is the nested rows table and aggregate functions can be called on it:

```
group(T, by: {key}).{ key, count: count(value) }
```

`into:` builds each group's fields directly. It is evaluated once per group, with the key fields in scope, `it` the group's rows, and the rows' fields in scope as lists, which `*` expands; its fields follow the key fields. Leaving it out is `into: {value: it}`:

```
group(T, by: {key}, into: { count: count(it), total: sum(amount) })
group(T, by: {key}, into: {*})   -- each group as a struct of lists
group(T, by: {key}, into: { g => above_avg: g[amount > avg(g.amount)!] })   -- `g` names the group's rows; a group is never empty
```

## Names in `by:` and `into:`

The `by:` struct sees what the struct of `x.{…}` sees: the fields of
the grouped element, `it`, and its own earlier fields. The result's
fields are the key fields plus `value`, so a later step sees only those
names; the other fields of the elements are available only under
`value`.

The `into:` struct is evaluated once per group. It sees the key
fields by name; `it`, or the binder's name (`g` in `into: {g => …}`),
is the group's elements; and each field of the elements is, by name, a
list with one value per element of the group. So aggregates in it fold
the group (`into: {n: count(it), total: sum(amount)}`).

## Optional keys

A field of a `group`'s `by:` struct may be optional, and so may a part
of one. `group` carries the outermost `?` of the list it takes: a null
list gives null.

## Examples

`group` produces a table where each row has the key fields plus a `value` field containing the group's non-key fields:

```
order.{
    products: group(items.{name, price, cheap: price < 10}, by: {cheap})
}
-- result: { products: [ { cheap: true,  value: [...] },
--                       { cheap: false, value: [...] } ] }
```

A projection on the result performs aggregation using `value`:

```
order.{
    products: group(items.{name, price, quantity, cheap: price < 10}, by: {cheap}).{
        cheap,
        count: count(value),
        total: sum(value.(price * quantity))
    }
}
-- result: { products: [ { cheap: true, count: 3, total: 8.50 },
--                       { cheap: false, count: 1, total: 24.99 } ] }
```

## Not implemented yet

- `month(created)` in the `by:` example above: there are no scalar
  functions yet ([functions](functions.md)).
- `group` of an optional list, and over a list with optional elements.
- Grouping by a cast ([casts](casts.md)):

  ```
  group(order.{date: created::date}, by: {date}).{
      date,
      order_count: count(value)
  }
  ```
