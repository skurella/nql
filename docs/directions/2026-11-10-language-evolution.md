---
type: direction
title: "Language evolution"
summary: "Steps visit one list level at a time; integer indexing, pointwise operations between lists, window functions and ordering by key wrappers are still to come."
date: "2026-11-10"
updates:
  - ../language/optional-values.md
  - ../language/slices.md
  - ../language/operators.md
  - ../language/functions.md
  - ../language/prefix.md
  - ../language/sort.md
---

# Language evolution

## Direction

For ordering, `sort` should take a key whose value determines how rows
compare. Wrap the key in `desc` to reverse its order or use `collate` to
choose how text is ordered. The same keys can be used with `min` and `max`.

**Agreed** marks settled decisions. **Punted** marks questions left open.

## Landed

These parts are on `main`, and the language pages specify them:

- A projection over a nested list visits one list level at a time, and
  parentheses group a path: [steps](../language/steps.md).
- Aggregates and `group` act on the immediate elements of the list
  they receive: [aggregates](../language/aggregates.md),
  [group](../language/group.md).
- `??` binds tighter than comparison and looser than arithmetic:
  [precedence](../language/precedence.md).
- A body's errors propagate only from the rows it applies to:
  [error propagation](../language/error-propagation.md).

## Core model

### `.` on optional values (Agreed)

`x.e` on a `T?` gives null for a null `x`, and the result is optional;
errors in `e` propagate only where `x` is present
([error propagation](../language/error-propagation.md)). On a list that is not
optional, `.` binds each element as it is, so an optional element is
seen as `T?`. The pipe binds a whole optional value, null included. Optional types do not nest: an optional step inside an
optional step yields `T?`, not `T??`. [Optional values](../language/optional-values.md) specifies the rest.

### Integer indexing (Agreed)

Extend brackets to accept an integer index. Check the index expression
in the same scope as a filter predicate. Its value must be independent
of the element being indexed, so `nums[it]` is a type error. It may
depend on an enclosing row. For example, in
`customers.(orders[count(orders) - 1])`, each customer's order count
determines the index into that customer's orders.

With the same orders for Ann and Bob, the position of `[0]` determines
which list it indexes.

| Query | Intended result |
|---|---|
| `customers.orders[0]` or `(customers.orders[0])` | `[o1, o3]` — the first order of each customer |
| `(customers.orders)[0]` | `[o1, o2]` — the first customer's list of orders |
| `customers.orders \| it[0]` | `[o1, o2]` — the first customer's list of orders |

## Functions

### Pointwise operations between two lists (Agreed)

A scalar function may lift at most one argument, applying the function
to each element through every list level.

Allow a binary operator on two lists once the type checker can establish
which elements pair. For example, `items.count * items.price` should
mean `items.(count * price)` because each count pairs with the price
of the same item. Comparing cardinalities alone can give a false match.
Ann and Bob can each have two orders from the same `orders` field.
That alone gives no reason to pair Ann's first order with Bob's first order.

### Window functions

A window function takes the list as its first argument.
`prefix(some_list, …)` calls the function directly. The equivalent
pipe form is `some_list | prefix(it, …)`.

A rank by descending grade can also be expressed by counting the rows
with a higher grade: `results.{r: it, rank: count(results[grade > r.grade]) + 1}`.

### Ordering via value wrappers (Agreed)

Direction and collation are functions that return a value whose type
orders differently, so `sort` only sorts by its keys' natural order and
reducers compose with them:

```
sort(sales, by: desc(date))
max(collate(customers.name, "de"))
```

## Punted

- Hidden fields.
- Ordering (list versus bag), `zip`, compound sort keys, out-of-range
  indexes and slices.
- Window functions beyond `prefix`, `recurse`, `union`.
- Tagged unions.
