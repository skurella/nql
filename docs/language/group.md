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

The elements must be structs. Over a list of lists, flatten first:
`group(courses.lectures, by: {week})` is an annotation error.

Partition a table by zero or more key fields. Produces a `table` of structs where each row contains the group key fields plus a `value` field — a nested `table` of the rows belonging to that group, without the fields the key already carries. A row field is left out of `value` when the `by:` struct has a field of the same name; such a key field must be that row field (`k`, `k: k`, `k: it.k`, or a sibling key that is it, as in `{g: k, k: g}`), otherwise give the key another name.

```
group(T, by: {key})
-- produces: table(key: ..., value: table(non_key_fields...))
```

The `by:` struct is evaluated for each row like the struct of a struct projection over `T`, so a key can be any expression, including a struct or a list: `group(orders, by: {month: month(created)})`. Rows go in the same group when their keys are equal: structs field by field, lists element by element in order. For each `by:` field, the rows where it is null form their own key. Without `by:` the key is the whole row, as with `by: {*}`: `group(T)` finds the distinct rows of `T`, and `count(value)` gives how often each occurs.

A struct projection can be applied on the result to perform aggregation. Inside its struct, `value` is the nested rows table and aggregate functions can be called on it:

```
group(T, by: {key}).{ key, count: count(value) }
```

`into:` builds each group's fields directly. It is evaluated once per group, with the key fields in scope, `it` the group's rows, and the rows' fields in scope as lists, which `*` expands; its fields follow the key fields. Leaving it out is `into: {value: it}`:

```
group(T, by: {key}, into: { count: count(it), total: sum(amount) })
group(T, by: {key}, into: {*})   -- each group as a struct of lists
group(T, by: {key}, into: { g => above_avg: g[amount > avg(g.amount)!] })   -- `g` names the group's rows; a group is never empty
```

Either struct may start with a [binder](it-and-binders.md). A step
after `group` sees only the result's fields: the other fields of the
elements are available only under `value`.

## Optional keys

A field of a `group`'s `by:` struct may be optional, and so may a part
of one. `group` carries the outermost `?` of the list it takes: a null
list gives null.

## Examples

The examples query the [example data](example-data.md).
[Flatten](flatten.md#annotating-rows-with-a-groups-value) shows how to
give each row a value computed from its group.

`group` produces a table where each row has the key fields plus a `value` field containing the group's non-key fields:

```
order.{
    products: group(items.{name, price, cheap: price < 10}, by: {cheap})
}
-- result: { products: [ { cheap: true,  value: [...] },
--                       { cheap: false, value: [...] } ] }
```

A struct projection on the result performs aggregation using `value`:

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
- `group` over a list with optional elements.
- A step inside `by:` or `into:` of a `group` of an optional list, as in
  `group(opt_rows, by: {k2: it.k})`
  ([optional values](optional-values.md#not-implemented-yet)).
- Grouping by a cast ([casts](casts.md)):

  ```
  group(order.{date: created::date}, by: {date}).{
      date,
      order_count: count(value)
  }
  ```
